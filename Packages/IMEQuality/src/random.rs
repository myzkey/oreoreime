//! The generator of Python's `random`, draw by draw: the samples, audits and
//! resamples that a seed gave before stay the ones it gives. MT19937 of M. Matsumoto
//! and T. Nishimura (1998); seeding, choosing and the binomial draws are those of
//! CPython 3.14.
const SIZE: usize = 624;
const MIDDLE: usize = 397;

pub struct Random {
    state: [u32; SIZE],
    at: usize,
}

/// The state that one number gives.
fn started(seed: u32) -> [u32; SIZE] {
    let mut state = [seed; SIZE];
    for at in 1..SIZE {
        let before = state[at - 1];
        state[at] = (before ^ (before >> 30))
            .wrapping_mul(1_812_433_253)
            .wrapping_add(at as u32);
    }
    state
}

impl Random {
    pub fn of_number(seed: u64) -> Self {
        let mut key = vec![seed as u32];
        if seed >> 32 != 0 {
            key.push((seed >> 32) as u32);
        }
        Self::of_key(&key)
    }

    /// As `random.Random(text)` is seeded.
    pub fn of_text(text: &str) -> Self {
        let mut bytes = text.as_bytes().to_vec();
        bytes.extend(sha512(text.as_bytes()));
        // One large number, its lowest part first.
        let mut key: Vec<u32> = bytes
            .rchunks(4)
            .map(|part| part.iter().fold(0, |all, byte| all << 8 | u32::from(*byte)))
            .collect();
        while key.len() > 1 && key.last() == Some(&0) {
            key.pop();
        }
        Self::of_key(&key)
    }

    /// As `numpy.random.RandomState(seed)` is seeded.
    pub fn of_numpy(seed: u32) -> Self {
        let state = started(seed);
        Self { state, at: SIZE }
    }

    /// `RandomState.shuffle`, which draws otherwise than Python's.
    pub fn mix<T>(&mut self, items: &mut [T]) {
        for at in (1..items.len()).rev() {
            let mask = u32::MAX >> (at as u32).leading_zeros();
            let other = loop {
                let found = (self.next() & mask) as usize;
                if found <= at {
                    break found;
                }
            };
            items.swap(at, other);
        }
    }

    fn of_key(key: &[u32]) -> Self {
        let mut state = started(19_650_218);
        let mixed = |state: &[u32; SIZE], at: usize| {
            let before = state[at - 1];
            before ^ (before >> 30)
        };
        let (mut at, mut from) = (1, 0);
        let next = |state: &mut [u32; SIZE], at: &mut usize| {
            *at += 1;
            if *at >= SIZE {
                state[0] = state[SIZE - 1];
                *at = 1;
            }
        };
        for _ in 0..SIZE.max(key.len()) {
            state[at] = (state[at] ^ mixed(&state, at).wrapping_mul(1_664_525))
                .wrapping_add(key[from])
                .wrapping_add(from as u32);
            next(&mut state, &mut at);
            from = (from + 1) % key.len();
        }
        for _ in 1..SIZE {
            state[at] =
                (state[at] ^ mixed(&state, at).wrapping_mul(1_566_083_941)).wrapping_sub(at as u32);
            next(&mut state, &mut at);
        }
        state[0] = 0x8000_0000;
        Self { state, at: SIZE }
    }

    fn next(&mut self) -> u32 {
        if self.at >= SIZE {
            for at in 0..SIZE {
                let joined =
                    (self.state[at] & 0x8000_0000) | (self.state[(at + 1) % SIZE] & 0x7fff_ffff);
                let odd = if joined & 1 == 1 { 0x9908_b0df } else { 0 };
                self.state[at] = self.state[(at + MIDDLE) % SIZE] ^ (joined >> 1) ^ odd;
            }
            self.at = 0;
        }
        let mut found = self.state[self.at];
        self.at += 1;
        found ^= found >> 11;
        found ^= (found << 7) & 0x9d2c_5680;
        found ^= (found << 15) & 0xefc6_0000;
        found ^ (found >> 18)
    }

