//! numpy's `default_rng(seed)` and its `integers(0, end, count)`, number for number,
//! so that the character model is trained on the very rows that `train.py` drew.
//!
//! `SeedSequence` makes the state of PCG64 (XSL-RR 128/64, advanced before each
//! output). Ranges below 2³² take 32 bits at a time, the low half of a draw first,
//! and are bounded as Lemire does it, as numpy's `random_bounded_uint64_fill`.

const MULTIPLIER: u128 = (2_549_297_995_355_413_924 << 64) + 4_865_540_595_714_422_341;

/// The words that `SeedSequence(seed).generate_state(4, uint64)` gives.
fn seed_words(seed: u64) -> [u64; 4] {
    const INIT_A: u32 = 0x43b0_d7e5;
    const MULT_A: u32 = 0x931e_8875;
    const INIT_B: u32 = 0x8b51_f9dd;
    const MULT_B: u32 = 0x58f3_8ded;
    const MIX_L: u32 = 0xca01_f9dd;
    const MIX_R: u32 = 0x4973_f715;
    let mut entropy = vec![seed as u32];
    if seed >> 32 != 0 {
        entropy.push((seed >> 32) as u32);
    }
    let mut hash = INIT_A;
    let mut hashmix = |value: u32| {
        let mut value = value ^ hash;
        hash = hash.wrapping_mul(MULT_A);
        value = value.wrapping_mul(hash);
        value ^ (value >> 16)
    };
    let mix = |x: u32, y: u32| {
        let result = MIX_L.wrapping_mul(x).wrapping_sub(MIX_R.wrapping_mul(y));
        result ^ (result >> 16)
    };
    let mut pool = [0u32; 4];
    for (i, slot) in pool.iter_mut().enumerate() {
        *slot = hashmix(entropy.get(i).copied().unwrap_or(0));
    }
    for source in 0..4 {
        for target in 0..4 {
            if source != target {
                let mixed = hashmix(pool[source]);
                pool[target] = mix(pool[target], mixed);
            }
        }
    }
    let mut hash = INIT_B;
    let mut words = [0u32; 8];
    for (i, word) in words.iter_mut().enumerate() {
        let mut value = pool[i % 4] ^ hash;
        hash = hash.wrapping_mul(MULT_B);
        value = value.wrapping_mul(hash);
        *word = value ^ (value >> 16);
    }
    std::array::from_fn(|i| u64::from(words[2 * i]) | u64::from(words[2 * i + 1]) << 32)
}

pub struct Pcg64 {
    state: u128,
    increment: u128,
    /// The high half of the last draw, when only its low half was used.
    kept: Option<u32>,
}

impl Pcg64 {
    /// As `np.random.default_rng(seed)`.
    pub fn new(seed: u64) -> Self {
        let [s0, s1, i0, i1] = seed_words(seed);
        let mut found = Self {
            state: 0,
            increment: ((u128::from(i0) << 64 | u128::from(i1)) << 1) | 1,
            kept: None,
        };
        found.step();
        found.state = found
            .state
            .wrapping_add(u128::from(s0) << 64 | u128::from(s1));
        found.step();
        found
    }

    fn step(&mut self) {
        self.state = self
            .state
            .wrapping_mul(MULTIPLIER)
            .wrapping_add(self.increment);
    }

    pub fn next_u64(&mut self) -> u64 {
        self.step();
        let folded = ((self.state >> 64) as u64) ^ (self.state as u64);
        folded.rotate_right((self.state >> 122) as u32)
    }

    fn next_u32(&mut self) -> u32 {
        if let Some(kept) = self.kept.take() {
            return kept;
        }
        let drawn = self.next_u64();
        self.kept = Some((drawn >> 32) as u32);
        drawn as u32
    }

    /// As `integers(0, end, count)` for an `end` from 1 to 2³².
    pub fn integers(&mut self, end: u64, count: usize) -> Vec<usize> {
        assert!(
            (1..=1 << 32).contains(&end),
            "ranges this large are not needed"
        );
        if end == 1 {
            return vec![0; count];
        }
        let excluded = end as u32 as u64;
        (0..count)
            .map(|_| {
                if end == 1 << 32 {
                    return self.next_u32() as usize;
                }
                let mut product = u64::from(self.next_u32()) * excluded;
                let mut leftover = product as u32;
                if u64::from(leftover) < excluded {
                    let threshold = ((u32::MAX - (end - 1) as u32) as u64 % excluded) as u32;
                    while leftover < threshold {
                        product = u64::from(self.next_u32()) * excluded;
                        leftover = product as u32;
                    }
                }
                (product >> 32) as usize
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // What numpy 2.5.5 gives.
    #[test]
    fn the_seed_makes_the_state_of_numpy() {
        let words = seed_words(20_261_228);
        assert_eq!(
            words,
            [
                0x0b2a_3fd9_c879_bb3d,
                0x75c4_2a4c_813a_3048,
                0x12e2_1151_462d_b399,
                0x8bf4_512c_dce8_7eaa
            ]
        );
        let found = Pcg64::new(20_261_228);
        assert_eq!(
            found.state,
            94_796_854_673_912_957_491_007_808_856_081_639_078
        );
        assert_eq!(
            found.increment,
            50_199_828_508_641_965_951_077_672_444_297_805_141
        );
        let mut raw = Pcg64::new(7);
        let drawn: Vec<u64> = (0..3).map(|_| raw.next_u64()).collect();
        assert_eq!(
            drawn,
            [
                11_530_976_094_092_348_043,
                16_550_673_365_885_938_325,
                14_308_875_409_591_826_786
            ]
        );
    }

    #[test]
    fn rows_are_drawn_as_train_py_draws_them() {
        let mut rows = Pcg64::new(20_261_228);
        let first = rows.integers(1_227_971, 64);
        assert_eq!(
            first[..6],
            [1_215_147, 1_054_973, 751_704, 921_976, 483_386, 1_104_970]
        );
        assert_eq!(first[62..], [251_738, 904_125]);
        assert_eq!(
            rows.integers(1_227_971, 64)[..3],
            [142_364, 145_317, 146_596]
        );
        let mut small = Pcg64::new(7);
        assert_eq!(small.integers(10, 5), [9, 6, 6, 8, 5]);
        assert_eq!(small.integers(5, 3), [3, 4, 1]);
        assert_eq!(small.integers(1, 2), [0, 0]);
    }
}
