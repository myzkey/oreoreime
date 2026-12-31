//! The arithmetic of the model: products with a weight matrix, and the few
//! functions between them.
//!
//! All of it is plain Rust on fixed-size arrays, which the compiler turns into
//! vector instructions; there are no intrinsics. `FUSED` says whether a product
//! and a sum are one instruction with one rounding. That is so on every AArch64
//! CPU, and on x86-64 CPUs with AVX2 and FMA, for which the same code is built a
//! second time and chosen at run time (`Vector`). `Portable` needs neither.
//!
//! Every output is summed in one fixed order, so a result does not depend on
//! how rows are split among threads. Accelerate is an adapter for Apple
//! systems, built only with the `accelerate` feature; its order of summation is
//! Apple's.

/// Proof that this CPU has the instructions of the faster build. Only `detect`
/// makes one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vector(());

impl Vector {
    pub fn detect() -> Option<Self> {
        #[cfg(target_arch = "x86_64")]
        let found = std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma");
        #[cfg(not(target_arch = "x86_64"))]
        let found = cfg!(all(target_arch = "aarch64", target_feature = "neon"));
        found.then_some(Self(()))
    }
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
use super::vector;

/// Which code computes the products.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kernel {
    /// Plain Rust on any CPU; the reference.
    Portable,
    /// The same with fused products, on a CPU found to have them.
    Vector(Vector),
    /// Apple's BLAS (`cblas_sgemm`).
    #[cfg(all(feature = "accelerate", target_vendor = "apple"))]
    Accelerate,
}

/// Outputs computed side by side, on every CPU: the width of a packed panel.
pub const LANES: usize = 16;
/// Rows of input taken through all panels before the next ones, so that both
/// stay in the nearest cache.
const BAND: usize = 24;

/// A weight matrix of `n` rows of `k`, as `Linear` stores it, kept in the
/// order its kernel reads it: once in memory, not twice.
pub struct Matrix {
    n: usize,
    k: usize,
    /// In panels of `LANES` rows, the last one filled up with zeros: for each
    /// of the `k` columns, its value in each row of the panel. Otherwise row
    /// after row.
    packed: bool,
    values: Vec<f32>,
}

impl Matrix {
    pub fn bytes(&self) -> usize {
        self.values.len() * 4
    }

    /// Adds row `i` to `out`.
    pub fn add_row(&self, i: usize, out: &mut [f32]) {
        assert!(i < self.n && out.len() == self.k);
        if self.packed {
            let panel = &self.values[i / LANES * LANES * self.k..][..LANES * self.k];
            for (o, line) in out.iter_mut().zip(panel.chunks_exact(LANES)) {
                *o += line[i % LANES];
            }
        } else {
            for (o, v) in out.iter_mut().zip(&self.values[i * self.k..]) {
                *o += v;
            }
        }
    }

    /// Row `i` times `x`, summed as `product` sums it, so that it is the same
    /// to the last bit. For packed matrices.
    #[inline(always)]
    pub fn row_dot<const FUSED: bool>(&self, i: usize, x: &[f32]) -> f32 {
        assert!(self.packed && i < self.n && x.len() == self.k);
        let panel = &self.values[i / LANES * LANES * self.k..][..LANES * self.k];
        x.iter()
            .zip(panel.chunks_exact(LANES))
            .fold(0f32, |sum, (v, line)| {
                add_product::<FUSED>(sum, line[i % LANES], *v)
            })
    }
}

impl Kernel {
    /// The fastest plain Rust this CPU can run.
    pub fn cpu() -> Self {
        Vector::detect().map_or(Self::Portable, Self::Vector)
    }
    pub fn parse(name: &str) -> Result<Self, String> {
        match name {
            "cpu" => Ok(Self::cpu()),
            "portable" => Ok(Self::Portable),
            #[cfg(all(feature = "accelerate", target_vendor = "apple"))]
            "accelerate" => Ok(Self::Accelerate),
            #[cfg(not(all(feature = "accelerate", target_vendor = "apple")))]
            "accelerate" => Err("This build has no Accelerate kernel".into()),
            _ => Err("Unknown kernel".into()),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Portable => "portable",
            Self::Vector(_) if cfg!(target_arch = "x86_64") => "avx2",
            Self::Vector(_) => "neon",
            #[cfg(all(feature = "accelerate", target_vendor = "apple"))]
            Self::Accelerate => "accelerate",
        }
    }
    /// Whether a row computed among others is the same to the last bit as one
    /// computed alone: only then may it be used again.
    pub fn is_exact(self) -> bool {
        match self {
            Self::Portable | Self::Vector(_) => true,
            #[cfg(all(feature = "accelerate", target_vendor = "apple"))]
            Self::Accelerate => false,
        }
    }
    /// Rows of logits made at once: the only part as wide as the vocabulary.
    /// Few for plain Rust; more for a BLAS, which is faster on larger products.
    pub fn logit_rows(self) -> usize {
        match self {
            Self::Portable | Self::Vector(_) => BAND,
            #[cfg(all(feature = "accelerate", target_vendor = "apple"))]
            Self::Accelerate => 128,
        }
    }