    /// From 0 to 1, without 1.
    pub fn share(&mut self) -> f64 {
        let (high, low) = (self.next() >> 5, self.next() >> 6);
        (f64::from(high) * 67_108_864.0 + f64::from(low)) / 9_007_199_254_740_992.0
    }

    /// From 0 to `count`, without `count`.
    fn below(&mut self, count: usize) -> usize {
        assert!(0 < count && count <= u32::MAX as usize);
        let bits = usize::BITS - count.leading_zeros();
        loop {
            let found = (self.next() >> (32 - bits)) as usize;
            if found < count {
                return found;
            }
        }
    }

    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for at in (1..items.len()).rev() {
            let other = self.below(at + 1);
            items.swap(at, other);
        }
    }

    /// So many different ones, or all when there are not as many.
    pub fn sample<T: Clone>(&mut self, items: &[T], count: usize) -> Vec<T> {
        let count = count.min(items.len());
        // Which way is taken decides what is drawn, so it is Python's choice.
        let mut small = 21;
        if count > 5 {
            small += 4usize.pow(((count * 3) as f64).log(4.0).ceil() as u32);
        }
        if items.len() <= small {
            let mut pool = items.to_vec();
            return (0..count)
                .map(|at| {
                    let place = self.below(items.len() - at);
                    pool.swap_remove(place)
                })
                .collect();
        }
        let mut seen = std::collections::HashSet::new();
        (0..count)
            .map(|_| loop {
                let place = self.below(items.len());
                if seen.insert(place) {
                    break items[place].clone();
                }
            })
            .collect()
    }

    /// How many of `count` happen that each have this chance.
    pub fn binomial(&mut self, count: i64, chance: f64) -> i64 {
        let whole = count as f64;
        if chance <= 0.0 {
            return 0;
        }
        if chance >= 1.0 {
            return count;
        }
        if count == 1 {
            return i64::from(self.share() < chance);
        }
        if chance > 0.5 {
            return count - self.binomial(count, 1.0 - chance);
        }
        if whole * chance < 10.0 {
            // L. Devroye's geometric method.
            let step = (1.0 - chance).log2();
            let (mut found, mut passed) = (0, 0.0);
            if step == 0.0 {
                return 0;
            }
            loop {
                let share = self.share();
                if share == 0.0 {
                    continue;
                }
                passed += (share.log2() / step).floor() + 1.0;
                if passed > whole {
                    return found;
                }
                found += 1;
            }
        }
        // BTRS of W. Hörmann.
        let spread = (whole * chance * (1.0 - chance)).sqrt();
        let b = 1.15 + 2.53 * spread;
        let a = -0.0873 + 0.0248 * b + 0.01 * chance;
        let c = whole * chance + 0.5;
        let easy = 0.92 - 4.2 / b;
        let alpha = (2.83 + 5.1 / b) * spread;
        let odds = (chance / (1.0 - chance)).ln();
        let mode = ((whole + 1.0) * chance).floor();
        let height = ln_gamma(mode + 1.0) + ln_gamma(whole - mode + 1.0);
        loop {
            let u = self.share() - 0.5;
            let us = 0.5 - u.abs();
            let found = ((2.0 * a / us + b) * u + c).floor();
            if !(0.0..=whole).contains(&found) {
                continue;
            }
            let mut v = self.share();
            if us >= 0.07 && v <= easy {
                return found as i64;
            }
            v *= alpha / (a / (us * us) + b);
            let accepted = height - ln_gamma(found + 1.0) - ln_gamma(whole - found + 1.0)
                + (found - mode) * odds;
            if v.ln() <= accepted {
                return found as i64;
            }
        }
    }
}

