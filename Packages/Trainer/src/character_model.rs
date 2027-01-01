//! The character transformer of `model.py`, its loss and its gradient, written out
//! by hand: token and position embeddings, then per block
//! x += Wo·attention(RMSNorm(x)) with a causal mask and
//! x += Wout·(silu(gate)·value) with [gate, value] = Win·RMSNorm(x), then logits
//! RMSNorm(x)·Eᵀ with the token embeddings E, and the mean cross-entropy of every
//! next character that is not padding. Parameters are named and shaped as MLX saves
//! them, so that `src/inference` reads the result unchanged, as `scorer.py` did.
//!
//! Matrices are row-major; a linear layer holds W as outputs×inputs and computes
//! y = x·Wᵀ. Rows are split among threads only where each output has one writer,
//! and sums over rows are taken in one fixed order, so threads never change a bit.
use crate::blas::{
    Real,
    Side::{Plain, Turned},
};
use crate::chance::Chance;

/// The model always has this many positions.
pub const POSITIONS: usize = 128;
/// Of MLX's RMSNorm.
const EPSILON: f64 = 1e-5;
/// Rows of logits held at once: 1,024 × 8,192 floats are 32 MiB.
const LOGIT_ROWS: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    pub vocabulary: usize,
    pub width: usize,
    pub layers: usize,
    pub heads: usize,
    pub hidden: usize,
}

impl Shape {
    /// What `train.py` trains: `{'vocabulary': 8192, 'width': 192, 'layers': 4,
    /// 'heads': 6, 'hidden': 512}`.
    pub const TRAINED: Shape = Shape {
        vocabulary: 8192,
        width: 192,
        layers: 4,
        heads: 6,
        hidden: 512,
    };

    /// Every tensor with its name and shape, in the order the parameters are held.
    pub fn tensors(&self) -> Vec<(String, Vec<usize>)> {
        let (w, h) = (self.width, self.hidden);
        let mut found = vec![
            ("tokens.weight".to_owned(), vec![self.vocabulary, w]),
            ("positions.weight".to_owned(), vec![POSITIONS, w]),
            ("output_norm.weight".to_owned(), vec![w]),
        ];
        for layer in 0..self.layers {
            let name = |part: &str| format!("blocks.{layer}.{part}.weight");
            found.push((name("attention_norm"), vec![w]));
            found.push((name("qkv"), vec![3 * w, w]));
            found.push((name("attention_out"), vec![w, w]));
            found.push((name("ff_norm"), vec![w]));
            found.push((name("ff_in"), vec![2 * h, w]));
            found.push((name("ff_out"), vec![w, h]));
        }
        found
    }

    pub fn parameters(&self) -> usize {
        let sizes = self
            .tensors()
            .into_iter()
            .map(|(_, shape)| shape.iter().product::<usize>());
        sizes.sum()
    }

    fn valid(&self) -> bool {
        self.vocabulary >= 4
            && self.width > 0
            && self.heads > 0
            && self.width.is_multiple_of(self.heads)
            && self.layers > 0
            && self.hidden > 0
    }
}

const TOKENS: usize = 0;
const PLACES: usize = 1;
const OUTPUT_NORM: usize = 2;
const ATTENTION_NORM: usize = 0;
const QKV: usize = 1;
const ATTENTION_OUT: usize = 2;
const FF_NORM: usize = 3;
const FF_IN: usize = 4;
const FF_OUT: usize = 5;

fn block(layer: usize, part: usize) -> usize {
    3 + 6 * layer + part
}

/// The parameters, or a gradient of the same shape.
#[derive(Clone, Debug, PartialEq)]
pub struct Weights<F> {
    pub shape: Shape,
    pub tensors: Vec<Vec<F>>,
}

impl<F: Real> Weights<F> {
    pub fn zeros(shape: Shape) -> Self {
        assert!(shape.valid(), "not a shape of the model");
        let tensors = shape.tensors().into_iter();
        let tensors = tensors
            .map(|(_, s)| vec![F::ZERO; s.iter().product()])
            .collect();
        Self { shape, tensors }
    }

