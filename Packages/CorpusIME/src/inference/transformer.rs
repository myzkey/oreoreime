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
    kernel::{self, Kernel, Matrix},
    trie::Trie,
};

const BEGIN: u32 = 1;
const END: u32 = 2;
const UNSEEN: u32 = 3;
const PADDING: u32 = 0;
/// Characters in one chunk: one more for the start makes the 128 positions.
pub const CHUNK: usize = POSITIONS - 1;
const UNSEEN_FLOOR: f32 = 16.0;
const EPSILON: f32 = 1e-5;
/// Words per row besides the activations: the trie and the costs.
const ROW_WORDS: usize = 6;

struct Block {
    attention_norm: Vec<f32>,
    qkv: Matrix,
    attention_out: Matrix,
    ff_norm: Vec<f32>,
    ff_in: Matrix,
    ff_out: Matrix,
}

pub struct Transformer {
    pub config: Config,
    tokens: Matrix,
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
    pub fn new(mut artifacts: Artifacts, kernel: Kernel) -> Self {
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
                let (w, h) = (config.width, config.hidden);
                Block {
                    attention_norm: part("attention_norm"),
                    qkv: kernel.matrix(part("qkv"), 3 * w, w),
                    attention_out: kernel.matrix(part("attention_out"), w, w),
                    ff_norm: part("ff_norm"),
                    ff_in: kernel.matrix(part("ff_in"), 2 * h, w),
                    ff_out: kernel.matrix(part("ff_out"), w, h),
                }
            })
            .collect();
        Self {
            config,
            tokens: kernel.matrix(
                take("tokens.weight".into()),
                config.vocabulary,
                config.width,
            ),
            positions: take("positions.weight".into()),
            output_norm: take("output_norm.weight".into()),
            blocks,
        }
    }

    /// Bytes held by the weights, with what fills up the last panel of each.
    pub fn weight_bytes(&self) -> usize {
        let plain = self.positions.len() + self.output_norm.len();
        self.blocks.iter().fold(self.tokens.bytes(), |sum, b| {
            sum + b.qkv.bytes()
                + b.attention_out.bytes()
                + b.ff_in.bytes()
                + b.ff_out.bytes()
                + (b.attention_norm.len() + b.ff_norm.len()) * 4
        }) + plain * 4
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

    /// Bytes of working memory to score chunks with this many distinct prefixes.
    pub fn scratch_bytes(&self, rows: usize, kernel: Kernel) -> usize {
        let (w, h) = (self.config.width, self.config.hidden);
        4 * (rows * (6 * w + 3 * h + ROW_WORDS)
            + kernel.logit_rows() * self.config.vocabulary
            + 3 * POSITIONS)
    }

    /// The cost of each chunk, in order. `chunks` are in order of their tokens:
    /// each distinct prefix is computed once (`Trie`), and a row attends only
    /// to the prefixes of itself, so no chunk changes the cost of another.
    pub fn costs(&self, chunks: &[&Chunk], kernel: Kernel) -> Vec<f32> {
        match kernel {
            Kernel::Portable => self.compute::<false>(chunks, kernel),
            #[cfg(target_arch = "x86_64")]
            // SAFETY: a `Vector` exists only if this CPU has AVX2 and FMA, all
            // that `compute_avx2` asks for; it is safe code otherwise.
            Kernel::Vector(_) => unsafe { self.compute_avx2(chunks, kernel) },
            // Fused products are part of every AArch64 CPU.
            #[allow(unreachable_patterns)]
            _ => self.compute::<true>(chunks, kernel),
        }
    }

    /// `compute`, built for CPUs with these instructions.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    fn compute_avx2(&self, chunks: &[&Chunk], kernel: Kernel) -> Vec<f32> {
        self.compute::<true>(chunks, kernel)
    }

    /// Inlined, with all it calls, so that it is built for the instructions of
    /// its caller.
    #[inline(always)]
    fn compute<const FUSED: bool>(&self, chunks: &[&Chunk], kernel: Kernel) -> Vec<f32> {
        let Config {
            width: w,
            hidden: h,
            heads,
            vocabulary,
            ..
        } = self.config;
        let trie = Trie::new(chunks);
        let rows = trie.rows();
        let mut x = vec![0f32; rows * w];
        for (row, out) in x.chunks_exact_mut(w).enumerate() {
            let (id, position) = (trie.tokens[row] as usize, trie.depths[row] as usize);
            out.copy_from_slice(&self.positions[position * w..(position + 1) * w]);
            self.tokens.add_row(id, out);
        }
        let mut normed = vec![0f32; rows * w];
        let mut qkv = vec![0f32; rows * 3 * w];
        let mut attended = vec![0f32; rows * w];
        let mut projected = vec![0f32; rows * w];
        let mut gated = vec![0f32; rows * 2 * h];
        let mut product = vec![0f32; rows * h];
        let mut weights = vec![0f32; POSITIONS];
        let mut path = Vec::with_capacity(POSITIONS);
        let size = w / heads;
        let scale = 1.0 / (size as f32).sqrt();
        for block in &self.blocks {
            rms_norm::<FUSED>(&x, &block.attention_norm, w, &mut normed);
            kernel.matmul(&normed, rows, &block.qkv, &mut qkv);
            for row in 0..rows {
                path.truncate(trie.depths[row] as usize);
                path.push(row);
                for head in 0..heads {
                    let q = &qkv[row * 3 * w + head * size..][..size];
                    let mut largest = f32::NEG_INFINITY;
                    for (&j, weight) in path.iter().zip(&mut weights) {
                        let k = &qkv[j * 3 * w + w + head * size..][..size];
                        *weight = kernel::dot::<FUSED>(q, k) * scale;
                        largest = largest.max(*weight);
                    }
                    let mut total = 0f32;
                    for weight in &mut weights[..path.len()] {
                        *weight = kernel::exp_negative::<FUSED>(*weight - largest);
                        total += *weight;
                    }
                    let out = &mut attended[row * w + head * size..][..size];
                    out.fill(0.0);
                    for (&j, weight) in path.iter().zip(&weights) {
                        let v = &qkv[j * 3 * w + 2 * w + head * size..][..size];
                        let p = weight / total;
                        kernel::add_scaled::<FUSED>(out, p, v);
                    }
                }
            }
            kernel.matmul(&attended, rows, &block.attention_out, &mut projected);
            add(&mut x, &projected);
            rms_norm::<FUSED>(&x, &block.ff_norm, w, &mut normed);
            kernel.matmul(&normed, rows, &block.ff_in, &mut gated);
            for r in 0..rows {
                let (gate, value) = gated[r * 2 * h..(r + 1) * 2 * h].split_at(h);
                for ((out, g), v) in product[r * h..(r + 1) * h].iter_mut().zip(gate).zip(value) {
                    *out = kernel::silu::<FUSED>(*g) * v;
                }
            }
            kernel.matmul(&product, rows, &block.ff_out, &mut projected);
            add(&mut x, &projected);
        }
        rms_norm::<FUSED>(&x, &self.output_norm, w, &mut normed);
        // What each row costs to reach from the one before, and to end at.
        let mut reached = vec![0f32; rows];
        let mut ended = vec![0f32; rows];
        let mut children = trie.children.iter().map(|&c| c as usize).peekable();
        let block = kernel.logit_rows().min(rows);
        let mut logits = vec![0f32; block * vocabulary];
        for start in (0..rows).step_by(block) {
            let count = block.min(rows - start);
            kernel.matmul(
                &normed[start * w..(start + count) * w],
                count,
                &self.tokens,
                &mut logits,
            );
            for r in 0..count {
                let row = start + r;
                let line = &logits[r * vocabulary..(r + 1) * vocabulary];
                let largest = kernel::largest(line);
                let total = largest + kernel::exp_sum::<FUSED>(line, largest).ln();
                let loss = |target: u32| match target {
                    PADDING => 0.0,
                    UNSEEN => (total - line[UNSEEN as usize]).max(UNSEEN_FLOOR),
                    _ => total - line[target as usize],
                };
                ended[row] = loss(END);
                while let Some(child) = children.next_if(|&c| trie.parents[c] as usize == row) {
                    reached[child] = loss(trie.tokens[child]);
                }
            }
        }
        // From the start of a text on, as if it were scored alone.
        for row in 0..rows {
            if trie.depths[row] > 0 {
                reached[row] += reached[trie.parents[row] as usize];
            }
        }
        trie.last
            .iter()
            .map(|&row| reached[row as usize] + ended[row as usize])
            .collect()
    }
}

#[inline(always)]
fn add(x: &mut [f32], y: &[f32]) {
    for (a, b) in x.iter_mut().zip(y) {
        *a += b;
    }
}

#[inline(always)]
fn rms_norm<const FUSED: bool>(x: &[f32], weight: &[f32], width: usize, out: &mut [f32]) {
    for (row, result) in x.chunks_exact(width).zip(out.chunks_exact_mut(width)) {
        let mean = kernel::dot::<FUSED>(row, row) / width as f32;
        let factor = 1.0 / (mean + EPSILON).sqrt();
        for ((o, v), g) in result.iter_mut().zip(row).zip(weight) {
            *o = v * factor * g;
        }
    }
}
