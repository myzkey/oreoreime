//! The inner loop of a matrix product, with the CPU's vector instructions.
//!
//! Compilers do not find this shape on their own: six rows of sums that never
//! leave the registers. It computes what `kernel::Plain` does with fused
//! products, to the last bit, and the tests hold it to that.
//!
//! The `unsafe` here is loading and storing through pointers made from arrays
//! of exactly the size read or written. Whether the CPU has the instructions is
//! the business of whoever calls `tile`: it cannot be called without `unsafe`
//! from code built for fewer.
use super::kernel::LANES;
#[cfg(target_arch = "aarch64")]
use std::arch::aarch64::*;
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

#[cfg(target_arch = "aarch64")]
type Lanes = float32x4_t;
#[cfg(target_arch = "x86_64")]
type Lanes = __m256;
/// Floats in one register, and registers in one line of a panel.
const WIDTH: usize = std::mem::size_of::<Lanes>() / 4;
const PARTS: usize = LANES / WIDTH;

#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma"))]
fn load(from: &[f32; WIDTH]) -> Lanes {
    // SAFETY: `from` is WIDTH floats, all that is read; neither needs alignment.
    unsafe {
        #[cfg(target_arch = "aarch64")]
        return vld1q_f32(from.as_ptr());
        #[cfg(target_arch = "x86_64")]
        return _mm256_loadu_ps(from.as_ptr());
    }
}

#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma"))]
fn store(to: &mut [f32; WIDTH], value: Lanes) {
    // SAFETY: `to` is WIDTH floats, all that is written; neither needs alignment.
    unsafe {
        #[cfg(target_arch = "aarch64")]
        vst1q_f32(to.as_mut_ptr(), value);
        #[cfg(target_arch = "x86_64")]
        _mm256_storeu_ps(to.as_mut_ptr(), value);
    }
}

#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma"))]
fn splat(value: f32) -> Lanes {
    #[cfg(target_arch = "aarch64")]
    return vdupq_n_f32(value);
    #[cfg(target_arch = "x86_64")]
    return _mm256_set1_ps(value);
}

/// `sum + x · y`, rounded once.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma"))]
fn add_product(sum: Lanes, x: Lanes, y: Lanes) -> Lanes {
    #[cfg(target_arch = "aarch64")]
    return vfmaq_f32(sum, x, y);
    #[cfg(target_arch = "x86_64")]
    return _mm256_fmadd_ps(x, y, sum);
}

/// `R` rows, each as long as the panel, against the panel. For six of them the
/// sums, the line and one value of a row just fit in the 32 registers of NEON
/// or the 16 of AVX2.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma"))]
pub fn tile<const R: usize>(rows: [&[f32]; R], panel: &[[f32; LANES]]) -> [[f32; LANES]; R] {
    // Rows the compiler cannot see to be evenly spaced: otherwise it loads
    // each value into all lanes with one instruction (LD1R), which on Apple
    // cores takes a slot of the vector units as a product does, about a fifth
    // of them here. A plain load and a product by lane 0 leave them free.
    let rows = std::hint::black_box(rows.map(|row| &row[..panel.len()]));
    let mut sums = [[splat(0.0); PARTS]; R];
    for (p, line) in panel.iter().enumerate() {
        let (parts, _) = line.as_chunks::<WIDTH>();
        let mut held = [splat(0.0); PARTS];
        for (held, part) in held.iter_mut().zip(parts) {
            *held = load(part);
        }
        for (sum, row) in sums.iter_mut().zip(&rows) {
            let value = splat(row[p]);
            for (sum, held) in sum.iter_mut().zip(&held) {
                *sum = add_product(*sum, *held, value);
            }
        }
    }
    let mut out = [[0f32; LANES]; R];
    for (out, sum) in out.iter_mut().zip(&sums) {
        let (parts, _) = out.as_chunks_mut::<WIDTH>();
        for (part, sum) in parts.iter_mut().zip(sum) {
            store(part, *sum);
        }
    }
    out
}