    /// As MLX starts them: embeddings normal with a deviation of 1/√width, linear
    /// layers uniform within ±1/√inputs, norms 1. The numbers are drawn by SplitMix64,
    /// not by MLX's generator, so they are not MLX's.
    pub fn initial(shape: Shape, seed: u64) -> Self {
        let mut found = Self::zeros(shape);
        let mut chance = Chance::new(seed);
        let deviation = (1.0 / shape.width as f64).sqrt();
        for (index, (_, dims)) in shape.tensors().into_iter().enumerate() {
            let values = &mut found.tensors[index];
            if dims.len() == 1 {
                values.fill(F::ONE);
            } else if index == TOKENS || index == PLACES {
                for value in values.iter_mut() {
                    // Box and Muller; 1 - unit is never 0.
                    let (u, v) = (1.0 - chance.unit(), chance.unit());
                    let normal = (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos();
                    *value = F::of(normal * deviation);
                }
            } else {
                let bound = (1.0 / dims[1] as f64).sqrt();
                for value in values.iter_mut() {
                    *value = F::of((2.0 * chance.unit() - 1.0) * bound);
                }
            }
        }
        found
    }

    pub fn fill_zero(&mut self) {
        for tensor in &mut self.tensors {
            tensor.fill(F::ZERO);
        }
    }

    /// The sum of the squares of all values.
    pub fn squares(&self) -> f64 {
        let squares = self.tensors.iter().flatten().map(|v| v.wide() * v.wide());
        squares.sum()
    }
}

/// Rows of token ids, each `length` long; the first `length - 1` are read and each
/// next one is predicted. Id 0 is padding: it is read, but never predicted.
pub struct Batch<'a> {
    pub ids: &'a [u16],
    pub length: usize,
}

impl Batch<'_> {
    pub fn rows(&self) -> usize {
        self.ids.len() / self.length
    }
}

/// What each part of the work splits into: contiguous groups of items, one group
/// per thread, each item written by exactly one thread.
fn share<T: Send>(threads: usize, items: Vec<T>, work: impl Fn(usize, T) + Sync) {
    let threads = threads.max(1).min(items.len().max(1));
    if threads == 1 {
        for (index, item) in items.into_iter().enumerate() {
            work(index, item);
        }
        return;
    }
    let per = items.len().div_ceil(threads);
    let mut groups: Vec<Vec<(usize, T)>> = Vec::new();
    for (index, item) in items.into_iter().enumerate() {
        if index % per == 0 {
            groups.push(Vec::new());
        }
        groups.last_mut().expect("just pushed").push((index, item));
    }
    std::thread::scope(|scope| {
        for group in groups {
            let work = &work;
            scope.spawn(move || {
                for (index, item) in group {
                    work(index, item);
                }
            });
        }
    });
}

/// y = x·Wᵀ for x n×inputs and W outputs×inputs.
fn linear<F: Real>(x: &[F], n: usize, inputs: usize, w: &[F], outputs: usize) -> Vec<F> {
    let mut y = vec![F::ZERO; n * outputs];
    F::gemm(
        Plain,
        Turned,
        n,
        outputs,
        inputs,
        F::ONE,
        x,
        inputs,
        w,
        inputs,
        F::ZERO,
        &mut y,
        outputs,
    );
    y
}

/// Given dy = ∂L/∂y of y = x·Wᵀ: adds xᵀ… to dW, and gives dx.
#[allow(clippy::too_many_arguments)]
fn linear_back<F: Real>(
    x: &[F],
    dy: &[F],
    n: usize,
    inputs: usize,
    w: &[F],
    outputs: usize,
    dw: &mut [F],
    want_dx: bool,
) -> Vec<F> {
    F::gemm(
        Turned,
        Plain,
        outputs,
        inputs,
        n,
        F::ONE,
        dy,
        outputs,
        x,
        inputs,
        F::ONE,
        dw,
        inputs,
    );
    if !want_dx {
        return Vec::new();
    }
    let mut dx = vec![F::ZERO; n * inputs];
    F::gemm(
        Plain,
        Plain,
        n,
        inputs,
        outputs,
        F::ONE,
        dy,
        outputs,
        w,
        inputs,
        F::ZERO,
        &mut dx,
        inputs,
    );
    dx
}

/// y = g ⊙ x / √(mean(x²) + ε) per row; gives y and the 1/√… of each row.
fn norm<F: Real>(x: &[F], g: &[F]) -> (Vec<F>, Vec<F>) {
    let d = g.len();
    let mut y = vec![F::ZERO; x.len()];
    let mut scales = Vec::with_capacity(x.len() / d);
    for (row, out) in x.chunks_exact(d).zip(y.chunks_exact_mut(d)) {
        let mean = row.iter().map(|v| v.wide() * v.wide()).sum::<f64>() / d as f64;
        let scale = F::of(1.0 / (mean + EPSILON).sqrt());
        for ((o, v), g) in out.iter_mut().zip(row).zip(g) {
            *o = *v * scale * *g;
        }
        scales.push(scale);
    }
    (y, scales)
}

