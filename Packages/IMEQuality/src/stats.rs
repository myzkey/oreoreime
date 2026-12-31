//! What two engines did with the same inputs, and how sure one can be of it (#135).
//!
//! Everything here is paired: each input was answered by both. The same data gives
//! the same numbers each time.
//!
//! - `interval`: Tango's score interval of the difference of two paired shares.
//!   T. Tango, Statistics in Medicine 17 (1998) 891-908. It keeps its level with few
//!   pairs that differ, and has a width when none does, where the usual (Wald) interval
//!   has none. Compared with others by M. W. Fagerland, S. Lydersen, P. Laake,
//!   Statistics in Medicine 33 (2014) 2850-2875.
//! - `mcnemar`: the exact test of McNemar. It asks whether the two differ. A large p
//!   does not show that they are alike, so nothing is decided by it.
//! - `bootstrap`: sentences of one family, template or conversation go right or wrong
//!   together, so whole groups are drawn, not sentences. The percentile interval;
//!   A. C. Davison, D. V. Hinkley, Bootstrap Methods and their Application (1997),
//!   sections 2.4 and 5.3.
//! - `sample_size`: R. J. Connor, Biometrics 43 (1987) 207-211, and the same with a
//!   margin.
use crate::random::Random;
use std::collections::BTreeMap;

pub type Ends = (f64, f64);

/// How many inputs both got right, only one of them, and neither.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pairs {
    pub both: u64,
    pub only_v1: u64,
    pub only_v2: u64,
    pub neither: u64,
}

impl Pairs {
    /// Of answers in the same order; both lists are as long.
    pub fn of(v1: &[bool], v2: &[bool]) -> Self {
        assert_eq!(v1.len(), v2.len(), "each input is answered by both");
        let count = |one, other| {
            let pairs = v1.iter().zip(v2);
            pairs.filter(|pair| *pair == (&one, &other)).count() as u64
        };
        Self {
            both: count(true, true),
            only_v1: count(true, false),
            only_v2: count(false, true),
            neither: count(false, false),
        }
    }

    pub fn count(&self) -> u64 {
        self.both + self.only_v1 + self.only_v2 + self.neither
    }

    /// v2 less v1: above zero, v2 gets more right.
    pub fn difference(&self) -> Option<f64> {
        let more = self.only_v2 as f64 - self.only_v1 as f64;
        (self.count() > 0).then(|| more / self.count() as f64)
    }
}

/// Tango's statistic: how far what was seen is from that true difference, in standard
/// errors, with the most likely share of `only_v1` under it.
fn score(only_v1: f64, only_v2: f64, count: f64, difference: f64) -> f64 {
    let a = 2.0 * count;
    let b = -only_v2 - only_v1 + (2.0 * count - only_v2 + only_v1) * difference;
    let c = -only_v1 * difference * (1.0 - difference);
    let nuisance = ((b * b - 4.0 * a * c).max(0.0).sqrt() - b) / (2.0 * a);
    let variance = count * (2.0 * nuisance + difference * (1.0 - difference));
    let distance = only_v2 - only_v1 - count * difference;
    if variance <= 1e-12 {
        return if distance.abs() < 1e-9 {
            0.0
        } else {
            f64::INFINITY.copysign(distance)
        };
    }
    distance / variance.sqrt()
}

/// Tango's score interval of v2 less v1; None of nothing.
pub fn interval(found: &Pairs, confidence: f64) -> Option<Ends> {
    let middle = found.difference()?;
    let wanted = quantile((1.0 + confidence) / 2.0);
    let [one, other, count] = [found.only_v1, found.only_v2, found.count()].map(|n| n as f64);
    let edge = |mut outside: f64| {
        let mut inside = middle;
        for _ in 0..100 {
            let half = (inside + outside) / 2.0;
            // The statistic falls as the difference rises.
            if score(one, other, count, half).abs() > wanted {
                outside = half;
            } else {
                inside = half;
            }
        }
        outside
    };
    Some((edge(-1.0), edge(1.0)))
}

