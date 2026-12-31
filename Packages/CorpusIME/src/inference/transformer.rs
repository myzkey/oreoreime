//! The character transformer of `Python/model.py`, and the cost of
//! `Python/scorer.py`, on the CPU.
//!
//! Per block: x += Wo·attention(RMSNorm(x)) with a causal mask, then
//! x += Wout·(silu(gate)·value) with [gate, value] = Win·RMSNorm(x). Logits are
//! RMSNorm(x) times the token embeddings. The cost of a text is the sum of the
//! negative log-probabilities of its characters and the end, in chunks of 127
//! characters; an unseen character costs at least 16. Lower is better.
use super::{
    artifact::{Artifacts, Config, POSITIONS},
    kernel::{self, Kernel},
};

const BEGIN: u32 = 1;
const END: u32 = 2;
const UNSEEN: u32 = 3;
const PADDING: u32 = 0;
/// Characters in one chunk: one more for the start makes the 128 positions.
pub const CHUNK: usize = POSITIONS - 1;
const UNSEEN_FLOOR: f32 = 16.0;
const EPSILON: f32 = 1e-5;

struct Block {
    attention_norm: Vec<f32>,
    qkv: Vec<f32>,
    attention_out: Vec<f32>,
    ff_norm: Vec<f32>,
    ff_in: Vec<f32>,
    ff_out: Vec<f32>,
}

pub struct Transformer {
    pub config: Config,
    tokens: Vec<f32>,
    positions: Vec<f32>,
    output_norm: Vec<f32>,
    blocks: Vec<Block>,
}

/// One chunk of one text: token ids from the start mark to the end mark.
pub struct Chunk {
    pub owner: usize,
    pub ids: Vec<u32>,
}

impl Chunk {
    /// Positions computed: every id but the last predicts the next.
    pub fn rows(&self) -> usize {
        self.ids.len() - 1
    }
}

impl Transformer {
    pub fn new(mut artifacts: Artifacts) -> Self {
        let config = artifacts.config;
        let mut take = |name: String| {
            artifacts
                .tensors
                .remove(&name)
                .expect("checked when loaded")
        };
        let blocks = (0..config.layers)
            .map(|layer| {
                let mut part = |p: &str| take(format!("blocks.{layer}.{p}.weight"));
                Block {
                    attention_norm: part("attention_norm"),
                    qkv: part("qkv"),
                    attention_out: part("attention_out"),
                    ff_norm: part("ff_norm"),
                    ff_in: part("ff_in"),
                    ff_out: part("ff_out"),
                }
            })
            .collect();
        Self {
            config,
            tokens: take("tokens.weight".into()),
            positions: take("positions.weight".into()),
            output_norm: take("output_norm.weight".into()),
            blocks,
        }
    }

    /// Bytes held by the weights.
    pub fn weight_bytes(&self) -> usize {
        self.config.parameters() * 4
    }

    /// Splits texts as `scorer.py` does. An empty text is one chunk with only
    /// the start and the end.
    pub fn chunks(texts: &[&str], ids: &std::collections::HashMap<char, u32>) -> Vec<Chunk> {
        let mut chunks = Vec::new();
        for (owner, text) in texts.iter().enumerate() {
            let characters: Vec<char> = text.chars().collect();
            let mut start = 0;
            loop {
                let end = (start + CHUNK).min(characters.len());
                let mut values = Vec::with_capacity(end - start + 2);
                values.push(BEGIN);
                values.extend(
                    characters[start..end]
                        .iter()
                        .map(|c| ids.get(c).copied().unwrap_or(UNSEEN)),
                );
                values.push(END);
                chunks.push(Chunk { owner, ids: values });
                start = end;
                if start >= characters.len() {
                    break;
                }
            }
        }
        chunks
    }

    /// Bytes of working memory to score chunks with this many rows in all.
    pub fn scratch_bytes(&self, rows: usize, kernel: Kernel) -> usize {
        let (w, h) = (self.config.width, self.config.hidden);
        4 * (rows * (6 * w + 3 * h) + kernel.logit_rows() * self.config.vocabulary + POSITIONS)
    }