/// The gradient of the input of `norm`; adds that of g to dg.
fn norm_back<F: Real>(x: &[F], scales: &[F], g: &[F], dy: &[F], dg: &mut [F]) -> Vec<F> {
    let d = g.len();
    let mut dx = vec![F::ZERO; x.len()];
    for (index, scale) in scales.iter().enumerate() {
        let (row, dy) = (
            &x[index * d..(index + 1) * d],
            &dy[index * d..(index + 1) * d],
        );
        let out = &mut dx[index * d..(index + 1) * d];
        let mut dot = 0.0;
        for j in 0..d {
            dot += (g[j] * dy[j]).wide() * row[j].wide();
        }
        let pull = F::of(dot / d as f64) * *scale * *scale * *scale;
        for j in 0..d {
            out[j] = *scale * g[j] * dy[j] - row[j] * pull;
            dg[j] += dy[j] * row[j] * *scale;
        }
    }
    dx
}

/// σ(x) for each value.
fn sigmoids<F: Real>(values: impl Iterator<Item = F>) -> Vec<F> {
    let mut found: Vec<F> = values.map(|v| -v).collect();
    F::exp_all(&mut found);
    for value in &mut found {
        *value = F::ONE / (F::ONE + *value);
    }
    found
}

/// What one block keeps for the way back.
struct Kept<F> {
    x: Vec<F>,
    scales1: Vec<F>,
    normed1: Vec<F>,
    qkv: Vec<F>,
    /// The attention weights of each row, head and position.
    weights: Vec<F>,
    attended: Vec<F>,
    x2: Vec<F>,
    scales2: Vec<F>,
    normed2: Vec<F>,
    gates: Vec<F>,
    sigmoids: Vec<F>,
    mixed: Vec<F>,
}

/// The sizes of one batch.
#[derive(Clone, Copy)]
struct Sizes {
    rows: usize,
    steps: usize,
    width: usize,
    heads: usize,
    hidden: usize,
}

impl Sizes {
    fn n(&self) -> usize {
        self.rows * self.steps
    }
    fn part(&self) -> usize {
        self.width / self.heads
    }
}

/// softmax(scale·q·kᵀ) under the causal mask, times v, for every row and head.
/// Gives the weights and the result.
fn attention<F: Real>(qkv: &[F], z: Sizes, threads: usize) -> (Vec<F>, Vec<F>) {
    let (t, d, h, part) = (z.steps, z.width, z.heads, z.part());
    let scale = F::of(1.0 / (part as f64).sqrt());
    let mut weights = vec![F::ZERO; z.rows * h * t * t];
    let mut attended = vec![F::ZERO; z.n() * d];
    let items: Vec<_> = weights
        .chunks_mut(h * t * t)
        .zip(attended.chunks_mut(t * d))
        .collect();
    share(threads, items, |b, (weights, attended)| {
        let rows = &qkv[b * t * 3 * d..(b + 1) * t * 3 * d];
        for head in 0..h {
            let (q, k, v) = (
                &rows[head * part..],
                &rows[d + head * part..],
                &rows[2 * d + head * part..],
            );
            let s = &mut weights[head * t * t..(head + 1) * t * t];
            F::gemm(
                Plain,
                Turned,
                t,
                t,
                part,
                scale,
                q,
                3 * d,
                k,
                3 * d,
                F::ZERO,
                s,
                t,
            );
            for i in 0..t {
                let row = &mut s[i * t..(i + 1) * t];
                let (seen, later) = row.split_at_mut(i + 1);
                let mut top = seen[0];
                for value in seen.iter() {
                    if *value > top {
                        top = *value;
                    }
                }
                for value in seen.iter_mut() {
                    *value -= top;
                }
                F::exp_all(seen);
                let total = F::of(seen.iter().map(|v| v.wide()).sum::<f64>());
                for value in seen.iter_mut() {
                    *value = *value / total;
                }
                later.fill(F::ZERO);
            }
            let out = &mut attended[head * part..];
            F::gemm(
                Plain,
                Plain,
                t,
                part,
                t,
                F::ONE,
                s,
                t,
                v,
                3 * d,
                F::ZERO,
                out,
                d,
            );
        }
    });
    (weights, attended)
}