    /// Takes `n` rows of `k` values in the order this kernel wants them.
    pub fn matrix(self, values: Vec<f32>, n: usize, k: usize) -> Matrix {
        assert!(k > 0 && values.len() == n * k);
        let packed = match self {
            Self::Portable | Self::Vector(_) => true,
            #[cfg(all(feature = "accelerate", target_vendor = "apple"))]
            Self::Accelerate => false,
        };
        let values = if packed {
            let mut found = vec![0f32; n.div_ceil(LANES) * LANES * k];
            for (panel, rows) in found
                .chunks_exact_mut(LANES * k)
                .zip(values.chunks(LANES * k))
            {
                for (lane, row) in rows.chunks_exact(k).enumerate() {
                    for (line, v) in panel.chunks_exact_mut(LANES).zip(row) {
                        line[lane] = *v;
                    }
                }
            }
            found
        } else {
            values
        };
        Matrix {
            n,
            k,
            packed,
            values,
        }
    }

    /// `out = a · wᵀ` for `a` of `m` rows.
    #[inline(always)]
    pub fn matmul(self, a: &[f32], m: usize, w: &Matrix, out: &mut [f32]) {
        assert!(a.len() >= m * w.k && out.len() >= m * w.n);
        if m == 0 || w.n == 0 {
            return;
        }
        match self {
            Self::Portable => product(a, m, w, out, Plain),
            #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
            Self::Vector(vector) => product(a, m, w, out, vector),
            #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
            Self::Vector(_) => unreachable!("no CPU of this kind has them"),
            #[cfg(all(feature = "accelerate", target_vendor = "apple"))]
            Self::Accelerate => accelerate::sgemm(a, m, w.k, &w.values, w.n, out),
        }
    }
}

/// `sum + x · y`, rounded once or twice. Unfused where the CPU may lack the
/// instruction: a call to a library would take many times as long.
#[inline(always)]
fn add_product<const FUSED: bool>(sum: f32, x: f32, y: f32) -> f32 {
    if FUSED {
        x.mul_add(y, sum)
    } else {
        sum + x * y
    }
}

type Line = [f32; LANES];

/// `R` rows against one panel. Each output is summed from the first column to
/// the last whatever `R` is.
trait Tile: Copy {
    fn tile<const R: usize>(self, rows: [&[f32]; R], panel: &[Line]) -> [Line; R];
}

/// On any CPU, without fused products.
#[derive(Clone, Copy)]
struct Plain;

