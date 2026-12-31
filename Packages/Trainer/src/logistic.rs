//! Logistic regression with a little weight decay, by plain gradient descent on
//! all rows from zero, as `train_validity.py` does it.
use crate::table::Table;

pub fn sigmoid(score: f64) -> f64 {
    1.0 / (1.0 + (-score).exp())
}

/// `-ln p` of the label, without overflow.
pub fn loss(score: f64, label: f64) -> f64 {
    score.max(0.0) - score * label + (-score.abs()).exp().ln_1p()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub strength: f64,
    pub steps: usize,
    pub rate: f64,
}
/// Those of `train_validity.py`.
impl Default for Settings {
    fn default() -> Self {
        Self {
            strength: 0.01,
            steps: 4000,
            rate: 0.5,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Linear {
    pub weights: Vec<f64>,
    pub bias: f64,
}

impl Linear {
    pub fn score(&self, row: &[f64]) -> f64 {
        row.iter()
            .zip(&self.weights)
            .map(|(x, w)| x * w)
            .sum::<f64>()
            + self.bias
    }

    /// The gradient of the mean loss and of half of STRENGTH times the squares.
    pub fn gradient(&self, table: &Table, strength: f64) -> Self {
        let mut sums = vec![0.0; self.weights.len()];
        let (mut bias, mut total) = (0.0, 0.0);
        for (at, row) in table.rows().enumerate() {
            let weight = table.weights[at];
            let off = weight * (sigmoid(self.score(row)) - table.labels[at]);
            for (sum, value) in sums.iter_mut().zip(row) {
                *sum += value * off;
            }
            bias += off;
            total += weight;
        }
        let weights = sums.iter().zip(&self.weights);
        Self {
            weights: weights.map(|(sum, w)| sum / total + strength * w).collect(),
            bias: bias / total,
        }
    }

    pub fn loss(&self, table: &Table, strength: f64) -> f64 {
        let (mut sum, mut total) = (0.0, 0.0);
        for (at, row) in table.rows().enumerate() {
            sum += table.weights[at] * loss(self.score(row), table.labels[at]);
            total += table.weights[at];
        }
        sum / total + strength / 2.0 * self.weights.iter().map(|w| w * w).sum::<f64>()
    }
}

/// TABLE is on one scale already.
pub fn fit(table: &Table, settings: Settings) -> Linear {
    let mut model = Linear {
        weights: vec![0.0; table.columns()],
        bias: 0.0,
    };
    if table.is_empty() {
        return model;
    }
    for _ in 0..settings.steps {
        let step = model.gradient(table, settings.strength);
        for (weight, by) in model.weights.iter_mut().zip(&step.weights) {
            *weight -= settings.rate * by;
        }
        model.bias -= settings.rate * step.bias;
    }
    model
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::chance::Chance;

    /// What a line, or a circle, divides.
    pub fn made(rows: usize, line: bool) -> Table {
        let mut chance = Chance::new(3);
        let mut table = Table::new(3);
        for at in 0..rows {
            let row = [chance.normal(), chance.normal(), chance.normal()];
            let inside = if line {
                row[0] - 2.0 * row[1] + 0.3 * chance.normal() > 0.5
            } else {
                row[0].hypot(row[1]) < 1.0
            };
            let weight = 0.5 + chance.unit();
            table.push(&row, inside, weight, &at.to_string()).unwrap();
        }
        table
    }

    #[test]
    fn the_gradient_is_that_of_the_loss() {
        let table = made(40, true);
        let model = Linear {
            weights: vec![0.4, -1.1, 0.2],
            bias: 0.3,
        };
        let found = model.gradient(&table, 0.05);
        let by = 1e-5;
        for at in 0..4 {
            let moved = |by: f64| {
                let mut model = model.clone();
                match model.weights.get_mut(at) {
                    Some(weight) => *weight += by,
                    None => model.bias += by,
                }
                model.loss(&table, 0.05)
            };
            let slope = (moved(by) - moved(-by)) / (2.0 * by);
            let given = found.weights.get(at).unwrap_or(&found.bias);
            assert!((slope - given).abs() < 1e-8, "{at}: {slope} {given}");
        }
    }

    #[test]
    fn a_line_is_found() {
        let table = made(400, true);
        let model = fit(&table, Settings::default());
        assert!(model.weights[0] > 0.5 && model.weights[1] < -1.0);
        assert!(model.weights[2].abs() < 0.2);
        let right = (0..table.len())
            .filter(|at| (model.score(table.row(*at)) > 0.0) == (table.labels[*at] > 0.0));
        assert!(right.count() > 370);
        // At the bottom nothing pulls any more.
        let left = model.gradient(&table, 0.01);
        assert!(left.weights.iter().all(|g| g.abs() < 1e-6));
    }

    #[test]
    fn far_scores_do_not_overflow() {
        assert_eq!(loss(1e4, 1.0), 0.0);
        assert_eq!(loss(1e4, 0.0), 1e4);
        assert_eq!(loss(-1e4, 1.0), 1e4);
        assert!((loss(0.0, 1.0) - 2f64.ln()).abs() < 1e-15);
        assert_eq!((sigmoid(1e4), sigmoid(-1e4)), (1.0, 0.0));
    }
}