    /// The cost of each chunk, in order. Rows of all chunks are computed
    /// together, but no chunk sees another: attention stays inside a chunk.
    pub fn costs(&self, chunks: &[&Chunk], kernel: Kernel) -> Vec<f32> {
        let Config {
            width: w,
            hidden: h,
            heads,
            vocabulary,
            ..
        } = self.config;
        let rows: usize = chunks.iter().map(|c| c.rows()).sum();
        let mut x = vec![0f32; rows * w];
        let mut row = 0;
        for chunk in chunks {
            for (position, &id) in chunk.ids[..chunk.rows()].iter().enumerate() {
                let token = &self.tokens[id as usize * w..(id as usize + 1) * w];
                let place = &self.positions[position * w..(position + 1) * w];
                for (out, (a, b)) in x[row * w..(row + 1) * w]
                    .iter_mut()
                    .zip(token.iter().zip(place))
                {
                    *out = a + b;
                }
                row += 1;
            }
        }
        let mut normed = vec![0f32; rows * w];
        let mut qkv = vec![0f32; rows * 3 * w];
        let mut attended = vec![0f32; rows * w];
        let mut projected = vec![0f32; rows * w];
        let mut gated = vec![0f32; rows * 2 * h];
        let mut product = vec![0f32; rows * h];
        let mut weights = vec![0f32; POSITIONS];
        let size = w / heads;
        let scale = 1.0 / (size as f32).sqrt();
        for block in &self.blocks {
            rms_norm(&x, &block.attention_norm, w, &mut normed);
            kernel.matmul(&normed, rows, w, &block.qkv, 3 * w, &mut qkv);
            let mut first = 0;
            for chunk in chunks {
                let length = chunk.rows();
                for head in 0..heads {
                    for i in 0..length {
                        let q = &qkv[(first + i) * 3 * w + head * size..][..size];
                        let mut largest = f32::NEG_INFINITY;
                        for (j, weight) in weights[..=i].iter_mut().enumerate() {
                            let k = &qkv[(first + j) * 3 * w + w + head * size..][..size];
                            *weight = dot(q, k) * scale;
                            largest = largest.max(*weight);
                        }
                        let mut total = 0f32;
                        for weight in &mut weights[..=i] {
                            *weight = kernel::exp_negative(*weight - largest);
                            total += *weight;
                        }
                        let out = &mut attended[(first + i) * w + head * size..][..size];
                        out.fill(0.0);
                        for (j, weight) in weights[..=i].iter().enumerate() {
                            let v = &qkv[(first + j) * 3 * w + 2 * w + head * size..][..size];
                            let p = weight / total;
                            for (o, value) in out.iter_mut().zip(v) {
                                *o += p * value;
                            }
                        }
                    }
                }
                first += length;
            }
            kernel.matmul(&attended, rows, w, &block.attention_out, w, &mut projected);
            add(&mut x, &projected);
            rms_norm(&x, &block.ff_norm, w, &mut normed);
            kernel.matmul(&normed, rows, w, &block.ff_in, 2 * h, &mut gated);
            for r in 0..rows {
                let (gate, value) = gated[r * 2 * h..(r + 1) * 2 * h].split_at(h);
                for ((out, g), v) in product[r * h..(r + 1) * h].iter_mut().zip(gate).zip(value) {
                    *out = kernel::silu(*g) * v;
                }
            }
            kernel.matmul(&product, rows, h, &block.ff_out, w, &mut projected);
            add(&mut x, &projected);
        }
        rms_norm(&x, &self.output_norm, w, &mut normed);
        let targets: Vec<(usize, u32)> = chunks
            .iter()
            .enumerate()
            .flat_map(|(index, chunk)| chunk.ids[1..].iter().map(move |&t| (index, t)))
            .collect();
        let mut costs = vec![0f32; chunks.len()];
        let block = kernel.logit_rows();
        let mut logits = vec![0f32; block * vocabulary];
        for start in (0..rows).step_by(block) {
            let count = block.min(rows - start);
            kernel.matmul(
                &normed[start * w..(start + count) * w],
                count,
                w,
                &self.tokens,
                vocabulary,
                &mut logits,
            );
            for r in 0..count {
                let (owner, target) = targets[start + r];
                if target == PADDING {
                    continue;
                }
                let line = &logits[r * vocabulary..(r + 1) * vocabulary];
                let largest = kernel::largest(line);
                let mut loss =
                    largest + kernel::exp_sum(line, largest).ln() - line[target as usize];
                if target == UNSEEN {
                    loss = loss.max(UNSEEN_FLOOR);
                }
                costs[owner] += loss;
            }
        }
        costs
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn add(x: &mut [f32], y: &[f32]) {
    for (a, b) in x.iter_mut().zip(y) {
        *a += b;
    }
}

fn rms_norm(x: &[f32], weight: &[f32], width: usize, out: &mut [f32]) {
    for (row, result) in x.chunks_exact(width).zip(out.chunks_exact_mut(width)) {
        let mean = row.iter().map(|v| v * v).sum::<f32>() / width as f32;
        let factor = 1.0 / (mean + EPSILON).sqrt();
        for ((o, v), g) in result.iter_mut().zip(row).zip(weight) {
            *o = v * factor * g;
        }
    }
}
