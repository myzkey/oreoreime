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
    memory::{Memory, States},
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

/// What `costs` found.
pub struct Scored {
    pub costs: Vec<f32>,
    /// When asked for: the rows, which of them were held before, and the
    /// states of the others in the same order.
    pub rows: Option<(Trie, Vec<Option<u32>>, States)>,
}

/// The rows held from before, and whether to give back those computed now.
#[derive(Clone, Copy)]
pub struct Reuse<'a> {
    pub before: &'a Memory,
    pub keep: bool,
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

    /// Bytes to hold the states of one row, with its place in the map.
    pub fn state_bytes(&self) -> usize {
        let (keys, width) = self.state_floats();
        4 * (keys + width + 1) + 32
    }

    /// Floats of one row's keys and values, and of its output.
    pub fn state_floats(&self) -> (usize, usize) {
        let w = self.config.width;
        (2 * w * self.config.layers, w)
    }

    /// The cost of each chunk, in order. `chunks` are in order of their tokens:
    /// each distinct prefix is computed once (`Trie`), and a row attends only
    /// to the prefixes of itself, so no chunk changes the cost of another.
    pub fn costs(&self, chunks: &[&Chunk], kernel: Kernel, reuse: Reuse) -> Scored {
        match kernel {
            Kernel::Portable => self.compute::<false>(chunks, kernel, reuse),
            #[cfg(target_arch = "x86_64")]
            // SAFETY: a `Vector` exists only if this CPU has AVX2 and FMA, all
            // that `compute_avx2` asks for; it is safe code otherwise.
            Kernel::Vector(_) => unsafe { self.compute_avx2(chunks, kernel, reuse) },
            // Fused products are part of every AArch64 CPU.
            #[allow(unreachable_patterns)]
            _ => self.compute::<true>(chunks, kernel, reuse),
        }
    }

    /// `compute`, built for CPUs with these instructions.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    fn compute_avx2(&self, chunks: &[&Chunk], kernel: Kernel, reuse: Reuse) -> Scored {
        self.compute::<true>(chunks, kernel, reuse)
    }

    /// Inlined, with all it calls, so that it is built for the instructions of
    /// its caller.
    #[inline(always)]
    fn compute<const FUSED: bool>(
        &self,
        chunks: &[&Chunk],
        kernel: Kernel,
        reuse: Reuse,
    ) -> Scored {
        let Config {
            width: w,
            hidden: h,
            heads,
            vocabulary,
            ..
        } = self.config;
        let trie = Trie::new(chunks);
        let known = reuse.before.find(&trie);
        let held = reuse.before.states();
        // The rows left to compute, and where each row of the trie is found:
        // among them, or among those held.
        let fresh: Vec<usize> = (0..trie.rows()).filter(|&r| known[r].is_none()).collect();
        let rows = fresh.len();
        let mut place = vec![0usize; trie.rows()];
        for (at, &row) in fresh.iter().enumerate() {
            place[row] = at;
        }
        let mut x = vec![0f32; rows * w];
        for (&row, out) in fresh.iter().zip(x.chunks_exact_mut(w)) {
            let (id, position) = (trie.tokens[row] as usize, trie.depths[row] as usize);
            out.copy_from_slice(&self.positions[position * w..(position + 1) * w]);
            self.tokens.add_row(id, out);
        }
        let layers = self.blocks.len();
        let keep = if reuse.keep { rows } else { 0 };
        let mut states = States {
            keys: vec![0f32; keep * layers * 2 * w],
            outputs: Vec::new(),
            totals: Vec::with_capacity(keep),
        };
        let mut normed = vec![0f32; rows * w];
        let mut qkv = vec![0f32; rows * 3 * w];
        let mut attended = vec![0f32; rows * w];
        let mut projected = vec![0f32; rows * w];
        let mut gated = vec![0f32; rows * 2 * h];
        let mut product = vec![0f32; rows * h];
        let mut weights = vec![0f32; POSITIONS];
        let size = w / heads;
        let scale = 1.0 / (size as f32).sqrt();
        for (layer, block) in self.blocks.iter().enumerate() {
            rms_norm::<FUSED>(&x, &block.attention_norm, w, &mut normed);
            kernel.matmul(&normed, rows, &block.qkv, &mut qkv);
            let mut path: Vec<&[f32]> = Vec::with_capacity(POSITIONS);
            for (at, &row) in fresh.iter().enumerate() {
                // Keys and values of the row and of all it extends.
                let depth = trie.depths[row] as usize;
                path.clear();
                path.resize(depth + 1, &[][..]);
                let mut up = row;
                for keys in path.iter_mut().rev() {
                    *keys = match known[up] {
                        Some(r) => &held.keys[(r as usize * layers + layer) * 2 * w..][..2 * w],
                        None => &qkv[place[up] * 3 * w + w..][..2 * w],
                    };
                    up = trie.parents[up] as usize;
                }
                for head in 0..heads {
                    let q = &qkv[at * 3 * w + head * size..][..size];
                    let mut largest = f32::NEG_INFINITY;
                    for (keys, weight) in path.iter().zip(&mut weights) {
                        let k = &keys[head * size..][..size];
                        *weight = kernel::dot::<FUSED>(q, k) * scale;
                        largest = largest.max(*weight);
                    }
                    let mut total = 0f32;
                    for weight in &mut weights[..path.len()] {
                        *weight = kernel::exp_negative::<FUSED>(*weight - largest);
                        total += *weight;
                    }
                    let out = &mut attended[at * w + head * size..][..size];
                    out.fill(0.0);
                    for (keys, weight) in path.iter().zip(&weights) {
                        let v = &keys[w + head * size..][..size];
                        let p = weight / total;
                        kernel::add_scaled::<FUSED>(out, p, v);
                    }
                }
            }
            for at in 0..keep {
                states.keys[(at * layers + layer) * 2 * w..][..2 * w]
                    .copy_from_slice(&qkv[at * 3 * w + w..][..2 * w]);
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
        let mut reached = vec![0f32; trie.rows()];
        let mut ended = vec![0f32; trie.rows()];
        let loss = |target: u32, total: f32, logit: f32| match target {
            PADDING => 0.0,
            UNSEEN => (total - logit).max(UNSEEN_FLOOR),
            _ => total - logit,
        };
        let block = kernel.logit_rows().min(rows);
        let mut logits = vec![0f32; block * vocabulary];
        for (part, fresh) in fresh.chunks(block.max(1)).enumerate() {
            kernel.matmul(
                &normed[part * block * w..][..fresh.len() * w],
                fresh.len(),
                &self.tokens,
                &mut logits,
            );
            for (&row, line) in fresh.iter().zip(logits.chunks_exact(vocabulary)) {
                let largest = kernel::largest(line);
                let total = largest + kernel::exp_sum::<FUSED>(line, largest).ln();
                ended[row] = loss(END, total, line[END as usize]);
                for child in trie.children(row) {
                    let token = trie.tokens[child];
                    reached[child] = loss(token, total, line[token as usize]);
                }
                if reuse.keep {
                    states.totals.push(total);
                }
            }
        }
        // The sum over the vocabulary is held: only the logits asked for.
        for (row, held_at) in known.iter().enumerate() {
            let Some(r) = held_at.map(|r| r as usize) else {
                continue;
            };
            let (output, total) = (&held.outputs[r * w..(r + 1) * w], held.totals[r]);
            let cost = |token: u32| {
                let logit = self.tokens.row_dot::<FUSED>(token as usize, output);
                loss(token, total, logit)
            };
            ended[row] = cost(END);
            for child in trie.children(row) {
                reached[child] = cost(trie.tokens[child]);
            }
        }
        // From the start of a text on, as if it were scored alone.
        for row in 0..trie.rows() {
            if trie.depths[row] > 0 {
                reached[row] += reached[trie.parents[row] as usize];
            }
        }
        let costs = trie
            .last
            .iter()
            .map(|&row| reached[row as usize] + ended[row as usize])
            .collect();
        states.outputs = normed;
        let rows = reuse.keep.then_some((trie, known, states));
        Scored { costs, rows }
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