impl Tile for Plain {
    #[inline(always)]
    fn tile<const R: usize>(self, rows: [&[f32]; R], panel: &[Line]) -> [Line; R] {
        let mut sums = [[0f32; LANES]; R];
        for (p, line) in panel.iter().enumerate() {
            for (sum, row) in sums.iter_mut().zip(&rows) {
                let v = row[p];
                for l in 0..LANES {
                    sum[l] += line[l] * v;
                }
            }
        }
        sums
    }
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
impl Tile for Vector {
    #[inline(always)]
    fn tile<const R: usize>(self, rows: [&[f32]; R], panel: &[Line]) -> [Line; R] {
        // SAFETY: a `Vector` exists only if this CPU has the instructions that
        // `vector::tile` is built for, and that is all it asks for.
        #[allow(unused_unsafe)]
        unsafe {
            vector::tile(rows, panel)
        }
    }
}

/// All of `out`: six rows at a time, as many as leave registers for the rest,
/// and what remains of a band in as few steps as possible.
#[inline(always)]
fn product(a: &[f32], m: usize, w: &Matrix, out: &mut [f32], with: impl Tile) {
    let (n, k) = (w.n, w.k);
    let (lines, _) = w.values.as_chunks::<LANES>();
    for first in (0..m).step_by(BAND) {
        let last = (first + BAND).min(m);
        for (index, panel) in lines.chunks_exact(k).enumerate() {
            let mut i = first;
            while i < last {
                let at = (i, index * LANES);
                i += match last - i {
                    1 => rows::<1>(a, at, panel, n, out, with),
                    2 => rows::<2>(a, at, panel, n, out, with),
                    3 => rows::<3>(a, at, panel, n, out, with),
                    4 => rows::<4>(a, at, panel, n, out, with),
                    5 => rows::<5>(a, at, panel, n, out, with),
                    _ => rows::<6>(a, at, panel, n, out, with),
                };
            }
        }
    }
}

/// Writes `R` rows of one panel's columns, from row `i` and `column` on, and
/// says how many they are.
#[inline(always)]
fn rows<const R: usize>(
    a: &[f32],
    (i, column): (usize, usize),
    panel: &[Line],
    n: usize,
    out: &mut [f32],
    with: impl Tile,
) -> usize {
    let k = panel.len();
    let sums = with.tile::<R>(std::array::from_fn(|r| &a[(i + r) * k..][..k]), panel);
    let width = LANES.min(n - column);
    for (r, sums) in sums.iter().enumerate() {
        let out = &mut out[(i + r) * n + column..][..width];
        // A copy of a size known when compiled is a few stores, not a call.
        match out.as_chunks_mut::<LANES>().0 {
            [whole] => *whole = *sums,
            _ => out.copy_from_slice(&sums[..width]),
        }
    }
    R
}

/// Σ x·y, eight lanes at a time.
#[inline(always)]
pub fn dot<const FUSED: bool>(x: &[f32], y: &[f32]) -> f32 {
    let mut lanes = [0f32; 8];
    let ((xs, xr), (ys, yr)) = (x.as_chunks::<8>(), y.as_chunks::<8>());
    for (x, y) in xs.iter().zip(ys) {
        for l in 0..8 {
            lanes[l] = add_product::<FUSED>(lanes[l], x[l], y[l]);
        }
    }
    for (lane, (x, y)) in lanes.iter_mut().zip(xr.iter().zip(yr)) {
        *lane = add_product::<FUSED>(*lane, *x, *y);
    }
    total(lanes)
}

#[inline(always)]
fn total(lanes: [f32; 8]) -> f32 {
    ((lanes[0] + lanes[1]) + (lanes[2] + lanes[3]))
        + ((lanes[4] + lanes[5]) + (lanes[6] + lanes[7]))
}

/// `out += scale · x`.
#[inline(always)]
pub fn add_scaled<const FUSED: bool>(out: &mut [f32], scale: f32, x: &[f32]) {
    for (o, v) in out.iter_mut().zip(x) {
        *o = add_product::<FUSED>(*o, scale, *v);
    }
}

/// e^x for x <= 0 to about one unit in the last place (Cephes' `expf`),
/// written without branches so that eight lanes are computed at once.
#[inline(always)]
pub fn exp_negative<const FUSED: bool>(x: f32) -> f32 {
    const LOG2E: f32 = std::f32::consts::LOG2_E;
    const LN2_HI: f32 = 0.693_359_4;
    const LN2_LO: f32 = -2.121_944_4e-4;
    // Below this e^x is under the smallest normal f32: it adds nothing to a
    // sum that holds a 1.
    let x = x.max(-87.0);
    // Round to nearest by the 1.5·2^23 trick; exact for |n| < 2^22.
    let n = (x * LOG2E + 12_582_912.0) - 12_582_912.0;
    let next = |p: f32, r: f32, c: f32| add_product::<FUSED>(c, p, r);
    let r = next(-LN2_LO, n, next(-LN2_HI, n, x));
    let p = next(1.987_569_1e-4, r, 1.398_199_9e-3);
    let p = next(p, r, 8.333_452e-3);
    let p = next(p, r, 4.166_579_6e-2);
    let p = next(p, r, 1.666_666_5e-1);
    let p = next(p, r, 5e-1);
    let y = next(p, r * r, r) + 1.0;
    f32::from_bits(y.to_bits().wrapping_add(((n as i32) << 23) as u32))
}

/// x·σ(x), with e^-|x| so that the exponent never overflows.
#[inline(always)]
pub fn silu<const FUSED: bool>(x: f32) -> f32 {
    let t = exp_negative::<FUSED>(-x.abs());
    let sigmoid = if x >= 0.0 {
        1.0 / (1.0 + t)
    } else {
        t / (1.0 + t)
    };
    x * sigmoid
}

/// The largest of `values`, sixteen lanes at a time. Logits are finite.
#[inline(always)]
pub fn largest(values: &[f32]) -> f32 {
    let mut lanes = [f32::NEG_INFINITY; LANES];
    let mut chunks = values.chunks_exact(LANES);
    for chunk in &mut chunks {
        for l in 0..LANES {
            lanes[l] = if chunk[l] > lanes[l] {
                chunk[l]
            } else {
                lanes[l]
            };
        }
    }
    for (l, v) in chunks.remainder().iter().enumerate() {
        lanes[l] = lanes[l].max(*v);
    }
    lanes.iter().copied().fold(f32::NEG_INFINITY, f32::max)
}

/// Σ exp(v - largest) over `values`, every term at most 1.
#[inline(always)]
pub fn exp_sum<const FUSED: bool>(values: &[f32], largest: f32) -> f32 {
    let mut lanes = [0f32; LANES];
    let mut chunks = values.chunks_exact(LANES);
    for chunk in &mut chunks {
        for l in 0..LANES {
            lanes[l] += exp_negative::<FUSED>(chunk[l] - largest);
        }
    }
    for (l, v) in chunks.remainder().iter().enumerate() {
        lanes[l] += exp_negative::<FUSED>(v - largest);
    }
    lanes.iter().sum()
}

#[cfg(all(feature = "accelerate", target_vendor = "apple"))]
mod accelerate {
    #[link(name = "Accelerate", kind = "framework")]
    extern "C" {
        #[allow(clippy::too_many_arguments)]
        fn cblas_sgemm(
            order: i32,
            transpose_a: i32,
            transpose_b: i32,
            m: i32,
            n: i32,
            k: i32,
            alpha: f32,
            a: *const f32,
            lda: i32,
            b: *const f32,
            ldb: i32,
            beta: f32,
            c: *mut f32,
            ldc: i32,
        );
    }
    const ROW_MAJOR: i32 = 101;
    const NO_TRANSPOSE: i32 = 111;
    const TRANSPOSE: i32 = 112;