/// Two-sided exact p. For information: it never shows that nothing got worse.
pub fn mcnemar(only_v1: u64, only_v2: u64) -> f64 {
    let (count, few) = (only_v1 + only_v2, only_v1.min(only_v2));
    if count == 0 {
        return 1.0;
    }
    let (mut term, mut total) = (Large(vec![1]), Large(vec![1]));
    for number in 1..=few {
        term.times((count - number + 1) as u32);
        term.divide(number as u32);
        total.add(&term);
    }
    // Twice the sum over 2 to the count.
    total.over(count as i32 - 1).min(1.0)
}

/// A whole number of any size, its lowest part first.
struct Large(Vec<u32>);

impl Large {
    fn times(&mut self, by: u32) {
        let mut carry = 0u64;
        for part in &mut self.0 {
            let product = u64::from(*part) * u64::from(by) + carry;
            *part = product as u32;
            carry = product >> 32;
        }
        if carry > 0 {
            self.0.push(carry as u32);
        }
    }

    fn divide(&mut self, by: u32) {
        let mut rest = 0u64;
        for part in self.0.iter_mut().rev() {
            let whole = rest << 32 | u64::from(*part);
            *part = (whole / u64::from(by)) as u32;
            rest = whole % u64::from(by);
        }
        while self.0.len() > 1 && self.0.last() == Some(&0) {
            self.0.pop();
        }
    }

    fn add(&mut self, other: &Large) {
        self.0.resize(self.0.len().max(other.0.len()), 0);
        let mut carry = 0u64;
        for (at, part) in self.0.iter_mut().enumerate() {
            let sum = u64::from(*part) + u64::from(other.0.get(at).copied().unwrap_or(0)) + carry;
            *part = sum as u32;
            carry = sum >> 32;
        }
        if carry > 0 {
            self.0.push(carry as u32);
        }
    }

    /// This over a power of two, to the nearest number there is.
    fn over(&self, power: i32) -> f64 {
        let part = |at: usize| u128::from(self.0.get(at).copied().unwrap_or(0));
        let first = self.0.len().saturating_sub(3);
        let front = part(first) | part(first + 1) << 32 | part(first + 2) << 64;
        // What is left behind only matters where the front is halfway.
        let rest = self.0[..first].iter().any(|part| *part > 0);
        let front = (front << 1 | u128::from(rest)) as f64;
        // In two steps, for the power alone may be too small to be written.
        let all = first as i32 * 32 - 1 - power;
        front * 2f64.powi(all / 2) * 2f64.powi(all - all / 2)
    }
}

/// Percentile interval of sum(part) / sum(whole) of (group, part, whole), drawing whole
/// groups with replacement. `part` is already v2 less v1, so the two stay paired. None
/// with fewer than two groups: nothing is known then of how groups differ.
pub fn bootstrap(
    rows: &[(&str, i64, i64)],
    seed: u64,
    resamples: usize,
    confidence: f64,
) -> Option<Ends> {
    let mut groups: BTreeMap<&str, (i64, i64)> = BTreeMap::new();
    for (name, part, whole) in rows {
        let own = groups.entry(name).or_default();
        *own = (own.0 + part, own.1 + whole);
    }
    let mut kinds: BTreeMap<(i64, i64), i64> = BTreeMap::new();
    for own in groups.values() {
        *kinds.entry(*own).or_default() += 1;
    }
    let rank = ((resamples + 1) as f64 * (1.0 - confidence) / 2.0 + 1e-9).floor() as usize;
    assert!(rank >= 1, "too few resamples for this confidence");
    let count = groups.len() as i64;
    if count < 2 || kinds.keys().all(|(_, whole)| *whole == 0) {
        return None;
    }
    let (mut chance, mut seen) = (Random::of_number(seed), Vec::with_capacity(resamples));
    while seen.len() < resamples {
        // Many groups are alike, so how often each kind is drawn is drawn at once: the
        // same as drawing group by group, and much faster.
        let (mut part, mut whole, mut left, mut others) = (0, 0, count, count);
        for ((its_part, its_whole), number) in &kinds {
            let drawn = if *number < others {
                chance.binomial(left, *number as f64 / others as f64)
            } else {
                left
            };
            part += drawn * its_part;
            whole += drawn * its_whole;
            left -= drawn;
            others -= number;
        }
        if whole != 0 {
            seen.push(part as f64 / whole as f64);
        }
    }
    seen.sort_by(f64::total_cmp);
    Some((seen[rank - 1], seen[resamples - rank]))
}

