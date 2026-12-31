//! How good a judge is, and how sure that is.
use crate::chance::Chance;
use std::collections::BTreeMap;

const Z: f64 = 1.959_963_984_540_054;

/// Kana of a reading. Long readings have to be measured apart: v1 doubted right
/// spellings eight times as often in them (docs/v2-validity-analysis.md).
pub const LENGTHS: [(&str, usize, usize); 3] =
    [("1-16", 0, 16), ("17-24", 17, 24), ("25+", 25, usize::MAX)];

pub fn length_group(reading: &str) -> usize {
    let length = reading.chars().count();
    let within = |(_, from, to): &(&str, usize, usize)| (*from..=*to).contains(&length);
    LENGTHS.iter().position(within).unwrap_or(0)
}

/// How often one of the wrong scores higher than one of the right.
pub fn auc(scores: &[f64], labels: &[f64]) -> f64 {
    let mut order: Vec<usize> = (0..scores.len()).collect();
    order.sort_by(|a, b| scores[*a].total_cmp(&scores[*b]));
    let (mut ones, mut ranks, mut start) = (0.0, 0.0, 0);
    while start < order.len() {
        let tied = order[start..]
            .iter()
            .take_while(|at| scores[**at] == scores[order[start]])
            .count();
        // Those that tie share the middle place.
        let middle = start as f64 + (tied as f64 + 1.0) / 2.0;
        for at in &order[start..start + tied] {
            ones += labels[*at];
            ranks += labels[*at] * middle;
        }
        start += tied;
    }
    let zeros = scores.len() as f64 - ones;
    if ones == 0.0 || zeros == 0.0 {
        return f64::NAN;
    }
    (ranks - ones * (ones + 1.0) / 2.0) / (ones * zeros)
}

/// A share, with the 95% interval of Wilson.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Share {
    pub found: usize,
    pub of: usize,
}
impl Share {
    pub fn count(all: impl IntoIterator<Item = bool>) -> Self {
        let mut share = Self::default();
        for found in all {
            share.of += 1;
            share.found += usize::from(found);
        }
        share
    }
    pub fn value(self) -> f64 {
        self.found as f64 / self.of as f64
    }
    pub fn interval(self) -> (f64, f64) {
        if self.of == 0 {
            return (0.0, 1.0);
        }
        let (n, p) = (self.of as f64, self.value());
        let middle = p + Z * Z / (2.0 * n);
        let half = Z * (p * (1.0 - p) / n + Z * Z / (4.0 * n * n)).sqrt();
        let whole = 1.0 + Z * Z / n;
        ((middle - half) / whole, (middle + half) / whole)
    }
}
impl std::fmt::Display for Share {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (low, high) = self.interval();
        let [value, low, high] = [self.value(), low, high].map(|x| 100.0 * x);
        write!(
            f,
            "{}/{} ({value:.1}%, {low:.1}-{high:.1})",
            self.found, self.of
        )
    }
}

/// The 95% interval of what STATISTIC says of the rows, when whole families are
/// drawn again. Rows of one family are not as many proofs as rows.
pub fn by_family(
    families: &[String],
    seed: u64,
    resamples: usize,
    mut statistic: impl FnMut(&[usize]) -> f64,
) -> (f64, f64) {
    let mut rows: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (at, family) in families.iter().enumerate() {
        rows.entry(family).or_default().push(at);
    }
    let rows: Vec<Vec<usize>> = rows.into_values().collect();
    let mut chance = Chance::new(seed);
    let mut drawn = Vec::with_capacity(families.len());
    let mut found: Vec<f64> = (0..resamples)
        .map(|_| {
            drawn.clear();
            for _ in 0..rows.len() {
                drawn.extend_from_slice(&rows[chance.below(rows.len())]);
            }
            statistic(&drawn)
        })
        .filter(|value| value.is_finite())
        .collect();
    if found.is_empty() {
        return (f64::NAN, f64::NAN);
    }
    found.sort_by(f64::total_cmp);
    let at = |share: f64| found[((found.len() - 1) as f64 * share).round() as usize];
    (at(0.025), at(0.975))
}

/// The lowest threshold at which no more than SHARE of these scores are reached.
pub fn threshold_for(scores: &[f64], share: f64) -> f64 {
    let mut sorted = scores.to_vec();
    sorted.sort_by(|a, b| b.total_cmp(a));
    let allowed = (share * sorted.len() as f64 + 1e-9).floor() as usize;
    // Just above the first that must not be reached, so that ties are not either.
    sorted
        .get(allowed)
        .map_or(f64::NEG_INFINITY, |score| score.next_up())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_area_counts_ties_as_half() {
        assert_eq!(auc(&[1.0, 2.0, 3.0], &[0.0, 0.0, 1.0]), 1.0);
        assert_eq!(auc(&[1.0, 1.0], &[0.0, 1.0]), 0.5);
        assert_eq!(auc(&[3.0, 1.0, 2.0, 2.0], &[0.0, 1.0, 1.0, 0.0]), 0.125);
        assert!(auc(&[1.0], &[1.0]).is_nan());
    }
    #[test]
    fn shares_have_the_interval_of_the_analysis() {
        // 122/302 was 35.0 to 46.0 in docs/v2-validity-analysis.md.
        let share = Share {
            found: 122,
            of: 302,
        };
        assert_eq!(share.to_string(), "122/302 (40.4%, 35.0-46.0)");
        assert_eq!(Share::default().interval(), (0.0, 1.0));
        assert_eq!(Share::count([true, false]), Share { found: 1, of: 2 });
    }
    #[test]
    fn lengths_are_counted_in_kana() {
        for (length, group) in [(1, 0), (16, 0), (17, 1), (24, 1), (25, 2), (200, 2)] {
            assert_eq!(length_group(&"か".repeat(length)), group, "{length}");
        }
    }
    #[test]
    fn rows_of_one_family_make_the_interval_wider() {
        let mut chance = Chance::new(9);
        let values: Vec<f64> = (0..50)
            .flat_map(|_| [f64::from(chance.unit() < 0.5); 8])
            .collect();
        let apart: Vec<String> = (0..400).map(|at| at.to_string()).collect();
        let joined: Vec<String> = (0..400).map(|at| (at / 8).to_string()).collect();
        let mean =
            |rows: &[usize]| rows.iter().map(|at| values[*at]).sum::<f64>() / rows.len() as f64;
        let width = |families: &[String]| {
            let (low, high) = by_family(families, 1, 999, mean);
            high - low
        };
        let (apart, joined) = (width(&apart), width(&joined));
        assert!(joined > 2.0 * apart, "{joined} {apart}");
        assert!((apart - 0.098).abs() < 0.02);
    }
    #[test]
    fn a_threshold_lets_no_more_through_than_allowed() {
        let scores = [0.9, 0.8, 0.8, 0.8, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6];
        let over = |share: f64| {
            let threshold = threshold_for(&scores, share);
            scores.iter().filter(|s| **s >= threshold).count()
        };
        assert_eq!(over(0.0), 0);
        assert_eq!(over(0.1), 1);
        // Three tie: all of them, or none.
        assert_eq!(over(0.3), 1);
        assert_eq!(over(0.4), 4);
        assert_eq!(over(1.0), 10);
    }
}