/// The logarithm of the gamma function by Lanczos' sum, from 1 up, as `math.lgamma`.
#[allow(clippy::excessive_precision)] // As they are printed in mathmodule.c.
fn ln_gamma(x: f64) -> f64 {
    const G: f64 = 6.024_680_040_776_729_583_740_234_375;
    const ABOVE: [f64; 13] = [
        23531376880.410759688572007674451636754734846804940,
        42919803642.649098768957899047001988850926355848959,
        35711959237.355668049440185451547166705960488635843,
        17921034426.037209699919755754458931112671403265390,
        6039542586.3520280050642916443072979210699388420708,
        1439720407.3117216736632230727949123939715485786372,
        248874557.86205415651146038641322942321632125127801,
        31426415.585400194380614231628318205362874684987640,
        2876370.6289353724412254090516208496135991145378768,
        186056.26539522349504029498971604569928220784236328,
        8071.6720023658162106380029022722506138218516325024,
        210.82427775157934587250973392071336271166969580291,
        2.5066282746310002701649081771338373386264310793408,
    ];
    const UNDER: [f64; 13] = [
        0.0,
        39916800.0,
        120543840.0,
        150917976.0,
        105258076.0,
        45995730.0,
        13339535.0,
        2637558.0,
        357423.0,
        32670.0,
        1925.0,
        66.0,
        1.0,
    ];
    if x <= 2.0 {
        return 0.0; // Only whole numbers are asked for: 1 and 2.
    }
    let (mut above, mut under) = (0.0f64, 0.0f64);
    for at in 0..ABOVE.len() {
        // Joined in one step, as the compiler of macOS does it for CPython.
        if x < 5.0 {
            above = above.mul_add(x, ABOVE[12 - at]);
            under = under.mul_add(x, UNDER[12 - at]);
        } else {
            above = above / x + ABOVE[at];
            under = under / x + UNDER[at];
        }
    }
    let sum = (above / under).ln() - G;
    (x - 0.5).mul_add((x + G - 0.5).ln() - 1.0, sum)
}

fn sha512(bytes: &[u8]) -> [u8; 64] {
    // The first 64 bits of the fractional parts of the roots of the first primes.
    let primes: Vec<u64> = (2u64..)
        .filter(|n| (2..*n).take_while(|d| d * d <= *n).all(|d| n % d != 0))
        .take(80)
        .collect();
    let constants: Vec<u64> = primes.iter().map(|prime| root(*prime, 3)).collect();
    let mut hash: Vec<u64> = primes[..8].iter().map(|prime| root(*prime, 2)).collect();
    let mut all = bytes.to_vec();
    all.push(0x80);
    while all.len() % 128 != 112 {
        all.push(0);
    }
    all.extend((bytes.len() as u128 * 8).to_be_bytes());
    for block in all.chunks(128) {
        let mut words: Vec<u64> = block
            .chunks(8)
            .map(|part| part.iter().fold(0, |all, byte| all << 8 | u64::from(*byte)))
            .collect();
        for at in 16..80 {
            let (one, other) = (words[at - 15], words[at - 2]);
            let one = one.rotate_right(1) ^ one.rotate_right(8) ^ (one >> 7);
            let other = other.rotate_right(19) ^ other.rotate_right(61) ^ (other >> 6);
            words.push(
                words[at - 16]
                    .wrapping_add(one)
                    .wrapping_add(words[at - 7])
                    .wrapping_add(other),
            );
        }
        let mut s = hash.clone();
        for at in 0..80 {
            let e = s[4].rotate_right(14) ^ s[4].rotate_right(18) ^ s[4].rotate_right(41);
            let first = s[7]
                .wrapping_add(e)
                .wrapping_add((s[4] & s[5]) ^ (!s[4] & s[6]))
                .wrapping_add(constants[at])
                .wrapping_add(words[at]);
            let a = s[0].rotate_right(28) ^ s[0].rotate_right(34) ^ s[0].rotate_right(39);
            let second = a.wrapping_add((s[0] & s[1]) ^ (s[0] & s[2]) ^ (s[1] & s[2]));
            s.rotate_right(1);
            s[4] = s[4].wrapping_add(first);
            s[0] = first.wrapping_add(second);
        }
        for (all, own) in hash.iter_mut().zip(s) {
            *all = all.wrapping_add(own);
        }
    }
    let mut digest = [0; 64];
    for (part, word) in digest.chunks_mut(8).zip(hash) {
        part.copy_from_slice(&word.to_be_bytes());
    }
    digest
}

