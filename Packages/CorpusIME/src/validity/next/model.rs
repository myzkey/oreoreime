//! The model of the judge: standard numbers, held to what training saw, through
//! one hidden layer to a probability.
use super::super::{Result, ValidityError};
use super::features::{COUNT, LATER, NAMES};
use serde_json::Value;

pub const FORMAT: &str = "oreoreime-validity-next-1";
const MOST_HIDDEN: usize = 256;
/// The largest number that a weight may be: farther off, a file is damaged.
pub(crate) const LARGEST: f64 = 1e4;

/// How a model takes the features, and what training saw of them.
pub(crate) struct Seen {
    mean: [f64; COUNT],
    scale: [f64; COUNT],
    /// Beyond these a value counts as the last one seen.
    low: [f64; COUNT],
    high: [f64; COUNT],
    /// This many `scale` beyond it, nothing is known of the candidate.
    far: f64,
    /// The features that the model was trained with. One that came `LATER` may be
    /// missing from a model made before it: then it counts for nothing at all.
    pub has: [bool; COUNT],
}

impl Seen {
    /// Of a model in JSON, which must have this FORMAT and be for these features.
    pub fn parse(found: &Value, format: &str) -> Result<Self> {
        if found["format"] != format {
            return Err(ValidityError::Unsupported("model: format".into()));
        }
        let names = found["names"].as_array().ok_or_else(|| corrupt("names"))?;
        let names: Option<Vec<&str>> = names.iter().map(Value::as_str).collect();
        let has = names
            .and_then(|names| had(&names))
            .ok_or_else(|| ValidityError::Unsupported("the model is for other features".into()))?;
        let widen = Widen(has);
        let each = |field: &str| widen.numbers(&found[field], field);
        let mut seen = Self {
            mean: each("mean")?,
            scale: each("scale")?,
            low: each("low")?,
            high: each("high")?,
            far: one(found, "far", 0.0, 100.0)?,
            has,
        };
        // What is missing is always 0, so that it adds nothing.
        for at in (0..COUNT).filter(|at| !has[*at]) {
            seen.scale[at] = 1.0;
        }
        let ranges = seen.low.iter().zip(&seen.high);
        if seen.scale.iter().any(|s| *s <= 0.0) || ranges.into_iter().any(|(l, h)| l > h) {
            return Err(corrupt("scale or range"));
        }
        Ok(seen)
    }

    /// Whether any value is so far from what training saw that the answer would be
    /// a guess. `3.5` was 69 deviations away from all sentences, and a correction
    /// without bounds moved it (#137).
    pub fn is_far(&self, row: &[f64; COUNT]) -> bool {
        (0..COUNT).filter(|at| self.has[*at]).any(|at| {
            let room = self.far * self.scale[at];
            !(self.low[at] - room..=self.high[at] + room).contains(&row[at])
        })
    }

    /// Standard numbers, held to what training saw.
    pub fn standard(&self, row: &[f64; COUNT]) -> [f64; COUNT] {
        std::array::from_fn(|at| {
            let held = row[at].clamp(self.low[at], self.high[at]);
            (held - self.mean[at]) / self.scale[at]
        })
    }

    /// Numbers for each feature that the model has, with 0 for the others.
    pub fn numbers(&self, found: &Value, what: &str) -> Result<[f64; COUNT]> {
        Widen(self.has).numbers(found, what)
    }
}

/// Which of `NAMES` a model has: all of them, or all but some that came later.
fn had(names: &[&str]) -> Option<[bool; COUNT]> {
    let has = NAMES.map(|name| names.contains(&name));
    let missing = (0..COUNT).filter(|at| !has[*at]);
    let kept = NAMES
        .iter()
        .zip(has)
        .filter_map(|(name, has)| has.then_some(*name));
    let later = missing
        .map(|at| NAMES[at])
        .all(|name| LATER.contains(&name));
    (later && kept.eq(names.iter().copied())).then_some(has)
}

/// Puts the numbers of a model that lacks some features in their places.
struct Widen([bool; COUNT]);

