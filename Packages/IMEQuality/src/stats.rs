//! How sure one can be of what was measured. The same data gives the same numbers
//! each time.
//!
//! - `bootstrap`: sentences of one family, template or conversation go right or wrong
//!   together, so whole groups are drawn, not sentences. The percentile interval;
//!   A. C. Davison, D. V. Hinkley, Bootstrap Methods and their Application (1997),
//!   sections 2.4 and 5.3.
//! - `wilson`: the score interval of one share.
use crate::random::Random;
use std::collections::BTreeMap;

pub type Ends = (f64, f64);

/// Percentile interval of sum(part) / sum(whole) of (group, part, whole), drawing whole
/// groups with replacement. `part` may be a paired difference, so the two stay paired. None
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

#[cfg(test)]
mod tests {
    use super::*;

    const Z: f64 = 1.959_963_984_540_054;

    fn near(one: f64, other: f64, within: f64) {
        assert!((one - other).abs() <= within, "{one} is not near {other}");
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
}