/// What a plan is made for: how sure one wants to be, and how far inputs go together.
#[derive(Clone, Copy)]
pub struct Plan {
    /// How often a true difference is to be seen.
    pub power: f64,
    pub confidence: f64,
    /// For inputs that come in groups.
    pub design_effect: f64,
}

type Size = std::result::Result<u64, &'static str>;

impl Plan {
    fn check(&self) -> std::result::Result<(f64, f64), &'static str> {
        let inside = |share: f64| 0.0 < share && share < 1.0;
        if !inside(self.power) || !inside(self.confidence) || self.design_effect.is_nan() {
            return Err("no such power or confidence");
        }
        if self.design_effect < 1.0 {
            return Err("a design effect below 1");
        }
        Ok((
            quantile((1.0 + self.confidence) / 2.0),
            quantile(self.power),
        ))
    }

    /// Inputs needed so that the lower end of the interval is above -margin, if the
    /// engines differ on that share of inputs and v2 is truly better by `difference`.
    pub fn sample_size(&self, discordance: f64, difference: f64, margin: f64) -> Size {
        let (sure, able) = self.check()?;
        let distance = difference + margin;
        if distance.is_nan() || distance <= 0.0 {
            return Err("nothing to show");
        }
        let (null, alternative) = spread(discordance, difference)?;
        let each = ((sure * null + able * alternative) / distance).powi(2);
        Ok((each * self.design_effect).ceil() as u64)
    }

    /// Fewest inputs with which the guardrail stops an equal v2 no more often than the
    /// interval alone would, and one that is worse by `drop` with this power.
    pub fn guard_size(&self, discordance: f64, margin: f64, drop: f64) -> Size {
        let (sure, able) = self.check()?;
        if !(0.0 < margin && margin < drop && drop < discordance) {
            return Err("a drop over the margin, and under the share that differs");
        }
        let (null, alternative) = spread(discordance, -drop)?;
        let quiet = (sure * null / margin).powi(2);
        // From there on the interval is what stops first.
        let catches = ((sure * null + able * alternative) / drop).powi(2);
        Ok((quiet.max(catches) * self.design_effect).ceil() as u64)
    }

    /// Pairs needed to see a mean of the paired differences that is not zero.
    pub fn mean_size(&self, deviation: f64, difference: f64) -> Size {
        let (sure, able) = self.check()?;
        if deviation.is_nan() || deviation <= 0.0 || difference == 0.0 || difference.is_nan() {
            return Err("nothing to show");
        }
        let each = ((sure + able) * deviation / difference).powi(2);
        Ok((each * self.design_effect).ceil() as u64)
    }
}

/// Under the null hypothesis the share that differs is taken as it is, which is
/// Connor's formula without a margin and slightly too many inputs with one.
fn spread(discordance: f64, difference: f64) -> std::result::Result<Ends, &'static str> {
    if !(0.0 < discordance && discordance <= 1.0 && difference.abs() <= discordance) {
        return Err("the share that differs must be above 0, and at least the difference");
    }
    let true_share = discordance - difference * difference;
    Ok((discordance.sqrt(), true_share.sqrt()))
}

/// Wilson's 95% interval of a share.
pub fn wilson(part: usize, whole: usize) -> Option<Ends> {
    if whole == 0 {
        return None;
    }
    let (z, count) = (1.96, whole as f64);
    let share = part as f64 / count;
    let middle = share + z * z / (2.0 * count);
    let spread = z * (share * (1.0 - share) / count + z * z / (4.0 * count * count)).sqrt();
    let under = 1.0 + z * z / count;
    Some((
        ((middle - spread) / under).max(0.0),
        ((middle + spread) / under).min(1.0),
    ))
}

