//! Products of matrices and the exponential of many numbers, by Accelerate on macOS
//! and by plain loops elsewhere. `f32` trains; `f64` checks gradients in the tests.
//!
//! All matrices are row-major. Accelerate is told how many threads to use through
//! `VECLIB_MAXIMUM_THREADS`, which it reads once, before its first product.
use std::ops::{Add, AddAssign, Div, Mul, MulAssign, Neg, Sub, SubAssign};

/// Whether a matrix is used as it is or transposed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Plain,
    Turned,
}

/// A number that the model can be computed in.
pub trait Real:
    Copy
    + Default
    + PartialOrd
    + Send
    + Sync
    + std::fmt::Debug
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
    + AddAssign
    + SubAssign
    + MulAssign
    + 'static
{
    const ZERO: Self;
    const ONE: Self;
    fn of(value: f64) -> Self;
    fn wide(self) -> f64;
    fn sqrt(self) -> Self;
    /// Each value replaced by its exponential.
    fn exp_all(values: &mut [Self]);
    /// C = alpha·op(A)·op(B) + beta·C, with op(A) m×k and op(B) k×n.
    #[allow(clippy::too_many_arguments)]
    fn gemm(
        a_side: Side,
        b_side: Side,
        m: usize,
        n: usize,
        k: usize,
        alpha: Self,
        a: &[Self],
        lda: usize,
        b: &[Self],
        ldb: usize,
        beta: Self,
        c: &mut [Self],
        ldc: usize,
    );
}

/// Asks Accelerate for this many threads. Has an effect only before its first
/// product, so the command calls it first of all.
pub fn use_threads(threads: usize) {
    std::env::set_var("VECLIB_MAXIMUM_THREADS", threads.to_string());
}

#[cfg(target_os = "macos")]
mod accelerate {
    use std::ffi::c_int;
    pub const ROW_MAJOR: c_int = 101;
    pub const PLAIN: c_int = 111;
    pub const TURNED: c_int = 112;

    #[link(name = "Accelerate", kind = "framework")]
    extern "C" {
        pub fn cblas_sgemm(
            order: c_int,
            a_side: c_int,
            b_side: c_int,
            m: c_int,
            n: c_int,
            k: c_int,
            alpha: f32,
            a: *const f32,
            lda: c_int,
            b: *const f32,
            ldb: c_int,
            beta: f32,
            c: *mut f32,
            ldc: c_int,
        );
        pub fn cblas_dgemm(
            order: c_int,
            a_side: c_int,
            b_side: c_int,
            m: c_int,
            n: c_int,
            k: c_int,
            alpha: f64,
            a: *const f64,
            lda: c_int,
            b: *const f64,
            ldb: c_int,
            beta: f64,
            c: *mut f64,
            ldc: c_int,
        );
        pub fn vvexpf(y: *mut f32, x: *const f32, n: *const c_int);
    }
}

/// The elements that op(M) (rows×cols) reaches in a row-major M with leading
/// dimension `ld`, as one length: what the slice must at least hold.
fn reach(side: Side, rows: usize, cols: usize, ld: usize) -> usize {
    let (stored_rows, stored_cols) = match side {
        Side::Plain => (rows, cols),
        Side::Turned => (cols, rows),
    };
    if stored_rows == 0 || stored_cols == 0 {
        0
    } else {
        (stored_rows - 1) * ld + stored_cols
    }
}

#[allow(clippy::too_many_arguments)]
fn checked<T>(
    a_side: Side,
    b_side: Side,
    m: usize,
    n: usize,
    k: usize,
    a: &[T],
    lda: usize,
    b: &[T],
    ldb: usize,
    c: &[T],
    ldc: usize,
) {
    let a_cols = if a_side == Side::Plain { k } else { m };
    let b_cols = if b_side == Side::Plain { n } else { k };
    assert!(lda >= a_cols.max(1) && ldb >= b_cols.max(1) && ldc >= n.max(1));
    assert!(a.len() >= reach(a_side, m, k, lda), "A is too short");
    assert!(b.len() >= reach(b_side, k, n, ldb), "B is too short");
    assert!(c.len() >= reach(Side::Plain, m, n, ldc), "C is too short");
    assert!(m.max(n).max(k).max(lda).max(ldb).max(ldc) <= i32::MAX as usize);
}

/// The same product with loops, where there is no Accelerate.
#[allow(clippy::too_many_arguments, dead_code)]
fn plain<T: Real>(
    a_side: Side,
    b_side: Side,
    m: usize,
    n: usize,
    k: usize,
    alpha: T,
    a: &[T],
    lda: usize,
    b: &[T],
    ldb: usize,
    beta: T,
    c: &mut [T],
    ldc: usize,
) {
    for i in 0..m {
        for j in 0..n {
            let mut sum = T::ZERO;
            for p in 0..k {
                let x = match a_side {
                    Side::Plain => a[i * lda + p],
                    Side::Turned => a[p * lda + i],
                };
                let y = match b_side {
                    Side::Plain => b[p * ldb + j],
                    Side::Turned => b[j * ldb + p],
                };
                sum += x * y;
            }
            let old = if beta == T::ZERO {
                T::ZERO
            } else {
                beta * c[i * ldc + j]
            };
            c[i * ldc + j] = alpha * sum + old;
        }
    }
}

