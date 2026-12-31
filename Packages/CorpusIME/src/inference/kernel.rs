//! Matrix products for the model: `out = a · wᵀ`, with `a` of `m × k` and `w`
//! of `n × k`, both row-major, as `Linear` stores its weight.
//!
//! The portable kernel is plain Rust. Every output is one dot product summed in
//! one fixed order, so the result does not depend on how rows are split among
//! threads. Accelerate is an adapter for Apple systems, built only with the
//! `accelerate` feature; its order of summation is Apple's.

/// Which code computes the products.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kernel {
    /// Plain Rust on any CPU; the reference.
    Portable,
    /// Apple's BLAS (`cblas_sgemm`).
    #[cfg(all(feature = "accelerate", target_vendor = "apple"))]
    Accelerate,
}

impl Kernel {
    pub fn parse(name: &str) -> Result<Self, String> {
        match name {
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
            #[cfg(all(feature = "accelerate", target_vendor = "apple"))]
            Self::Accelerate => "accelerate",
        }
    }
    /// Rows of logits made at once: the only part as wide as the vocabulary.
    /// Few for the portable kernel; more for a BLAS, which is faster on larger
    /// products.
    pub fn logit_rows(self) -> usize {
        match self {
            Self::Portable => 16,
            #[cfg(all(feature = "accelerate", target_vendor = "apple"))]
            Self::Accelerate => 128,
        }
    }

    pub fn matmul(self, a: &[f32], m: usize, k: usize, w: &[f32], n: usize, out: &mut [f32]) {
        assert!(a.len() >= m * k && w.len() >= n * k && out.len() >= m * n);
        if m == 0 || n == 0 {
            return;
        }
        match self {
            Self::Portable => portable(a, m, k, w, n, out),
            #[cfg(all(feature = "accelerate", target_vendor = "apple"))]
            Self::Accelerate => accelerate::sgemm(a, m, k, w, n, out),
        }
    }
}

/// `R` rows of `a` against `C` rows of `w`, four lanes at a time; `k` is a
/// multiple of four. The lanes of one output are added the same way whatever
/// `R` and `C` are.
#[inline(always)]
fn tile<const R: usize, const C: usize>(
    a: &[f32],
    w: &[f32],
    out: &mut [f32],
    i: usize,
    j: usize,
    k: usize,
    n: usize,
) {
    let mut acc = [[[0f32; 4]; C]; R];
    let mut p = 0;
    while p < k {
        let mut wv = [[0f32; 4]; C];
        for c in 0..C {
            wv[c].copy_from_slice(&w[(j + c) * k + p..(j + c) * k + p + 4]);
        }
        for r in 0..R {
            let av: &[f32] = &a[(i + r) * k + p..(i + r) * k + p + 4];
            for c in 0..C {
                for l in 0..4 {
                    acc[r][c][l] += av[l] * wv[c][l];
                }
            }
        }
        p += 4;
    }
    for r in 0..R {
        for c in 0..C {
            let s = &acc[r][c];
            out[(i + r) * n + j + c] = (s[0] + s[1]) + (s[2] + s[3]);
        }
    }
}

/// e^x for x <= 0 to about one unit in the last place (Cephes' `expf`),
/// written without branches so that eight lanes are computed at once.
#[inline(always)]
pub fn exp_negative(x: f32) -> f32 {
    const LOG2E: f32 = std::f32::consts::LOG2_E;
    const LN2_HI: f32 = 0.693_359_4;
    const LN2_LO: f32 = -2.121_944_4e-4;
    // Below this e^x is under the smallest normal f32: it adds nothing to a
    // sum that holds a 1.
    let x = x.max(-87.0);
    // Round to nearest by the 1.5·2^23 trick; exact for |n| < 2^22.
    let n = (x * LOG2E + 12_582_912.0) - 12_582_912.0;
    let r = x - n * LN2_HI - n * LN2_LO;
    let p = 1.987_569_1e-4;
    let p = p * r + 1.398_199_9e-3;
    let p = p * r + 8.333_452e-3;
    let p = p * r + 4.166_579_6e-2;
    let p = p * r + 1.666_666_5e-1;
    let p = p * r + 5e-1;
    let y = p * r * r + r + 1.0;
    f32::from_bits(y.to_bits().wrapping_add(((n as i32) << 23) as u32))
}

/// x·σ(x), with e^-|x| so that the exponent never overflows.
#[inline(always)]
pub fn silu(x: f32) -> f32 {
    let t = exp_negative(-x.abs());
    let sigmoid = if x >= 0.0 {
        1.0 / (1.0 + t)
    } else {
        t / (1.0 + t)
    };
    x * sigmoid
}