/// Where the normal distribution has this share below it. M. J. Wichura, Algorithm
/// AS241, Applied Statistics 37 (1988) 477-484, as Python's `statistics` has it.
#[allow(clippy::excessive_precision)] // As they are printed there.
fn quantile(share: f64) -> f64 {
    // Joined in one step, as the compiler of macOS does it for CPython.
    let sum = |parts: [f64; 8], r: f64| {
        parts[1..]
            .iter()
            .fold(parts[0], |all, part| all.mul_add(r, *part))
    };
    let q = share - 0.5;
    if q.abs() <= 0.425 {
        let r = (-q).mul_add(q, 0.180625);
        let above = [
            2.5090809287301226727e+3,
            3.3430575583588128105e+4,
            6.7265770927008700853e+4,
            4.5921953931549871457e+4,
            1.3731693765509461125e+4,
            1.9715909503065514427e+3,
            1.3314166789178437745e+2,
            3.3871328727963666080e+0,
        ];
        let under = [
            5.2264952788528545610e+3,
            2.8729085735721942674e+4,
            3.9307895800092710610e+4,
            2.1213794301586595867e+4,
            5.3941960214247511077e+3,
            6.8718700749205790830e+2,
            4.2313330701600911252e+1,
            1.0,
        ];
        return sum(above, r) * q / sum(under, r);
    }
    let r = (-(if q <= 0.0 { share } else { 1.0 - share }).ln()).sqrt();
    let found = if r <= 5.0 {
        let above = [
            7.74545014278341407640e-4,
            2.27238449892691845833e-2,
            2.41780725177450611770e-1,
            1.27045825245236838258e+0,
            3.64784832476320460504e+0,
            5.76949722146069140550e+0,
            4.63033784615654529590e+0,
            1.42343711074968357734e+0,
        ];
        let under = [
            1.05075007164441684324e-9,
            5.47593808499534494600e-4,
            1.51986665636164571966e-2,
            1.48103976427480074590e-1,
            6.89767334985100004550e-1,
            1.67638483018380384940e+0,
            2.05319162663775882187e+0,
            1.0,
        ];
        sum(above, r - 1.6) / sum(under, r - 1.6)
    } else {
        let above = [
            2.01033439929228813265e-7,
            2.71155556874348757815e-5,
            1.24266094738807843860e-3,
            2.65321895265761230930e-2,
            2.96560571828504891230e-1,
            1.78482653991729133580e+0,
            5.46378491116411436990e+0,
            6.65790464350110377720e+0,
        ];
        let under = [
            2.04426310338993978564e-15,
            1.42151175831644588870e-7,
            1.84631831751005468180e-5,
            7.86869131145613259100e-4,
            1.48753612908506148525e-2,
            1.36929880922735805310e-1,
            5.99832206555887937690e-1,
            1.0,
        ];
        sum(above, r - 5.0) / sum(under, r - 5.0)
    };
    if q < 0.0 {
        -found
    } else {
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const Z: f64 = 1.959_963_984_540_054;
    const CONNOR: Plan = Plan {
        power: 0.9,
        confidence: 0.95,
        design_effect: 1.0,
    };

    fn pairs(both: u64, only_v1: u64, only_v2: u64, neither: u64) -> Pairs {
        Pairs {
            both,
            only_v1,
            only_v2,
            neither,
        }
    }

    fn near(one: f64, other: f64, within: f64) {
        assert!((one - other).abs() <= within, "{one} is not near {other}");
    }

    /// The share of the normal distribution below this.
    fn below(x: f64) -> f64 {
        extern "C" {
            fn erfc(x: f64) -> f64;
        }
        // SAFETY: a function of numbers of the C library.
        unsafe { erfc(-x / 2f64.sqrt()) / 2.0 }
    }

    /// The statistic again, but with the most likely share looked for step by step in
    /// the likelihood itself, not by the formula.
    fn score_by_search(one: f64, other: f64, count: f64, difference: f64) -> f64 {
        let likelihood = |q: f64| {
            let shares = [
                (one, q),
                (other, q + difference),
                (count - one - other, 1.0 - 2.0 * q - difference),
            ];
            let mut value = 0.0;
            for (seen, share) in shares {
                if seen > 0.0 {
                    if share <= 0.0 {
                        return f64::NEG_INFINITY;
                    }
                    value += seen * share.ln();
                }
            }
            value
        };
        let (mut low, mut high) = ((-difference).max(0.0), (1.0 - difference) / 2.0);
        for _ in 0..200 {
            let third = (high - low) / 3.0;
            if likelihood(low + third) < likelihood(high - third) {
                low += third;
            } else {
                high -= third;
            }
        }
        let q = (low + high) / 2.0;
        (other - one - count * difference)
            / (count * (2.0 * q + difference - difference * difference)).sqrt()
    }

    #[test]
    fn the_four_counts() {
        let found = Pairs::of(
            &[true, true, false, false, false],
            &[true, false, true, true, false],
        );
        assert_eq!(found, pairs(1, 1, 2, 1));
        near(found.difference().unwrap(), 0.2, 1e-12);
    }

    /// Airway reactivity of 21 children (1, 1, 7, 12) of Fagerland, Lydersen and Laake
    /// (2014). Tango's interval as printed in the vignette "Paired contrasts" of the R
    /// package ratesci: -0.5172 to -0.0260.
    #[test]
    fn the_published_example() {
        let (low, high) = interval(&pairs(1, 7, 1, 12), 0.95).unwrap();
        near(low, -0.5172, 5e-5);
        near(high, -0.0260, 5e-5);
    }

    #[test]
    fn the_other_way_round_is_the_mirror() {
        let one = interval(&pairs(1, 7, 1, 12), 0.95).unwrap();
        let other = interval(&pairs(1, 1, 7, 12), 0.95).unwrap();
        near(one.0, -other.1, 1e-9);
        near(one.1, -other.0, 1e-9);
    }

    #[test]
    fn the_ends_are_where_the_likelihood_puts_them() {
        for (b, c, n) in [
            (3, 9, 200),
            (40, 20, 160),
            (1, 0, 50),
            (0, 6, 30),
            (70, 110, 5000),
        ] {
            let (low, high) = interval(&pairs(n - b - c, b, c, 0), 0.95).unwrap();
            let [b, c, n] = [b, c, n].map(|n| n as f64);
            near(score_by_search(b, c, n, low), Z, 5e-4);
            near(score_by_search(b, c, n, high), -Z, 5e-4);
        }
    }

    #[test]
    fn the_interval_at_the_edges() {
        // By hand: with no pair that differs the statistic is n*d / sqrt(n*d*(1-d)), so
        // d = z*z / (n + z*z).
        let (low, high) = interval(&pairs(90, 0, 0, 10), 0.95).unwrap();
        near(high, Z * Z / (100.0 + Z * Z), 1e-6);
        near(low, -high, 1e-9);
        let (low, high) = interval(&pairs(0, 0, 20, 0), 0.95).unwrap();
        near(high, 1.0, 1e-7);
        assert!(0.5 < low && low < 1.0);
        let (low, high) = interval(&pairs(0, 10, 10, 0), 0.95).unwrap();
        near(low, -high, 1e-9);
        assert_eq!(interval(&pairs(0, 0, 0, 0), 0.95), None);
    }

    /// Every outcome of 40 pairs with few that differ, weighed by its chance.
    #[test]
    fn it_holds_the_truth_about_as_often_as_it_says() {
        let (n, p1, p2) = (40u64, 0.03f64, 0.05f64);
        let choose =
            |n: u64, k: u64| (0..k).fold(1.0, |all, i| all * (n - i) as f64 / (i + 1) as f64);
        let mut held = 0.0;
        for b in 0..=n {
            for c in 0..=n - b {
                let chance = choose(n, b)
                    * choose(n - b, c)
                    * p1.powi(b as i32)
                    * p2.powi(c as i32)
                    * (1.0 - p1 - p2).powi((n - b - c) as i32);
                if chance > 1e-9 {
                    let (low, high) = interval(&pairs(n - b - c, b, c, 0), 0.95).unwrap();
                    if low <= p2 - p1 && p2 - p1 <= high {
                        held += chance;
                    }
                }
            }
        }
        assert!(held > 0.94, "{held}");
    }

    #[test]
    fn mcnemar_by_counting_every_outcome() {
        for (b, c) in [(1u64, 7u64), (0, 5), (3, 3), (2, 9)] {
            let n = b + c;
            let as_far = (0u32..1 << n)
                .filter(|flips| {
                    (2 * i64::from(flips.count_ones()) - n as i64).abs() >= b.abs_diff(c) as i64
                })
                .count();
            near(mcnemar(b, c), as_far as f64 / f64::from(1 << n), 1e-12);
        }
        assert_eq!(mcnemar(1, 7), 0.070_312_5);
        assert_eq!(mcnemar(0, 0), 1.0);
        assert_eq!(mcnemar(0, 10), 2.0 / 1024.0);
        // As Python has them, to the last digit.
        assert_eq!(mcnemar(400, 700), 1.1735888055605814e-19);
        assert_eq!(mcnemar(700, 800), 0.010_559_255_466_711_544);
        assert_eq!(mcnemar(0, 3000), 0.0);
    }

    fn rows(change: &[i64], size: usize) -> Vec<(String, i64, i64)> {
        let named = change.iter().enumerate();
        named
            .map(|(at, part)| ((at / size).to_string(), *part, 1))
            .collect()
    }

    fn drawn(rows: &[(String, i64, i64)], seed: u64) -> Option<Ends> {
        let rows: Vec<_> = rows
            .iter()
            .map(|(name, p, w)| (name.as_str(), *p, *w))
            .collect();
        bootstrap(&rows, seed, 1999, 0.95)
    }

    fn change() -> Vec<i64> {
        (0..1000)
            .map(|i| match i {
                0..60 => 1,
                60..90 => -1,
                _ => 0,
            })
            .collect()
    }

    #[test]
    fn the_resamples_are_those_of_python() {
        // The same numbers as before the move from Python, for the seeds that decide.
        assert_eq!(drawn(&rows(&change(), 1), 135), Some((0.012, 0.049)));
        assert_eq!(
            drawn(&rows(&change(), 7), 135),
            Some((-0.017, 0.077_922_077_922_077_92))
        );
        let mut turned = rows(&change(), 7);
        turned.reverse();
        assert_eq!(
            drawn(&turned, 135),
            Some((-0.017, 0.077_922_077_922_077_92))
        );
    }

    #[test]
    fn the_resamples_say_what_they_should() {
        let alone = drawn(&rows(&change(), 1), 3).unwrap();
        // Standard error by hand: sqrt(0.09 - 0.03**2) / sqrt(1000) = 0.00944.
        near(alone.0, 0.03 - Z * 0.00944, 0.002);
        near(alone.1, 0.03 + Z * 0.00944, 0.002);
        // Ten that are all alike count as one: the width grows by the root of ten.
        let tens = drawn(&rows(&change(), 10), 4).unwrap();
        near((tens.1 - tens.0) / (alone.1 - alone.0), 10f64.sqrt(), 0.35);
        assert_eq!(drawn(&rows(&[0; 9], 1), 1), Some((0.0, 0.0)));
        // One group, or nothing, says nothing.
        assert_eq!(drawn(&rows(&[1, 0], 2), 1), None);
        assert_eq!(drawn(&[], 1), None);
        assert_eq!(drawn(&[("a".into(), 0, 0), ("b".into(), 0, 0)], 1), None);
    }

    #[test]
    #[should_panic(expected = "too few resamples")]
    fn too_few_resamples_are_refused() {
        bootstrap(&[("a", 1, 1), ("b", 0, 1)], 1, 20, 0.95);
    }

    #[test]
    fn sizes_by_hand() {
        let of = |power, design_effect| Plan {
            power,
            design_effect,
            ..CONNOR
        };
        // (1.959964 + 1.281552)**2 = 10.50742; times 0.05 / 0.01**2.
        assert_eq!(CONNOR.sample_size(0.05, 0.0, 0.01), Ok(5254));
        // Connor: (1.959964*sqrt(0.2) + 0.841621*sqrt(0.2 - 0.01))**2 / 0.01.
        assert_eq!(of(0.8, 1.0).sample_size(0.2, 0.1, 0.0), Ok(155));
        assert_eq!(of(0.9, 1.2).sample_size(0.05, 0.0, 0.01), Ok(6305));
        // (3.241516 * 0.1 / 0.02)**2.
        assert_eq!(CONNOR.mean_size(0.1, 0.02), Ok(263));
    }

    /// How often a guardrail stops v2 that is truly better by `difference`: the whole
    /// interval is below zero, or the drop seen is over the margin.
    fn flagged(count: u64, difference: f64, margin: f64, effect: f64) -> f64 {
        let (null, alternative) = spread(0.1, difference).unwrap();
        let each = (effect / count as f64).sqrt();
        let stop = -margin.min(quantile(0.975) * null * each);
        below((stop - difference) / (alternative * each))
    }

    #[test]
    fn a_guardrail() {
        // By hand: with 1200 inputs one standard error is sqrt(0.1 * 1.2 / 1200) = 0.01,
        // so the interval stops first, at 1.96 points: 2.5% of equal ones. A true drop of
        // 5 points is (5 - 1.96) / (sqrt(0.0975 / 1000) * 100 = 0.98742) = 3.0787 errors
        // beyond.
        near(flagged(1200, 0.0, 0.03, 1.2), 0.025, 1e-6);
        near(flagged(1200, -0.05, 0.03, 1.2), 0.99896, 1e-4);
        // With few inputs the margin stops first: 3 points are 1.5 errors of 2.
        near(flagged(250, 0.0, 0.03, 1.0), 0.0668, 1e-4);
        let plan = Plan {
            design_effect: 1.2,
            ..CONNOR
        };
        let size = plan.guard_size(0.1, 0.03, 0.05).unwrap();
        assert_eq!(size, 513);
        assert!(flagged(size, 0.0, 0.03, 1.2) <= 0.025 + 1e-9);
        assert!(flagged(size, -0.05, 0.03, 1.2) > 0.9);
        assert!(CONNOR.guard_size(0.1, 0.05, 0.03).is_err());
    }

    /// Made-up engines, asked as often as planned: the interval clears the margin about
    /// nine times in ten, and at the margin itself only one time in forty.
    #[test]
    fn the_size_gives_the_power_it_promises() {
        let count = CONNOR.sample_size(0.08, 0.0, 0.03).unwrap();
        let mut chance = Random::of_number(135);
        let mut clears = |better: f64, worse: f64| {
            let passed = (0..1000).filter(|_| {
                let (mut b, mut c) = (0.0, 0.0);
                for _ in 0..count {
                    let share = chance.share();
                    if share < worse {
                        b += 1.0;
                    } else if share < worse + better {
                        c += 1.0;
                    }
                }
                score(b, c, count as f64, -0.03) > Z
            });
            passed.count() as f64 / 1000.0
        };
        near(clears(0.04, 0.04), 0.9, 0.035);
        assert!(clears(0.025, 0.055) < 0.045);
    }

    #[test]
    fn what_cannot_be_planned() {
        let of = |power, design_effect| Plan {
            power,
            design_effect,
            ..CONNOR
        };
        assert!(CONNOR.sample_size(0.05, 0.0, 0.0).is_err());
        assert!(of(1.0, 1.0).sample_size(0.05, 0.0, 0.01).is_err());
        assert!(of(0.9, 0.5).sample_size(0.05, 0.0, 0.01).is_err());
        assert!(CONNOR.sample_size(0.05, 0.2, 0.01).is_err());
        assert!(CONNOR.mean_size(0.0, 0.1).is_err());
    }

    #[test]
    fn the_normal_distribution_is_that_of_python() {
        near(quantile(0.975), Z, 1e-12);
        for (share, wanted) in [
            (0.9, 1.281_551_565_544_600_6),
            (0.8, 0.841_621_233_572_914_4),
            (0.95, 1.644_853_626_951_471_5),
            (0.02, -2.053_748_910_631_822_5),
            (0.999, 3.090_232_306_167_813),
            (1e-13, -7.348_796_102_800_677),
        ] {
            assert_eq!(quantile(share), wanted);
        }
    }
}
