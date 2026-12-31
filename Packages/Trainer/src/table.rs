//! Rows of numbers with what is known of each: the input of every model here.
use crate::Result;

#[derive(Clone, Debug, Default)]
pub struct Table {
    columns: usize,
    values: Vec<f64>,
    /// 1 for what the model is to find, 0 for the rest.
    pub labels: Vec<f64>,
    /// How much a row counts.
    pub weights: Vec<f64>,
    /// Rows of one family are never on both sides of a division.
    pub families: Vec<String>,
}

impl Table {
    pub fn new(columns: usize) -> Self {
        Self {
            columns,
            ..Self::default()
        }
    }
    pub fn push(&mut self, row: &[f64], label: bool, weight: f64, family: &str) -> Result<()> {
        if row.len() != self.columns {
            return Err(format!("{} numbers, not {}", row.len(), self.columns));
        }
        if row.iter().any(|x| !x.is_finite()) || !(weight.is_finite() && weight > 0.0) {
            return Err("A number is not finite, or a weight not positive".into());
        }
        self.values.extend_from_slice(row);
        self.labels.push(f64::from(label));
        self.weights.push(weight);
        self.families.push(family.to_owned());
        Ok(())
    }
    pub fn columns(&self) -> usize {
        self.columns
    }
    pub fn len(&self) -> usize {
        self.labels.len()
    }
    pub fn is_empty(&self) -> bool {
        self.labels.is_empty()
    }
    pub fn row(&self, at: usize) -> &[f64] {
        &self.values[at * self.columns..][..self.columns]
    }
    pub fn rows(&self) -> impl Iterator<Item = &[f64]> {
        (0..self.len()).map(|at| self.row(at))
    }
    /// The rows at these places, in this order.
    pub fn chosen(&self, places: &[usize]) -> Self {
        let mut chosen = Self::new(self.columns);
        for at in places {
            chosen.values.extend_from_slice(self.row(*at));
            chosen.labels.push(self.labels[*at]);
            chosen.weights.push(self.weights[*at]);
            chosen.families.push(self.families[*at].clone());
        }
        chosen
    }
    /// The same rows with other numbers.
    pub fn mapped(&self, columns: usize, mut row: impl FnMut(&[f64], &mut Vec<f64>)) -> Self {
        let mut mapped = Self {
            columns,
            values: Vec::with_capacity(columns * self.len()),
            ..self.clone()
        };
        self.rows().for_each(|r| row(r, &mut mapped.values));
        assert_eq!(mapped.values.len(), columns * self.len());
        mapped
    }
}