/// The largest of `values`, eight lanes at a time. Logits are finite.
pub fn largest(values: &[f32]) -> f32 {
    let mut lanes = [f32::NEG_INFINITY; 8];
    let mut chunks = values.chunks_exact(8);
    for chunk in &mut chunks {
        for l in 0..8 {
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
pub fn exp_sum(values: &[f32], largest: f32) -> f32 {
    let mut lanes = [0f32; 8];
    let mut chunks = values.chunks_exact(8);
    for chunk in &mut chunks {
        for l in 0..8 {
            lanes[l] += exp_negative(chunk[l] - largest);
        }
    }
    for (l, v) in chunks.remainder().iter().enumerate() {
        lanes[l] += exp_negative(v - largest);
    }
    ((lanes[0] + lanes[1]) + (lanes[2] + lanes[3]))
        + ((lanes[4] + lanes[5]) + (lanes[6] + lanes[7]))
}

/// For a `k` that is not a multiple of four: one lane, plain order. Only
/// made-up test models have such widths.
fn narrow(a: &[f32], m: usize, k: usize, w: &[f32], n: usize, out: &mut [f32]) {
    for i in 0..m {
        for j in 0..n {
            out[i * n + j] = a[i * k..(i + 1) * k]
                .iter()
                .zip(&w[j * k..(j + 1) * k])
                .map(|(x, y)| x * y)
                .sum();
        }
    }
}

fn portable(a: &[f32], m: usize, k: usize, w: &[f32], n: usize, out: &mut [f32]) {
    if !k.is_multiple_of(4) {
        return narrow(a, m, k, w, n, out);
    }
    let mut i = 0;
    while i + 4 <= m {
        let mut j = 0;
        while j + 4 <= n {
            tile::<4, 4>(a, w, out, i, j, k, n);
            j += 4;
        }
        while j < n {
            tile::<4, 1>(a, w, out, i, j, k, n);
            j += 1;
        }
        i += 4;
    }
    while i < m {
        let mut j = 0;
        while j + 4 <= n {
            tile::<1, 4>(a, w, out, i, j, k, n);
            j += 4;
        }
        while j < n {
            tile::<1, 1>(a, w, out, i, j, k, n);
            j += 1;
        }
        i += 1;
    }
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

    #[test]
    fn matches_a_plain_product_for_awkward_shapes() {
        for (m, k, n) in [(1, 1, 1), (3, 5, 7), (4, 8, 4), (9, 13, 6), (17, 24, 33)] {
            let a: Vec<f32> = (0..m * k)
                .map(|i| ((i * 37 % 19) as f32 - 9.0) / 7.0)
                .collect();
            let w: Vec<f32> = (0..n * k)
                .map(|i| ((i * 53 % 23) as f32 - 11.0) / 5.0)
                .collect();
            let mut out = vec![f32::NAN; m * n];
            Kernel::Portable.matmul(&a, m, k, &w, n, &mut out);
            for (x, y) in out.iter().zip(reference(&a, m, k, &w, n)) {
                assert!((*x as f64 - y).abs() <= 1e-4 * y.abs().max(1.0), "{x} {y}");
            }
        }
    }

    #[test]
    fn a_row_does_not_depend_on_its_neighbours() {
        // So splitting rows among threads cannot change a score.
        let (k, n) = (21, 11);
        let a: Vec<f32> = (0..9 * k).map(|i| (i as f32 * 0.37).sin()).collect();
        let w: Vec<f32> = (0..n * k).map(|i| (i as f32 * 0.11).cos()).collect();
        let mut all = vec![0.0; 9 * n];
        Kernel::Portable.matmul(&a, 9, k, &w, n, &mut all);
        for row in 0..9 {
            let mut one = vec![0.0; n];
            Kernel::Portable.matmul(&a[row * k..(row + 1) * k], 1, k, &w, n, &mut one);
            assert_eq!(&all[row * n..(row + 1) * n], &one[..]);
        }
    }

    #[test]
    fn exp_is_accurate_where_logits_fall() {
        let mut x = 0f32;
        while x > -100.0 {
            let (got, want) = (exp_negative(x) as f64, (x as f64).exp());
            let floor = if x < -87.0 { (-87f64).exp() } else { 0.0 };
            assert!(
                (got - want.max(floor)).abs() <= 4e-7 * want.max(floor),
                "{x}"
            );
            x -= 0.013;
        }
        let values: Vec<f32> = (0..1001).map(|i| -(i as f32) * 0.05).collect();
        let want: f64 = values.iter().map(|v| (*v as f64).exp()).sum();
        assert!((exp_sum(&values, 0.0) as f64 - want).abs() < 1e-6 * want);
        assert_eq!(largest(&values), 0.0);
        assert_eq!(largest(&[-3.0, 7.5, 2.0]), 7.5);
    }

    #[test]
    fn silu_is_accurate() {
        for i in -2000..2000 {
            let x = i as f32 * 0.05;
            let want = x as f64 / (1.0 + (-(x as f64)).exp());
            assert!(
                (silu(x) as f64 - want).abs() <= 1e-6 * want.abs().max(1e-3),
                "{x}"
            );
        }
    }

    #[test]
    fn names() {
        assert_eq!(Kernel::parse("portable"), Ok(Kernel::Portable));
        assert!(Kernel::parse("gpu").is_err());
        assert_eq!(Kernel::Portable.name(), "portable");
    }
}
