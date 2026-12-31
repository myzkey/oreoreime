//! Numbers on one scale: from their mean, in standard deviations.
use crate::table::Table;

/// Below this a feature says nothing; it must not divide by nothing.
const LEAST: f64 = 1e-6;

#[derive(Clone, Debug, PartialEq)]
pub struct Standard {
    pub mean: Vec<f64>,
    pub scale: Vec<f64>,
}

impl Standard {
    /// Every row counts the same. As `numpy`'s `mean` and `std` along rows.
    pub fn of(table: &Table) -> Self {
        let count = table.len().max(1) as f64;
        let total = |of: &dyn Fn(usize, f64) -> f64| {
            let mut sums = vec![0.0; table.columns()];
            for row in table.rows() {
                for (at, value) in row.iter().enumerate() {
                    sums[at] += of(at, *value);
                }
            }
            sums.iter().map(|sum| sum / count).collect::<Vec<f64>>()
        };
        let mean = total(&|_, value| value);
        let spread = total(&|at, value| (value - mean[at]).powi(2));
        let scale = spread.iter().map(|v| v.sqrt());
        let scale = scale.map(|s| if s > LEAST { s } else { 1.0 }).collect();
        Self { mean, scale }
    }
    pub fn row<'a>(&'a self, row: &'a [f64]) -> impl Iterator<Item = f64> + 'a {
        row.iter()
            .zip(&self.mean)
            .zip(&self.scale)
            .map(|((value, mean), scale)| (value - mean) / scale)
    }
    pub fn apply(&self, table: &Table) -> Table {
        table.mapped(table.columns(), |row, out| out.extend(self.row(row)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_feature_that_never_changes_is_left_alone() {
        let mut table = Table::new(2);
        for value in [1.0, 2.0, 3.0] {
            table.push(&[value, 7.0], false, 1.0, "").unwrap();
        }
        let standard = Standard::of(&table);
        assert_eq!(standard.mean, [2.0, 7.0]);
        assert_eq!(standard.scale, [(2.0f64 / 3.0).sqrt(), 1.0]);
        let applied = standard.apply(&table);
        assert_eq!(applied.row(1), [0.0, 0.0]);
        assert!((applied.row(2)[0] - 1.5f64.sqrt()).abs() < 1e-12);
    }
}