/// The gradient of q, k and v from that of the attention's result.
fn attention_back<F: Real>(
    qkv: &[F],
    weights: &[F],
    d_attended: &[F],
    z: Sizes,
    threads: usize,
) -> Vec<F> {
    let (t, d, h, part) = (z.steps, z.width, z.heads, z.part());
    let scale = F::of(1.0 / (part as f64).sqrt());
    let mut d_qkv = vec![F::ZERO; z.n() * 3 * d];
    let items: Vec<_> = d_qkv.chunks_mut(t * 3 * d).collect();
    share(threads, items, |b, d_rows| {
        let rows = &qkv[b * t * 3 * d..(b + 1) * t * 3 * d];
        let d_out = &d_attended[b * t * d..(b + 1) * t * d];
        let mut d_s = vec![F::ZERO; t * t];
        for head in 0..h {
            let (q, k, v) = (
                &rows[head * part..],
                &rows[d + head * part..],
                &rows[2 * d + head * part..],
            );
            let p = &weights[(b * h + head) * t * t..(b * h + head + 1) * t * t];
            let d_o = &d_out[head * part..];
            // ∂L/∂P = dO·vᵀ, and ∂L/∂v = Pᵀ·dO.
            F::gemm(
                Plain,
                Turned,
                t,
                t,
                part,
                F::ONE,
                d_o,
                d,
                v,
                3 * d,
                F::ZERO,
                &mut d_s,
                t,
            );
            let d_v = &mut d_rows[2 * d + head * part..];
            F::gemm(
                Turned,
                Plain,
                t,
                part,
                t,
                F::ONE,
                p,
                t,
                d_o,
                d,
                F::ZERO,
                d_v,
                3 * d,
            );
            // Through the softmax of each row: P ⊙ (dP − Σ dP⊙P).
            for i in 0..t {
                let (p, d_p) = (&p[i * t..(i + 1) * t], &mut d_s[i * t..(i + 1) * t]);
                let dot: f64 = (0..=i).map(|j| (d_p[j] * p[j]).wide()).sum();
                let dot = F::of(dot);
                for j in 0..t {
                    d_p[j] = if j <= i {
                        p[j] * (d_p[j] - dot)
                    } else {
                        F::ZERO
                    };
                }
            }
            let d_q = &mut d_rows[head * part..];
            F::gemm(
                Plain,
                Plain,
                t,
                part,
                t,
                scale,
                &d_s,
                t,
                k,
                3 * d,
                F::ZERO,
                d_q,
                3 * d,
            );
            let d_k = &mut d_rows[d + head * part..];
            F::gemm(
                Turned,
                Plain,
                t,
                part,
                t,
                scale,
                &d_s,
                t,
                q,
                3 * d,
                F::ZERO,
                d_k,
                3 * d,
            );
        }
    });
    d_qkv
}

/// silu(gate)·value for each row of [gate, value]; gives it and the sigmoids.
fn swiglu<F: Real>(gates: &[F], hidden: usize) -> (Vec<F>, Vec<F>) {
    let wide = 2 * hidden;
    let sig = sigmoids(
        gates
            .chunks_exact(wide)
            .flat_map(|row| row[..hidden].iter().copied()),
    );
    let mut mixed = vec![F::ZERO; sig.len()];
    for ((row, out), sig) in gates
        .chunks_exact(wide)
        .zip(mixed.chunks_exact_mut(hidden))
        .zip(sig.chunks_exact(hidden))
    {
        for j in 0..hidden {
            out[j] = row[j] * sig[j] * row[hidden + j];
        }
    }
    (mixed, sig)
}

fn swiglu_back<F: Real>(gates: &[F], sig: &[F], d_mixed: &[F], hidden: usize) -> Vec<F> {
    let wide = 2 * hidden;
    let mut d_gates = vec![F::ZERO; gates.len()];
    for index in 0..sig.len() / hidden {
        let row = &gates[index * wide..(index + 1) * wide];
        let (sig, d_m) = (
            &sig[index * hidden..(index + 1) * hidden],
            &d_mixed[index * hidden..(index + 1) * hidden],
        );
        let out = &mut d_gates[index * wide..(index + 1) * wide];
        for j in 0..hidden {
            let (gate, value, s) = (row[j], row[hidden + j], sig[j]);
            out[j] = d_m[j] * value * s * (F::ONE + gate * (F::ONE - s));
            out[hidden + j] = d_m[j] * gate * s;
        }
    }
    d_gates
}

impl<F: Real> Weights<F> {
    fn part(&self, layer: usize, part: usize) -> &[F] {
        &self.tensors[block(layer, part)]
    }