#[cfg(target_os = "macos")]
fn side(side: Side) -> std::ffi::c_int {
    match side {
        Side::Plain => accelerate::PLAIN,
        Side::Turned => accelerate::TURNED,
    }
}

macro_rules! real {
    ($t:ty, $gemm:ident) => {
        impl Real for $t {
            const ZERO: Self = 0.0;
            const ONE: Self = 1.0;
            fn of(value: f64) -> Self {
                value as $t
            }
            fn wide(self) -> f64 {
                self as f64
            }
            fn sqrt(self) -> Self {
                <$t>::sqrt(self)
            }
            fn exp_all(values: &mut [Self]) {
                exp(values)
            }
            fn gemm(
                a_side: Side,
                b_side: Side,
                m: usize,
                n: usize,
                k: usize,
                alpha: Self,
                a: &[Self],
                lda: usize,
                b: &[Self],
                ldb: usize,
                beta: Self,
                c: &mut [Self],
                ldc: usize,
            ) {
                checked(a_side, b_side, m, n, k, a, lda, b, ldb, c, ldc);
                if m == 0 || n == 0 {
                    return;
                }
                #[cfg(target_os = "macos")]
                // SAFETY: `checked` made sure that every element the product reads
                // or writes lies inside the slices, and that the sizes fit an int.
                unsafe {
                    accelerate::$gemm(
                        accelerate::ROW_MAJOR,
                        side(a_side),
                        side(b_side),
                        m as i32,
                        n as i32,
                        k as i32,
                        alpha,
                        a.as_ptr(),
                        lda as i32,
                        b.as_ptr(),
                        ldb as i32,
                        beta,
                        c.as_mut_ptr(),
                        ldc as i32,
                    )
                }
                #[cfg(not(target_os = "macos"))]
                plain(a_side, b_side, m, n, k, alpha, a, lda, b, ldb, beta, c, ldc)
            }
        }
    };
}

real!(f32, cblas_sgemm);
real!(f64, cblas_dgemm);

trait Exp: Sized {
    fn exp_slice(values: &mut [Self]);
}

fn exp<T: Exp>(values: &mut [T]) {
    T::exp_slice(values)
}

impl Exp for f32 {
    fn exp_slice(values: &mut [f32]) {
        #[cfg(target_os = "macos")]
        for part in values.chunks_mut(1 << 30) {
            let count = part.len() as std::ffi::c_int;
            // SAFETY: vvexpf reads and writes `count` floats; in place is allowed.
            unsafe { accelerate::vvexpf(part.as_mut_ptr(), part.as_ptr(), &count) }
        }
        #[cfg(not(target_os = "macos"))]
        for value in values {
            *value = value.exp();
        }
    }
}

impl Exp for f64 {
    fn exp_slice(values: &mut [f64]) {
        for value in values {
            *value = value.exp();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn products_agree_with_loops_on_every_side() {
        let a: Vec<f64> = (0..20).map(|i| (i as f64 * 0.37).sin()).collect();
        let b: Vec<f64> = (0..20).map(|i| (i as f64 * 0.91).cos()).collect();
        for a_side in [Side::Plain, Side::Turned] {
            for b_side in [Side::Plain, Side::Turned] {
                let (m, n, k) = (3, 4, 2);
                let lda = if a_side == Side::Plain { k + 1 } else { m + 2 };
                let ldb = if b_side == Side::Plain { n } else { k + 3 };
                let mut got = vec![0.5; m * 5];
                let mut wanted = got.clone();
                f64::gemm(
                    a_side, b_side, m, n, k, 2.0, &a, lda, &b, ldb, 0.5, &mut got, 5,
                );
                plain(
                    a_side,
                    b_side,
                    m,
                    n,
                    k,
                    2.0,
                    &a,
                    lda,
                    &b,
                    ldb,
                    0.5,
                    &mut wanted,
                    5,
                );
                for (x, y) in got.iter().zip(&wanted) {
                    assert!((x - y).abs() < 1e-12, "{a_side:?} {b_side:?}");
                }
            }
        }
        let mut small = vec![0.0f32; 4];
        f32::gemm(
            Side::Plain,
            Side::Plain,
            2,
            2,
            1,
            1.0,
            &[1.0, 2.0],
            1,
            &[3.0, 4.0],
            2,
            0.0,
            &mut small,
            2,
        );
        assert_eq!(small, [3.0, 4.0, 6.0, 8.0]);
    }

    #[test]
    #[should_panic(expected = "B is too short")]
    fn what_lies_outside_a_slice_is_refused() {
        let mut c = vec![0.0f64; 4];
        f64::gemm(
            Side::Plain,
            Side::Plain,
            2,
            2,
            2,
            1.0,
            &[0.0; 4],
            2,
            &[0.0; 3],
            2,
            0.0,
            &mut c,
            2,
        );
    }

    #[test]
    fn exponentials_are_those_of_the_library() {
        let mut values: Vec<f32> = (-40..40).map(|i| i as f32 * 0.25).collect();
        let wanted: Vec<f32> = values.iter().map(|v| v.exp()).collect();
        f32::exp_all(&mut values);
        for (got, wanted) in values.iter().zip(&wanted) {
            assert!(((got - wanted) / wanted).abs() < 1e-6);
        }
    }
}