impl Widen {
    fn numbers(&self, found: &Value, what: &str) -> Result<[f64; COUNT]> {
        let count = self.0.iter().filter(|has| **has).count();
        let mut given = numbers(found, what, count)?.into_iter();
        let mut all = [0.0; COUNT];
        for (to, has) in all.iter_mut().zip(self.0) {
            if has {
                *to = given.next().ok_or_else(|| corrupt(what))?;
            }
        }
        Ok(all)
    }
}

/// The hidden units, each with its weights and bias.
pub(crate) struct Units(Vec<([f64; COUNT], f64)>);

impl Units {
    pub fn parse(found: &Value, seen: &Seen) -> Result<Self> {
        let hidden = found["units"].as_array().ok_or_else(|| corrupt("units"))?;
        if !(1..=MOST_HIDDEN).contains(&hidden.len()) {
            return Err(corrupt("units"));
        }
        let count = seen.has.iter().filter(|has| **has).count();
        let units = hidden.iter().map(|unit| {
            let all = numbers(unit, "units", count + 1)?;
            let bias = all[count];
            let weights = Value::from(&all[..count]);
            Ok((seen.numbers(&weights, "units")?, bias))
        });
        Ok(Self(units.collect::<Result<_>>()?))
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    /// What the units say of a row in standard numbers, each times its OUTPUT.
    pub fn sum(&self, row: &[f64; COUNT], output: &[f64]) -> f64 {
        let units = self.0.iter().map(|(weights, bias)| {
            let sum: f64 = row.iter().zip(weights).map(|(x, w)| x * w).sum();
            (sum + bias).tanh()
        });
        units.zip(output).map(|(u, w)| u * w).sum()
    }
}

pub struct Model {
    seen: Seen,
    units: Units,
    output: Vec<f64>,
    bias: f64,
    slope: f64,
    shift: f64,
    /// From here on the list while typing leaves a candidate out, and the list
    /// after the conversion key puts it after the others.
    pub typing: f64,
    pub conversion: f64,
}

pub(crate) fn corrupt(what: &str) -> ValidityError {
    ValidityError::Corrupt(format!("model: {what}"))
}

pub(crate) fn numbers(found: &Value, what: &str, count: usize) -> Result<Vec<f64>> {
    let list = found.as_array().ok_or_else(|| corrupt(what))?.iter();
    let list: Option<Vec<f64>> = list
        .map(|number| number.as_f64().filter(|n| n.abs() <= LARGEST))
        .collect();
    list.filter(|list| list.len() == count)
        .ok_or_else(|| corrupt(what))
}

/// A number of FOUND that has to be within these.
pub(crate) fn one(found: &Value, field: &str, from: f64, to: f64) -> Result<f64> {
    let number = found[field].as_f64().filter(|n| (from..=to).contains(n));
    number.ok_or_else(|| corrupt(field))
}

impl Model {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let found: Value = serde_json::from_slice(bytes).map_err(|_| corrupt("not JSON"))?;
        let seen = Seen::parse(&found, FORMAT)?;
        let units = Units::parse(&found, &seen)?;
        let one = |field: &str, from: f64, to: f64| one(&found, field, from, to);
        Ok(Self {
            seen,
            output: numbers(&found["output"], "output", units.len())?,
            units,
            bias: one("bias", -LARGEST, LARGEST)?,
            slope: one("slope", 0.0, LARGEST)?,
            shift: one("shift", -LARGEST, LARGEST)?,
            typing: one("typing", 0.5, 1.0)?,
            conversion: one("conversion", 0.5, 1.0)?,
        })
    }

    pub fn is_far(&self, row: &[f64; COUNT]) -> bool {
        self.seen.is_far(row)
    }

    /// Which features it was trained with.
    pub fn has(&self) -> &[bool; COUNT] {
        &self.seen.has
    }

    /// How sure it is that this is no Japanese, from 0 to 1.
    pub fn doubt(&self, row: &[f64; COUNT]) -> f64 {
        let row = self.seen.standard(row);
        let score = self.units.sum(&row, &self.output) + self.bias;
        1.0 / (1.0 + (-(self.slope * score + self.shift)).exp())
    }
}
