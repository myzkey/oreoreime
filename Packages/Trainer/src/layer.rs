//! One hidden layer of tanh over a line of its own, trained with Adam on all rows
//! at once. The gradients are written out by hand; a test holds them against the
//! slope of the loss.
use crate::{chance::Chance, logistic::loss, logistic::sigmoid, table::Table};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub hidden: usize,
    pub strength: f64,
    pub steps: usize,
    pub rate: f64,
    pub seed: u64,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            hidden: 16,
            strength: 0.003,
            steps: 600,
            rate: 0.01,
            seed: 137,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub inputs: usize,
    pub hidden: usize,
    /// HIDDEN rows of INPUTS weights, their HIDDEN biases, the HIDDEN weights of
    /// the output, and its bias.
    pub numbers: Vec<f64>,
}

impl Layer {
    pub fn new(inputs: usize, hidden: usize, chance: &mut Chance) -> Self {
        let mut numbers = vec![0.0; hidden * inputs + 2 * hidden + 1];
        let first = 1.0 / (inputs.max(1) as f64).sqrt();
        let second = 1.0 / (hidden.max(1) as f64).sqrt();
        let (weights, rest) = numbers.split_at_mut(hidden * inputs);
        weights
            .iter_mut()
            .for_each(|w| *w = first * chance.normal());
        rest[hidden..2 * hidden]
            .iter_mut()
            .for_each(|w| *w = second * chance.normal());
        Self {
            inputs,
            hidden,
            numbers,
        }
    }
    fn unit(&self, unit: usize) -> &[f64] {
        &self.numbers[unit * self.inputs..][..self.inputs]
    }
    pub fn biases(&self) -> &[f64] {
        &self.numbers[self.hidden * self.inputs..][..self.hidden]
    }
    pub fn output(&self) -> &[f64] {
        &self.numbers[self.hidden * (self.inputs + 1)..][..self.hidden]
    }
    pub fn bias(&self) -> f64 {
        self.numbers[self.numbers.len() - 1]
    }
    /// Biases are not held back.
    fn is_weight(&self, at: usize) -> bool {
        let biases = self.hidden * self.inputs;
        at < biases || (biases + self.hidden..self.numbers.len() - 1).contains(&at)
    }

    fn units(&self, row: &[f64], out: &mut Vec<f64>) {
        out.clear();
        out.extend((0..self.hidden).map(|unit| {
            let sum: f64 = row.iter().zip(self.unit(unit)).map(|(x, w)| x * w).sum();
            (sum + self.biases()[unit]).tanh()
        }));
    }
    fn end(&self, units: &[f64]) -> f64 {
        units
            .iter()
            .zip(self.output())
            .map(|(u, w)| u * w)
            .sum::<f64>()
            + self.bias()
    }
    pub fn score(&self, row: &[f64]) -> f64 {
        let mut units = Vec::with_capacity(self.hidden);
        self.units(row, &mut units);
        self.end(&units)
    }

    pub fn loss(&self, table: &Table, strength: f64) -> f64 {
        let (mut sum, mut total) = (0.0, 0.0);
        for (at, row) in table.rows().enumerate() {
            sum += table.weights[at] * loss(self.score(row), table.labels[at]);
            total += table.weights[at];
        }
        let held = (0..self.numbers.len()).filter(|at| self.is_weight(*at));
        sum / total + strength / 2.0 * held.map(|at| self.numbers[at].powi(2)).sum::<f64>()
    }

    /// The slope of `loss` for each of `numbers`.
    pub fn gradient(&self, table: &Table, strength: f64) -> Vec<f64> {
        let mut slope = vec![0.0; self.numbers.len()];
        let mut units = Vec::with_capacity(self.hidden);
        let end = self.numbers.len() - 1;
        let mut total = 0.0;
        for (at, row) in table.rows().enumerate() {
            self.units(row, &mut units);
            // Of the loss by the score: how far the probability is off.
            let off = table.weights[at] * (sigmoid(self.end(&units)) - table.labels[at]);
            for (unit, value) in units.iter().enumerate() {
                slope[self.hidden * (self.inputs + 1) + unit] += off * value;
                // tanh' = 1 - tanh².
                let through = off * self.output()[unit] * (1.0 - value * value);
                slope[self.hidden * self.inputs + unit] += through;
                let weights = &mut slope[unit * self.inputs..][..self.inputs];
                for (sum, x) in weights.iter_mut().zip(row) {
                    *sum += through * x;
                }
            }
            slope[end] += off;
            total += table.weights[at];
        }
        for (at, value) in slope.iter_mut().enumerate() {
            *value /= total;
            if self.is_weight(at) {
                *value += strength * self.numbers[at];
            }
        }
        slope
    }
}

/// TABLE is on one scale already.
pub fn fit(table: &Table, settings: Settings) -> Layer {
    let mut chance = Chance::new(settings.seed);
    let mut model = Layer::new(table.columns(), settings.hidden, &mut chance);
    if table.is_empty() {
        return model;
    }
    let (mut mean, mut square) = (
        vec![0.0; model.numbers.len()],
        vec![0.0; model.numbers.len()],
    );
    let (keep, wide) = (0.9f64, 0.999f64);
    for step in 1..=settings.steps {
        let slope = model.gradient(table, settings.strength);
        // Smaller steps towards the end, so that it settles.
        let along = step as f64 / settings.steps as f64;
        let rate = settings.rate * 0.5 * (1.0 + (std::f64::consts::PI * along).cos());
        for (at, slope) in slope.into_iter().enumerate() {
            mean[at] = keep * mean[at] + (1.0 - keep) * slope;
            square[at] = wide * square[at] + (1.0 - wide) * slope * slope;
            let mean = mean[at] / (1.0 - keep.powi(step as i32));
            let square = square[at] / (1.0 - wide.powi(step as i32));
            model.numbers[at] -= rate * mean / (square.sqrt() + 1e-8);
        }
    }
    model
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logistic::tests::made;

    #[test]
    fn the_gradient_is_that_of_the_loss() {
        let table = made(30, false);
        let model = Layer::new(3, 4, &mut Chance::new(5));
        let slope = model.gradient(&table, 0.05);
        let by = 1e-5;
        for (at, given) in slope.iter().enumerate() {
            let moved = |by: f64| {
                let mut model = model.clone();
                model.numbers[at] += by;
                model.loss(&table, 0.05)
            };
            let measured = (moved(by) - moved(-by)) / (2.0 * by);
            assert!((measured - given).abs() < 1e-8, "{at}");
        }
    }

    #[test]
    fn it_finds_what_no_line_divides_and_the_same_each_time() {
        let table = made(400, false);
        let settings = Settings {
            strength: 1e-4,
            ..Settings::default()
        };
        let model = fit(&table, settings);
        let right = (0..table.len())
            .filter(|at| (model.score(table.row(*at)) > 0.0) == (table.labels[*at] > 0.0));
        assert!(right.count() > 380);
        assert_eq!(model, fit(&table, settings));
        let other = Settings {
            seed: 1,
            ..settings
        };
        assert_ne!(model, fit(&table, other));
    }
}