    /// The loss of each predicted id, 0 where the next id is padding; with a
    /// gradient, ∂(mean loss)/∂weights is written to it, overwriting what it held.
    pub fn run(
        &self,
        batch: &Batch,
        gradient: Option<&mut Weights<F>>,
        threads: usize,
    ) -> Result<Vec<f64>, String> {
        let shape = self.shape;
        if batch.length < 2
            || batch.length > POSITIONS + 1
            || !batch.ids.len().is_multiple_of(batch.length)
        {
            return Err("Rows must hold 2 to 129 ids".into());
        }
        if let Some(found) = batch
            .ids
            .iter()
            .find(|id| usize::from(**id) >= shape.vocabulary)
        {
            return Err(format!("The id {found} is past the vocabulary"));
        }
        let z = Sizes {
            rows: batch.rows(),
            steps: batch.length - 1,
            width: shape.width,
            heads: shape.heads,
            hidden: shape.hidden,
        };
        let (n, d, v, f) = (z.n(), z.width, shape.vocabulary, z.hidden);
        let mut read = Vec::with_capacity(n);
        let mut next = Vec::with_capacity(n);
        for row in batch.ids.chunks_exact(batch.length) {
            read.extend(row[..z.steps].iter().map(|id| usize::from(*id)));
            next.extend(row[1..].iter().map(|id| usize::from(*id)));
        }
        let predicted = next.iter().filter(|id| **id != 0).count();
        let (tokens, places) = (&self.tensors[TOKENS], &self.tensors[PLACES]);
        let mut x = vec![F::ZERO; n * d];
        for (index, (out, id)) in x.chunks_exact_mut(d).zip(&read).enumerate() {
            let place = index % z.steps;
            for ((o, e), p) in out
                .iter_mut()
                .zip(&tokens[id * d..(id + 1) * d])
                .zip(&places[place * d..(place + 1) * d])
            {
                *o = *e + *p;
            }
        }
        let keep = gradient.is_some();
        let mut kept = Vec::new();
        for layer in 0..shape.layers {
            let (normed1, scales1) = norm(&x, self.part(layer, ATTENTION_NORM));
            let qkv = linear(&normed1, n, d, self.part(layer, QKV), 3 * d);
            let (weights, attended) = attention(&qkv, z, threads);
            let out = linear(&attended, n, d, self.part(layer, ATTENTION_OUT), d);
            let mut x2 = x.clone();
            for (a, b) in x2.iter_mut().zip(&out) {
                *a += *b;
            }
            let (normed2, scales2) = norm(&x2, self.part(layer, FF_NORM));
            let gates = linear(&normed2, n, d, self.part(layer, FF_IN), 2 * f);
            let (mixed, sig) = swiglu(&gates, f);
            let out = linear(&mixed, n, f, self.part(layer, FF_OUT), d);
            let mut x3 = x2.clone();
            for (a, b) in x3.iter_mut().zip(&out) {
                *a += *b;
            }
            if keep {
                kept.push(Kept {
                    x,
                    scales1,
                    normed1,
                    qkv,
                    weights,
                    attended,
                    x2,
                    scales2,
                    normed2,
                    gates,
                    sigmoids: sig,
                    mixed,
                });
            }
            x = x3;
        }
        let (last, last_scales) = norm(&x, &self.tensors[OUTPUT_NORM]);
        let share_of_each = F::of(1.0 / predicted.max(1) as f64);
        let mut losses = vec![0.0; n];
        let mut d_last = if keep {
            vec![F::ZERO; n * d]
        } else {
            Vec::new()
        };
        let mut d_tokens = if keep {
            vec![F::ZERO; v * d]
        } else {
            Vec::new()
        };
        let mut logits = vec![F::ZERO; LOGIT_ROWS.min(n) * v];
        for start in (0..n).step_by(LOGIT_ROWS) {
            let count = LOGIT_ROWS.min(n - start);
            let logits = &mut logits[..count * v];
            let rows = &last[start * d..(start + count) * d];
            F::gemm(
                Plain,
                Turned,
                count,
                v,
                d,
                F::ONE,
                rows,
                d,
                tokens,
                d,
                F::ZERO,
                logits,
                v,
            );
            let items: Vec<_> = logits
                .chunks_mut(v)
                .zip(losses[start..start + count].iter_mut())
                .collect();
            share(threads, items, |index, (row, loss)| {
                let wanted = next[start + index];
                if wanted == 0 {
                    row.fill(F::ZERO);
                    return;
                }
                let mut top = row[0];
                for value in row.iter() {
                    if *value > top {
                        top = *value;
                    }
                }
                for value in row.iter_mut() {
                    *value -= top;
                }
                let chosen = row[wanted].wide();
                F::exp_all(row);
                let total: f64 = row.iter().map(|v| v.wide()).sum();
                *loss = total.ln() - chosen;
                if keep {
                    let each = share_of_each / F::of(total);
                    for value in row.iter_mut() {
                        *value *= each;
                    }
                    row[wanted] -= share_of_each;
                }
            });
            if keep {
                let d_rows = &mut d_last[start * d..(start + count) * d];
                F::gemm(
                    Plain,
                    Plain,
                    count,
                    d,
                    v,
                    F::ONE,
                    logits,
                    v,
                    tokens,
                    d,
                    F::ZERO,
                    d_rows,
                    d,
                );
                F::gemm(
                    Turned,
                    Plain,
                    v,
                    d,
                    count,
                    F::ONE,
                    logits,
                    v,
                    rows,
                    d,
                    F::ONE,
                    &mut d_tokens,
                    d,
                );
            }
        }
        let Some(gradient) = gradient else {
            return Ok(losses);
        };
        if gradient.shape != shape {
            return Err("The gradient has another shape".into());
        }
        gradient.fill_zero();
        gradient.tensors[TOKENS] = d_tokens;
        let mut d_x = norm_back(
            &x,
            &last_scales,
            &self.tensors[OUTPUT_NORM],
            &d_last,
            &mut gradient.tensors[OUTPUT_NORM],
        );
        for (layer, kept) in kept.iter().enumerate().rev() {
            let grad = |part| block(layer, part);
            // x3 = x2 + Wout·mixed
            let d_mixed = linear_back(
                &kept.mixed,
                &d_x,
                n,
                f,
                self.part(layer, FF_OUT),
                d,
                &mut gradient.tensors[grad(FF_OUT)],
                true,
            );
            let d_gates = swiglu_back(&kept.gates, &kept.sigmoids, &d_mixed, f);
            let d_normed2 = linear_back(
                &kept.normed2,
                &d_gates,
                n,
                d,
                self.part(layer, FF_IN),
                2 * f,
                &mut gradient.tensors[grad(FF_IN)],
                true,
            );
            let through = norm_back(
                &kept.x2,
                &kept.scales2,
                self.part(layer, FF_NORM),
                &d_normed2,
                &mut gradient.tensors[grad(FF_NORM)],
            );
            for (a, b) in d_x.iter_mut().zip(&through) {
                *a += *b;
            }
            // x2 = x + Wo·attention
            let d_attended = linear_back(
                &kept.attended,
                &d_x,
                n,
                d,
                self.part(layer, ATTENTION_OUT),
                d,
                &mut gradient.tensors[grad(ATTENTION_OUT)],
                true,
            );
            let d_qkv = attention_back(&kept.qkv, &kept.weights, &d_attended, z, threads);
            let d_normed1 = linear_back(
                &kept.normed1,
                &d_qkv,
                n,
                d,
                self.part(layer, QKV),
                3 * d,
                &mut gradient.tensors[grad(QKV)],
                true,
            );
            let through = norm_back(
                &kept.x,
                &kept.scales1,
                self.part(layer, ATTENTION_NORM),
                &d_normed1,
                &mut gradient.tensors[grad(ATTENTION_NORM)],
            );
            for (a, b) in d_x.iter_mut().zip(&through) {
                *a += *b;
            }
        }
        // Both embeddings, row by row in order.
        for (index, (row, id)) in d_x.chunks_exact(d).zip(&read).enumerate() {
            let place = index % z.steps;
            for (a, b) in gradient.tensors[TOKENS][id * d..(id + 1) * d]
                .iter_mut()
                .zip(row)
            {
                *a += *b;
            }
            for (a, b) in gradient.tensors[PLACES][place * d..(place + 1) * d]
                .iter_mut()
                .zip(row)
            {
                *a += *b;
            }
        }
        Ok(losses)
    }

