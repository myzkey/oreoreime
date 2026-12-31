//! What the engine's profile says of ranking.
use super::{consensus::Consensus, retain::Retention, spelling::Mode, ArrangeError};
use serde_json::Value;

/// The numbers of the search, then the cost of the character model.
pub type Weights = [f64; 10];

/// A number, and not what could be read as one.
pub fn number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    short_weights: Weights,
    long_weights: Weights,
    /// The most kana of a reading that is short.
    short_length: usize,
    /// The most candidates that the character model scores.
    pub scored: Option<usize>,
    /// None leaves the spellings of the same words where they are.
    pub compression: Option<(f64, Mode)>,
    pub consensus: Option<Consensus>,
    /// Not known to `worker.py`, which always does as v1.
    pub retention: Retention,
}

impl Settings {
    /// What `worker.py` refuses at the first request is refused here.
    pub fn parse(profile: &Value) -> Result<Self, ArrangeError> {
        let weights = |field: &'static str| {
            let list = profile[field].as_array().into_iter().flatten();
            let list: Option<Vec<f64>> = list.map(number).collect();
            list.filter(|list| list.iter().all(|weight| weight.abs() <= 100.0))
                .and_then(|list| list.try_into().ok())
                .ok_or(ArrangeError::Settings(field))
        };
        let count = |field: &'static str| {
            let found = profile[field].as_u64().map(|n| n as usize);
            found.ok_or(ArrangeError::Settings(field))
        };
        let scored = match profile.get("neural_limit") {
            None | Some(Value::Null) => None,
            Some(_) => Some(count("neural_limit")?),
        };
        if scored.is_some_and(|limit| !(32..=8192).contains(&limit)) {
            return Err(ArrangeError::Settings("neural_limit"));
        }
        const TEMPERATURE: ArrangeError = ArrangeError::Settings("orthography_temperature");
        let temperature = number(&profile["orthography_temperature"]).ok_or(TEMPERATURE)?;
        if temperature <= 0.0 {
            return Err(TEMPERATURE);
        }
        let compression = match profile["orthography_mode"].as_str() {
            _ if temperature >= 1.0 => None,
            Some("full") => Some((temperature, Mode::Full)),
            Some("lemma") => Some((temperature, Mode::Lemma)),
            _ => return Err(ArrangeError::Settings("orthography_mode")),
        };
        let consensus = match profile.get("consensus") {
            None | Some(Value::Null) => None,
            Some(found) => Some(Consensus::parse(found)?),
        };
        if consensus.is_some() && compression.is_none() {
            // It needs the dictionary that is only opened for the compression.
            return Err(ArrangeError::Settings("consensus"));
        }
        let retention = match profile.get("retention").map(Value::as_str) {
            None | Some(Some("v1")) => Retention::V1,
            Some(Some("reserved")) => Retention::Reserved,
            _ => return Err(ArrangeError::Settings("retention")),
        };
        Ok(Self {
            retention,
            short_weights: weights("short_weights")?,
            long_weights: weights("long_weights")?,
            short_length: count("short_length")?,
            scored,
            compression,
            consensus,
        })
    }

    /// READING is normalized.
    pub fn weights(&self, reading: &str) -> &Weights {
        let kana = reading.chars().filter(|c| ('ぁ'..='ヿ').contains(c));
        if kana.count() > self.short_length {
            &self.long_weights
        } else {
            &self.short_weights
        }
    }
}
