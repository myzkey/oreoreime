//! Preference (#82): which of the candidates that are Japanese fits best. An
//! opt-in stage that only orders; see `docs/preference.md`.
//!
//! It moves nothing that was called invalid, that the search did not find, or that
//! is offered as typed, and nothing after the first `WINDOW`. What it adds to a cost
//! has a bound, and is nothing for a candidate unlike all that training saw.
use super::order::Permutation;
use crate::{
    morphology::Analyser,
    sha256,
    validity::{
        features::japanese,
        next::{
            features::COUNT,
            model::{corrupt, numbers, one, Seen, Units, LARGEST},
            Describer,
        },
        read, Result,
    },
};
use serde_json::Value;
use std::{path::Path, sync::Arc};

pub use crate::validity::next::WINDOW;
pub const FORMAT: &str = "oreoreime-preference-1";
const LARGEST_MODEL: u64 = 1 << 20;

pub struct Model {
    seen: Seen,
    line: [f64; COUNT],
    units: Units,
    output: Vec<f64>,
    bias: f64,
    /// A cost is never changed by more.
    cap: f64,
    /// Another candidate has to be better than the first by this much to go first.
    pub margin: f64,
}

impl Model {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let found: Value = serde_json::from_slice(bytes).map_err(|_| corrupt("not JSON"))?;
        let units = Units::parse(&found)?;
        Ok(Self {
            seen: Seen::parse(&found, FORMAT)?,
            line: (numbers(&found["line"], "line", COUNT)?.try_into())
                .map_err(|_| corrupt("line"))?,
            output: numbers(&found["output"], "output", units.len())?,
            units,
            bias: one(&found, "bias", -LARGEST, LARGEST)?,
            cap: one(&found, "cap", 0.1, 100.0)?,
            margin: one(&found, "margin", 0.0, 100.0)?,
        })
    }

    /// What is added to the cost of a candidate that is not the first.
    pub fn change(&self, row: &[f64; COUNT]) -> f64 {
        if self.seen.is_far(row) {
            return 0.0;
        }
        let row = self.seen.standard(row);
        let line: f64 = row.iter().zip(&self.line).map(|(x, w)| x * w).sum();
        let score = line + self.units.sum(&row, &self.output) + self.bias;
        self.cap * (score / self.cap).tanh()
    }
}

/// One candidate of a list, best first.
#[derive(Clone, Copy, Debug)]
pub struct Listed<'a> {
    pub surface: &'a str,
    /// None for what the search did not find.
    pub cost: Option<f64>,
    pub invalid: bool,
    /// None for what is offered as typed, and for the first.
    pub row: Option<&'a [f64; COUNT]>,
}

/// The places that take part, and how much each costs more than the first: the
/// most that it or one before it does, so that without any change nothing moves.
/// Nothing at all when the first is letters, figures or symbols, which rules decide.
pub fn costs(list: &[Listed]) -> Vec<(usize, f64)> {
    let Some((first, start)) = list.first().and_then(|first| Some((first, first.cost?))) else {
        return Vec::new();
    };
    if !japanese(first.surface) {
        return Vec::new();
    }
    let mut most = 0.0f64;
    let mut found = vec![(0, 0.0)];
    for (at, one) in list.iter().enumerate().take(WINDOW).skip(1) {
        if let (Some(cost), Some(_), false) = (one.cost, one.row, one.invalid) {
            most = most.max(cost - start);
            found.push((at, most));
        }
    }
    found
}

/// The order of COSTS, the first of which only goes when another is better by
/// MARGIN; all others keep their places.
pub fn order(length: usize, costs: &[(usize, f64)], margin: f64) -> Permutation {
    let mut places: Vec<usize> = (0..length).collect();
    if costs.len() < 2 || costs.iter().any(|(_, cost)| !cost.is_finite()) {
        return Permutation::first(length, 0);
    }
    let mut sorted = costs.to_vec();
    let best = sorted[1..]
        .iter()
        .fold(f64::INFINITY, |m, (_, c)| m.min(*c));
    let from = usize::from(best >= sorted[0].1 - margin);
    sorted[from..].sort_by(|a, b| a.1.total_cmp(&b.1));
    for ((to, _), (at, _)) in costs.iter().zip(&sorted) {
        places[*to] = *at;
    }
    Permutation::checked(places).unwrap_or_else(|| Permutation::first(length, 0))
}

#[cfg(test)]
#[path = "preference_tests.rs"]
pub(crate) mod tests;

pub struct Preference {
    model: Model,
    /// None when the next judge describes the candidates anyway.
    describer: Option<Describer>,
}

impl Preference {
    /// SHA256 is what the model must have; it is not looked at without one.
    pub fn open(model: &Path, sha256: Option<&str>) -> Result<Self> {
        let bytes = read(model, "preference", LARGEST_MODEL)?;
        if sha256.is_some_and(|wanted| sha256::hex(&bytes) != wanted) {
            return Err(corrupt("preference: not as recorded"));
        }
        Ok(Self {
            model: Model::parse(&bytes)?,
            describer: None,
        })
    }
    /// For use without the next judge.
    pub fn describing(mut self, lexicon: &Path, analyser: Arc<Analyser>) -> Result<Self> {
        self.describer = Some(Describer::open(lexicon, analyser)?);
        Ok(self)
    }
    pub(super) fn describer(&mut self) -> Option<&mut Describer> {
        self.describer.as_mut()
    }

    pub fn order(&self, list: &[Listed]) -> Permutation {
        let mut costs = costs(list);
        for (at, cost) in costs.iter_mut().skip(1) {
            *cost += list[*at].row.map_or(0.0, |row| self.model.change(row));
        }
        order(list.len(), &costs, self.model.margin)
    }
}