    /// The mean loss over the predicted ids, as `token_loss` of `model.py`, and
    /// how many there were.
    pub fn loss(
        &self,
        batch: &Batch,
        gradient: Option<&mut Weights<F>>,
        threads: usize,
    ) -> Result<(f64, usize), String> {
        let predicted = (0..batch.rows())
            .flat_map(|row| batch.ids[row * batch.length + 1..(row + 1) * batch.length].iter())
            .filter(|id| **id != 0)
            .count();
        let losses = self.run(batch, gradient, threads)?;
        Ok((
            losses.iter().sum::<f64>() / predicted.max(1) as f64,
            predicted,
        ))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const SMALL: Shape = Shape {
        vocabulary: 11,
        width: 8,
        layers: 2,
        heads: 2,
        hidden: 6,
    };

    /// Weights with norms that are not all 1, so that their gradients count.
    pub fn uneven(shape: Shape, seed: u64) -> Weights<f64> {
        let mut found = Weights::initial(shape, seed);
        let mut chance = Chance::new(seed + 1);
        for (index, (_, dims)) in shape.tensors().into_iter().enumerate() {
            if dims.len() == 1 {
                for value in &mut found.tensors[index] {
                    *value = 0.5 + chance.unit();
                }
            }
        }
        found
    }

    /// Two rows, padding read and padding at the end that is not predicted.
    pub const IDS: [u16; 14] = [1, 5, 9, 4, 7, 2, 0, 1, 3, 10, 2, 0, 0, 0];

    fn numeric(weights: &Weights<f64>, batch: &Batch, index: usize, at: usize) -> f64 {
        let step = 1e-6;
        let mut moved = weights.clone();
        moved.tensors[index][at] += step;
        let up = moved.loss(batch, None, 1).unwrap().0;
        moved.tensors[index][at] -= 2.0 * step;
        let down = moved.loss(batch, None, 1).unwrap().0;
        (up - down) / (2.0 * step)
    }

    #[test]
    fn every_parameter_gets_the_gradient_that_differences_find() {
        let weights = uneven(SMALL, 3);
        let batch = Batch {
            ids: &IDS,
            length: 7,
        };
        let mut gradient = Weights::zeros(SMALL);
        weights.loss(&batch, Some(&mut gradient), 1).unwrap();
        let mut chance = Chance::new(9);
        for (index, (name, _)) in SMALL.tensors().into_iter().enumerate() {
            let size = weights.tensors[index].len();
            let mut places: Vec<usize> = (0..8).map(|_| chance.below(size)).collect();
            if index == PLACES {
                // The positions read, and one that is not.
                places = vec![0, 8 * 3 + 2, 8 * 5 + 7, 8 * 6, 8 * 100];
            }
            for at in places {
                let wanted = numeric(&weights, &batch, index, at);
                let got = gradient.tensors[index][at];
                assert!(
                    (got - wanted).abs() <= 1e-7 + 1e-6 * wanted.abs(),
                    "{name}[{at}]: {got} against {wanted}"
                );
            }
        }
        assert!(gradient.tensors[PLACES][8 * 6..].iter().all(|v| *v == 0.0));
    }

    #[test]
    fn rows_without_anything_to_predict_count_for_nothing() {
        let weights = uneven(SMALL, 4);
        let batch = Batch {
            ids: &IDS,
            length: 7,
        };
        let losses = weights.run(&batch, None, 1).unwrap();
        assert_eq!(losses.len(), 12);
        assert_eq!(losses.iter().filter(|l| **l == 0.0).count(), 4);
        let (mean, predicted) = weights.loss(&batch, None, 1).unwrap();
        assert_eq!(predicted, 8);
        assert!((mean - losses.iter().sum::<f64>() / 8.0).abs() < 1e-12);
        let empty = [1u16, 0, 0];
        assert_eq!(
            weights
                .loss(
                    &Batch {
                        ids: &empty,
                        length: 3
                    },
                    None,
                    1
                )
                .unwrap(),
            (0.0, 0)
        );
        assert!(weights
            .loss(
                &Batch {
                    ids: &[1, 11],
                    length: 2
                },
                None,
                1
            )
            .is_err());
        assert!(weights
            .loss(
                &Batch {
                    ids: &[1],
                    length: 1
                },
                None,
                1
            )
            .is_err());
    }

    #[test]
    fn a_later_id_never_changes_the_loss_of_an_earlier_one() {
        let weights = uneven(SMALL, 5);
        let first = weights
            .run(
                &Batch {
                    ids: &[1, 5, 9, 4, 7],
                    length: 5,
                },
                None,
                1,
            )
            .unwrap();
        let second = weights
            .run(
                &Batch {
                    ids: &[1, 5, 9, 4, 3],
                    length: 5,
                },
                None,
                1,
            )
            .unwrap();
        assert_eq!(first[..3], second[..3]);
        assert_ne!(first[3], second[3]);
    }

    #[test]
    fn threads_change_no_bit() {
        let shape = Shape {
            vocabulary: 40,
            width: 12,
            layers: 2,
            heads: 3,
            hidden: 10,
        };
        let weights: Weights<f32> = Weights::initial(shape, 8);
        let ids: Vec<u16> = (0..6 * 17).map(|i| (i * 7 % 39 + 1) as u16).collect();
        let batch = Batch {
            ids: &ids,
            length: 17,
        };
        let mut one = Weights::zeros(shape);
        let mut four = Weights::zeros(shape);
        let a = weights.loss(&batch, Some(&mut one), 1).unwrap();
        let b = weights.loss(&batch, Some(&mut four), 4).unwrap();
        assert_eq!(a, b);
        assert_eq!(one, four);
    }

    #[test]
    fn starting_weights_have_the_spread_of_mlx() {
        let weights: Weights<f64> = Weights::initial(Shape::TRAINED, 1);
        assert_eq!(Shape::TRAINED.parameters(), 3_368_640);
        let spread = |values: &[f64]| {
            (values.iter().map(|v| v * v).sum::<f64>() / values.len() as f64).sqrt()
        };
        assert!((spread(&weights.tensors[TOKENS]) - (1.0f64 / 192.0).sqrt()).abs() < 1e-3);
        let qkv = &weights.tensors[block(0, QKV)];
        let bound = (1.0f64 / 192.0).sqrt();
        assert!(qkv.iter().all(|v| v.abs() <= bound));
        assert!((spread(qkv) - bound / 3f64.sqrt()).abs() < 1e-3);
        let ff_out = &weights.tensors[block(3, FF_OUT)];
        assert!(ff_out.iter().all(|v| v.abs() <= (1.0f64 / 512.0).sqrt()));
        assert!(weights.tensors[OUTPUT_NORM].iter().all(|v| *v == 1.0));
        assert_eq!(Weights::<f64>::initial(Shape::TRAINED, 1), weights);
    }

    /// Each step on its own, against differences of a sum of its output.
    #[test]
    fn each_step_back_is_that_of_differences() {
        let mut chance = Chance::new(21);
        let mut random =
            |count: usize| -> Vec<f64> { (0..count).map(|_| chance.unit() * 2.0 - 1.0).collect() };
        // A fixed weighting of the outputs makes a loss of any shape.
        let check = |input: &[f64],
                     weights: &[f64],
                     gradient: &[f64],
                     forward: &dyn Fn(&[f64]) -> Vec<f64>| {
            for at in 0..input.len() {
                let mut moved = input.to_vec();
                moved[at] += 1e-6;
                let up: f64 = forward(&moved)
                    .iter()
                    .zip(weights)
                    .map(|(a, b)| a * b)
                    .sum();
                moved[at] -= 2e-6;
                let down: f64 = forward(&moved)
                    .iter()
                    .zip(weights)
                    .map(|(a, b)| a * b)
                    .sum();
                let wanted = (up - down) / 2e-6;
                assert!(
                    (gradient[at] - wanted).abs() < 1e-7 + 1e-6 * wanted.abs(),
                    "{at}: {} {wanted}",
                    gradient[at]
                );
            }
        };
        // RMSNorm: of its input, and of its weights.
        let (x, g) = (random(3 * 5), random(5));
        let out = random(15);
        let (_, scales) = norm(&x, &g);
        let mut dg = vec![0.0; 5];
        let dx = norm_back(&x, &scales, &g, &out, &mut dg);
        check(&x, &out, &dx, &|x| norm(x, &g).0);
        check(&g, &out, &dg, &|g| norm(&x, g).0);
        // SwiGLU.
        let gates = random(4 * 6);
        let out = random(4 * 3);
        let (_, sig) = swiglu(&gates, 3);
        let d = swiglu_back(&gates, &sig, &out, 3);
        check(&gates, &out, &d, &|gates| swiglu(gates, 3).0);
        // Causal attention, two rows of four steps, two heads of two.
        let z = Sizes {
            rows: 2,
            steps: 4,
            width: 4,
            heads: 2,
            hidden: 1,
        };
        let qkv = random(z.n() * 12);
        let out = random(z.n() * 4);
        let (weights, _) = attention(&qkv, z, 1);
        let d = attention_back(&qkv, &weights, &out, z, 2);
        check(&qkv, &out, &d, &|qkv| attention(qkv, z, 1).1);
        // A linear layer.
        let (x, w) = (random(3 * 4), random(5 * 4));
        let out = random(3 * 5);
        let mut dw = vec![0.0; 20];
        let dx = linear_back(&x, &out, 3, 4, &w, 5, &mut dw, true);
        check(&x, &out, &dx, &|x| linear(x, 3, 4, &w, 5));
        check(&w, &out, &dw, &|w| linear(&x, 3, 4, w, 5));
    }
}