    pub fn sgemm(a: &[f32], m: usize, k: usize, w: &[f32], n: usize, out: &mut [f32]) {
        let fits = |v: usize| i32::try_from(v).expect("matrix too large for BLAS");
        // SAFETY: the caller checked that the slices hold m·k, n·k and m·n
        // values; BLAS reads and writes only those, and keeps no pointer.
        unsafe {
            cblas_sgemm(
                ROW_MAJOR,
                NO_TRANSPOSE,
                TRANSPOSE,
                fits(m),
                fits(n),
                fits(k),
                1.0,
                a.as_ptr(),
                fits(k),
                w.as_ptr(),
                fits(k),
                0.0,
                out.as_mut_ptr(),
                fits(n),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference(a: &[f32], m: usize, k: usize, w: &[f32], n: usize) -> Vec<f64> {
        let mut out = vec![0.0; m * n];
        for i in 0..m {
            for j in 0..n {
                out[i * n + j] = (0..k)
                    .map(|p| a[i * k + p] as f64 * w[j * k + p] as f64)
                    .sum();
            }
        }
        out
    }

    /// Every kernel on this CPU, with whether its products are fused.
    fn check(test: impl Fn(Kernel, &dyn Fn(&[f32], usize, &Matrix, &mut [f32]))) {
        let plain = Kernel::Portable;
        test(plain, &|a, m, w, out| plain.matmul(a, m, w, out));
        if let Some(vector) = Vector::detect() {
            let fused = Kernel::Vector(vector);
            // Without the instructions enabled this is slow on x86-64, but the
            // same: a fused product has one correct result.
            test(fused, &|a, m, w, out| fused.matmul(a, m, w, out));
        }
        #[cfg(all(feature = "accelerate", target_vendor = "apple"))]
        test(Kernel::Accelerate, &|a, m, w, out| {
            Kernel::Accelerate.matmul(a, m, w, out)
        });
    }

    #[test]
    fn matches_a_plain_product_for_awkward_shapes() {
        for (m, k, n) in [
            (1, 1, 1),
            (3, 5, 7),
            (4, 8, 16),
            (9, 13, 17),
            (31, 24, 33),
            (6, 192, 48),
        ] {
            let a: Vec<f32> = (0..m * k)
                .map(|i| ((i * 37 % 19) as f32 - 9.0) / 7.0)
                .collect();
            let w: Vec<f32> = (0..n * k)
                .map(|i| ((i * 53 % 23) as f32 - 11.0) / 5.0)
                .collect();
            check(|kernel, matmul| {
                let mut out = vec![f32::NAN; m * n];
                let matrix = kernel.matrix(w.clone(), n, k);
                matmul(&a, m, &matrix, &mut out);
                for (x, y) in out.iter().zip(reference(&a, m, k, &w, n)) {
                    assert!((*x as f64 - y).abs() <= 1e-4 * y.abs().max(1.0), "{x} {y}");
                }
                // Rows can be read back from whichever order they are kept in.
                for i in 0..n {
                    let mut row = vec![0f32; k];
                    matrix.add_row(i, &mut row);
                    assert_eq!(row, w[i * k..(i + 1) * k]);
                }
            });
        }
    }

    #[test]
    fn a_row_does_not_depend_on_its_neighbours() {
        // So splitting rows among threads cannot change a score.
        let (m, k, n) = (29, 21, 35);
        let a: Vec<f32> = (0..m * k).map(|i| (i as f32 * 0.37).sin()).collect();
        let w: Vec<f32> = (0..n * k).map(|i| (i as f32 * 0.11).cos()).collect();
        check(|kernel, matmul| {
            if kernel.name() == "accelerate" {
                return;
            }
            let matrix = kernel.matrix(w.clone(), n, k);
            let mut all = vec![0.0; m * n];
            matmul(&a, m, &matrix, &mut all);
            for row in 0..m {
                let mut one = vec![0.0; n];
                matmul(&a[row * k..(row + 1) * k], 1, &matrix, &mut one);
                assert_eq!(&all[row * n..(row + 1) * n], &one[..]);
            }
        });
    }

    #[test]
    fn exp_is_accurate_where_logits_fall() {
        exp_is_accurate::<false>();
        exp_is_accurate::<true>();
    }
    fn exp_is_accurate<const FUSED: bool>() {
        let mut x = 0f32;
        while x > -100.0 {
            let (got, want) = (exp_negative::<FUSED>(x) as f64, (x as f64).exp());
            let floor = if x < -87.0 { (-87f64).exp() } else { 0.0 };
            assert!(
                (got - want.max(floor)).abs() <= 4e-7 * want.max(floor),
                "{x}"
            );
            x -= 0.013;
        }
        let values: Vec<f32> = (0..1001).map(|i| -(i as f32) * 0.05).collect();
        let want: f64 = values.iter().map(|v| (*v as f64).exp()).sum();
        assert!((exp_sum::<FUSED>(&values, 0.0) as f64 - want).abs() < 1e-6 * want);
        assert_eq!(largest(&values), 0.0);
        assert_eq!(largest(&[-3.0, 7.5, 2.0]), 7.5);
    }

    #[test]
    fn silu_is_accurate() {
        silu_agrees::<false>();
        silu_agrees::<true>();
    }
    fn silu_agrees<const FUSED: bool>() {
        for i in -2000..2000 {
            let x = i as f32 * 0.05;
            let want = x as f64 / (1.0 + (-(x as f64)).exp());
            assert!(
                (silu::<FUSED>(x) as f64 - want).abs() <= 1e-6 * want.abs().max(1e-3),
                "{x}"
            );
        }
    }

    #[test]
    fn names() {
        assert_eq!(Kernel::parse("portable"), Ok(Kernel::Portable));
        assert_eq!(Kernel::parse("cpu"), Ok(Kernel::cpu()));
        assert!(Kernel::parse("gpu").is_err());
        assert_eq!(Kernel::Portable.name(), "portable");
    }
}
