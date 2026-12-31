//! Scores as probabilities (Platt): a line over the score, fitted on rows that the
//! model was not trained with.
use crate::logistic::sigmoid;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Calibration {
    pub slope: f64,
    pub shift: f64,
}

impl Calibration {
    pub const NONE: Self = Self {
        slope: 1.0,
        shift: 0.0,
    };

    /// By Newton's method, on labels moved a little from 0 and 1 as Platt did, so
    /// that rows which are divided cleanly do not ask for an endless slope.
    pub fn fit(scores: &[f64], labels: &[f64], weights: &[f64]) -> Self {
        let rows = || scores.iter().zip(labels).zip(weights);
        let ones: f64 = rows().map(|((_, label), weight)| label * weight).sum();
        let zeros: f64 = weights.iter().sum::<f64>() - ones;
        if ones <= 0.0 || zeros <= 0.0 {
            return Self::NONE;
        }
        let high = (ones + 1.0) / (ones + 2.0);
        let low = 1.0 / (zeros + 2.0);
        let mut found = Self {
            slope: 0.0,
            shift: (ones / zeros).ln(),
        };
        for _ in 0..100 {
            let (mut a, mut b) = (0.0, 0.0);
            let (mut aa, mut ab, mut bb) = (1e-9, 0.0, 1e-9);
            for ((score, label), weight) in rows() {
                let p = found.apply(*score);
                let wanted = if *label > 0.5 { high } else { low };
                let (off, curve) = (weight * (p - wanted), weight * p * (1.0 - p));
                a += off * score;
                b += off;
                aa += curve * score * score;
                ab += curve * score;
                bb += curve;
            }
            let whole = aa * bb - ab * ab;
            if whole <= 0.0 {
                break;
            }
            // No farther than 5 at once: far off, the curve says little.
            let by = |step: f64| (step / whole).clamp(-5.0, 5.0);
            let (slope, shift) = (by(bb * a - ab * b), by(aa * b - ab * a));
            found.slope -= slope;
            found.shift -= shift;
            if slope.abs().max(shift.abs()) < 1e-10 {
                break;
            }
        }
        found
    }

    pub fn apply(&self, score: f64) -> f64 {
        sigmoid(self.slope * score + self.shift)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chance::Chance;
    #[test]
    fn probabilities_say_how_often() {
        let mut chance = Chance::new(11);
        let scores: Vec<f64> = (0..20_000).map(|_| 3.0 * chance.normal()).collect();
        let labels: Vec<f64> = scores
            .iter()
            .map(|s| f64::from(chance.unit() < sigmoid(0.5 * s - 1.0)))
            .collect();
        let found = Calibration::fit(&scores, &labels, &vec![1.0; scores.len()]);
        assert!((found.slope - 0.5).abs() < 0.03, "{found:?}");
        assert!((found.shift + 1.0).abs() < 0.05, "{found:?}");
    }
    #[test]
    fn a_clean_division_and_a_single_label_stay_finite() {
        let found = Calibration::fit(&[-2.0, -1.0, 1.0, 2.0], &[0.0, 0.0, 1.0, 1.0], &[1.0; 4]);
        assert!(found.slope.is_finite() && found.slope > 0.0 && found.slope < 20.0);
        let one = Calibration::fit(&[1.0, 2.0], &[1.0, 1.0], &[1.0; 2]);
        assert_eq!(one, Calibration::NONE);
    }
}