/// The first 64 bits after the point of a square or cube root, found bit by bit.
fn root(number: u64, degree: u32) -> u64 {
    // Numbers of 256 bits, the lowest part first, are enough for the cube.
    let times = |one: [u64; 4], by: u128| {
        let mut found = [0u64; 4];
        let parts = [by as u64, (by >> 64) as u64];
        for (at, part) in parts.iter().enumerate() {
            let mut carry = 0u128;
            for place in at..4 {
                let sum = u128::from(one[place - at]) * u128::from(*part)
                    + u128::from(found[place])
                    + carry;
                found[place] = sum as u64;
                carry = sum >> 64;
            }
        }
        found
    };
    let mut wanted = [0u64; 4];
    wanted[degree as usize] = number;
    let fits = |guess: u128| {
        let power = (1..degree).fold([guess as u64, (guess >> 64) as u64, 0, 0], |all, _| {
            times(all, guess)
        });
        power.iter().rev().le(wanted.iter().rev())
    };
    let mut found = 0u128;
    for bit in (0..69).rev() {
        if fits(found | 1 << bit) {
            found |= 1 << bit;
        }
    }
    found as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_order_by_chance_is_that_of_numpy() {
        // np.random.RandomState(0).permutation(1368)
        let mut order: Vec<usize> = (0..1368).collect();
        Random::of_numpy(0).mix(&mut order);
        assert_eq!(order[..8], [1039, 1084, 597, 31, 142, 270, 317, 1341]);
    }

    // What CPython 3.14 answers for each.

    #[test]
    fn the_numbers_are_those_of_python() {
        let mut one = Random::of_number(1);
        assert_eq!(one.share(), 0.134_364_244_112_401_22);
        assert_eq!(one.share(), 0.847_433_736_937_232_7);
        assert_eq!(Random::of_number(1 << 40).share(), 0.103_639_456_281_237_5);
        assert_eq!(Random::of_text("136|語").share(), 0.315_574_250_326_482_45);
    }

    #[test]
    fn what_is_drawn_is_what_python_draws() {
        let mut items: Vec<usize> = (0..10).collect();
        Random::of_number(1).shuffle(&mut items);
        assert_eq!(items, [6, 8, 9, 7, 5, 3, 0, 4, 1, 2]);
        let all: Vec<usize> = (0..1000).collect();
        assert_eq!(
            Random::of_number(7).sample(&all[..30], 6),
            [10, 4, 12, 20, 1, 2]
        );
        assert_eq!(
            Random::of_number(7).sample(&all, 6),
            [331, 970, 154, 404, 666, 49]
        );
        assert_eq!(Random::of_number(7).sample(&all[..2], 6).len(), 2);
    }

    #[test]
    fn binomial_draws_are_those_of_python() {
        let mut one = Random::of_number(3);
        let found: Vec<i64> = [
            (1, 0.5),
            (50, 0.1),
            (5000, 0.4),
            (5000, 0.9),
            (100_000, 0.001),
            (9, 0.0),
            (9, 1.0),
        ]
        .into_iter()
        .flat_map(|(count, chance)| {
            (0..4)
                .map(|_| one.binomial(count, chance))
                .collect::<Vec<_>>()
        })
        .collect();
        assert_eq!(
            found,
            [
                1, 0, 1, 0, 2, 7, 6, 3, 2044, 2023, 2022, 1990, 4503, 4471, 4527, 4492, 100, 96,
                102, 105, 0, 0, 0, 0, 9, 9, 9, 9
            ]
        );
    }

    #[test]
    fn the_hash_is_sha_512() {
        let hex: String = sha512(b"abc")[..8]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(hex, "ddaf35a193617aba");
        assert_eq!(sha512(&[b'a'; 200])[..2], [75, 17]);
    }
}
