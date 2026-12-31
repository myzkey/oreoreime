//! Whether a candidate after the first looks like broken Japanese, as
//! `validity.py` judges it (#133). Not used by any conversion yet; see
//! `docs/rust-validity.md`.
//!
//! What is doubted goes after the others of the first page. Nothing is taken
//! away, the first candidate never moves, and what cannot be judged is not
//! doubted. Without its files there is no judge, and `apply` leaves the
//! candidates as they are.
mod blake2b;
pub(crate) mod cli;
pub(crate) mod features;
pub(crate) mod lexicon;
pub mod next;
#[cfg(test)]
mod tests;

use crate::{
    morphology::{Analyser, Lattice, MorphologyError},
    python,
};
use features::{Description, Tools, COUNT, NAMES};
use serde_json::Value;
use std::{fmt, fs, io::Read, path::Path, sync::Arc};

pub use lexicon::Lexicon;

/// Why there is no judge. Messages name files, never their folders, and never
/// the candidates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValidityError {
    /// A file is not there or cannot be read.
    Missing(String),
    /// A file is damaged or cut short.
    Corrupt(String),
    /// Files that do not belong together.
    Mismatch(String),
    /// A version, a feature or a setting that is not known here.
    Unsupported(String),
    /// A file is larger than allowed.
    Budget(String),
    /// The morphological dictionary cannot be used.
    Dictionary(MorphologyError),
}

impl fmt::Display for ValidityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, message) = match self {
            Self::Missing(m) => ("Missing validity file", m),
            Self::Corrupt(m) => ("Corrupt validity file", m),
            Self::Mismatch(m) => ("Mismatched validity files", m),
            Self::Unsupported(m) => ("Unsupported validity file", m),
            Self::Budget(m) => ("Over the budget", m),
            Self::Dictionary(e) => return e.fmt(f),
        };
        write!(f, "{kind}: {message}")
    }
}

impl From<MorphologyError> for ValidityError {
    fn from(error: MorphologyError) -> Self {
        Self::Dictionary(error)
    }
}

pub(crate) type Result<T> = std::result::Result<T, ValidityError>;

const LARGEST_WEIGHTS: u64 = 1 << 20;

/// A file that is read whole.
pub(crate) fn read(path: &Path, name: &str, largest: u64) -> Result<Vec<u8>> {
    let missing = || ValidityError::Missing(name.into());
    let too_large = || ValidityError::Budget(format!("the {name} is too large"));
    let found = fs::metadata(path).map_err(|_| missing())?;
    if !found.is_file() {
        return Err(missing());
    }
    if found.len() > largest {
        return Err(too_large());
    }
    let file = fs::File::open(path).map_err(|_| missing())?;
    let mut bytes = Vec::new();
    // One byte past the limit, in case the file has grown since.
    let mut file = file.take(largest + 1);
    file.read_to_end(&mut bytes).map_err(|_| missing())?;
    if bytes.len() as u64 > largest {
        return Err(too_large());
    }
    Ok(bytes)
}

/// Whom the profile lets be doubted, and how far down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// From here on a candidate goes after the others.
    threshold: f64,
    /// From here on the list shown while typing leaves it out. Leaving it out
    /// there costs less: it is one key away.
    automatic: f64,
    window: usize,
}

impl Settings {
    /// The `validity` part of the engine's profile.
    pub fn parse(profile: &Value) -> Result<Self> {
        let invalid = || ValidityError::Unsupported("settings".into());
        let threshold = profile["threshold"].as_f64().ok_or_else(invalid)?;
        let automatic = match profile.get("automatic_threshold") {
            None => threshold,
            Some(value) => value.as_f64().ok_or_else(invalid)?,
        };
        let window = profile["window"].as_u64().ok_or_else(invalid)?;
        if !(0.5..1.0).contains(&threshold)
            || !(2..=100).contains(&window)
            || !(0.5..=threshold).contains(&automatic)
        {
            return Err(invalid());
        }
        Ok(Self {
            threshold,
            automatic,
            window: window as usize,
        })
    }
}

/// A logistic model over standardized features.
struct Weights {
    weights: [f64; COUNT],
    mean: [f64; COUNT],
    scale: [f64; COUNT],
    bias: f64,
}

impl Weights {
    /// What `train_validity.py` writes. Its numbers have six decimals, which
    /// `serde_json` reads as exactly as Python does.
    fn parse(bytes: &[u8]) -> Result<Self> {
        let corrupt = |what: &str| ValidityError::Corrupt(format!("weights: {what}"));
        let found: Value = serde_json::from_slice(bytes).map_err(|_| corrupt("not JSON"))?;
        let names = found["names"].as_array().ok_or_else(|| corrupt("names"))?;
        if !names.iter().map(Value::as_str).eq(NAMES.map(Some)) {
            return Err(ValidityError::Unsupported(
                "the weights are for other features".into(),
            ));
        }
        let numbers = |field: &str| -> Result<[f64; COUNT]> {
            let list = found[field].as_array().ok_or_else(|| corrupt(field))?;
            let list: Option<Vec<f64>> = list.iter().map(Value::as_f64).collect();
            list.and_then(|list| list.try_into().ok())
                .filter(|list: &[f64; COUNT]| list.iter().all(|number| number.is_finite()))
                .ok_or_else(|| corrupt(field))
        };
        let weights = Self {
            weights: numbers("weights")?,
            mean: numbers("mean")?,
            scale: numbers("scale")?,
            bias: found["bias"]
                .as_f64()
                .filter(|bias| bias.is_finite())
                .ok_or_else(|| corrupt("bias"))?,
        };
        if weights.scale.iter().any(|scale| *scale <= 0.0) {
            return Err(corrupt("scale"));
        }
        Ok(weights)
    }

    /// How much a candidate is doubted, from 0 to 1.
    fn doubt(&self, values: &[f64; COUNT]) -> f64 {
        let standard = values.iter().zip(&self.mean).zip(&self.scale);
        let score = standard
            .zip(&self.weights)
            .fold(0.0, |sum, (((value, mean), scale), weight)| {
                sum + (value - mean) / scale * weight
            })
            + self.bias;
        // Not known is not doubted.
        if score.is_finite() {
            1.0 / (1.0 + (-score).exp())
        } else {
            0.0
        }
    }
}

/// How much each candidate that was judged is doubted, in the order of the list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doubts(Vec<(String, f64)>);

impl Doubts {
    /// Nothing for a candidate that was not judged.
    pub fn get(&self, surface: &str) -> Option<f64> {
        let found = self.0.iter().find(|(judged, _)| judged == surface);
        found.map(|(_, doubt)| *doubt)
    }
    pub fn iter(&self) -> impl Iterator<Item = &(String, f64)> {
        self.0.iter()
    }
    /// As in a Python `dict`: one that is there keeps its place and gets the new value.
    fn set(&mut self, surface: &str, doubt: f64) {
        match self.0.iter_mut().find(|(judged, _)| judged == surface) {
            Some(known) => known.1 = doubt,
            None => self.0.push((surface.to_owned(), doubt)),
        }
    }
}

pub struct Validity {
    weights: Weights,
    settings: Settings,
    tools: Tools,
}

impl Validity {
    /// The dictionary may be shared with the stage that finds spelling keys.
    pub fn open(
        weights: &Path,
        lexicon: &Path,
        analyser: impl Into<Arc<Analyser>>,
        settings: Settings,
    ) -> Result<Self> {
        Ok(Self {
            weights: Weights::parse(&read(weights, "weights", LARGEST_WEIGHTS)?)?,
            settings,
            tools: Tools {
                analyser: analyser.into(),
                lattice: Lattice::default(),
                lexicon: Lexicon::open(lexicon)?,
            },
        })
    }

    /// From where on a doubted candidate goes after the others.
    pub fn threshold(&self) -> f64 {
        self.settings.threshold
    }

    /// None for a text that is too long to be analysed: it is not judged by it.
    fn describe(&mut self, reading: &str, surface: &str) -> Result<Option<Description>> {
        match features::describe(&mut self.tools, reading, surface) {
            Err(ValidityError::Dictionary(MorphologyError::Budget(_))) => Ok(None),
            other => other.map(Some),
        }
    }

    /// The features of one candidate, and how much it is doubted, for training
    /// and comparison. RANK is counted from 1.
    fn examine(
        &mut self,
        reading: &str,
        surface: &str,
        rank: usize,
        first: &Option<Description>,
    ) -> Result<Option<([f64; COUNT], f64)>> {
        let own = self.describe(reading, surface)?;
        Ok(own.zip(first.as_ref()).map(|(own, first)| {
            let values = features::features(&own, rank, first);
            (values, self.weights.doubt(&values))
        }))
    }

    /// How much each of the first `window` candidates is doubted. None for the
    /// first, the reading in kana, and letters, English spellings and symbols as
    /// typed, which are offered on purpose.
    pub fn judge<S: AsRef<str>>(&mut self, surfaces: &[S], reading: &str) -> Result<Doubts> {
        let mut doubts = Doubts::default();
        let [first, others @ ..] = surfaces else {
            return Ok(doubts);
        };
        if others.is_empty() {
            return Ok(doubts);
        }
        let first = self.describe(reading, first.as_ref())?;
        let katakana = python::katakana(reading);
        for (surface, rank) in others.iter().zip(2..=self.settings.window) {
            let surface = surface.as_ref();
            if surface == reading || surface == katakana || !features::japanese(surface) {
                continue;
            }
            let found = self.examine(reading, surface, rank, &first)?;
            doubts.set(surface, found.map_or(0.0, |(_, doubt)| doubt));
        }
        Ok(doubts)
    }

    /// The doubted ones of the first `window` go after the others there.
    pub fn reorder(&self, surfaces: Vec<String>, doubts: &Doubts) -> Vec<String> {
        let order = self.order(&surfaces, doubts);
        let mut surfaces: Vec<_> = surfaces.into_iter().map(Some).collect();
        order.iter().filter_map(|i| surfaces[*i].take()).collect()
    }

    /// The same, as the places that the candidates come from.
    pub fn order<S: AsRef<str>>(&self, surfaces: &[S], doubts: &Doubts) -> Vec<usize> {
        let mut order: Vec<usize> = (0..surfaces.len()).collect();
        let end = self.settings.window.min(surfaces.len());
        if let Some(page) = order.get_mut(1..end) {
            let threshold = self.settings.threshold;
            page.sort_by_key(|i| self.reaches(surfaces[*i].as_ref(), doubts, threshold));
        }
        order
    }

    /// Which places the list shown while typing may leave out: never the first.
    pub fn doubted<S: AsRef<str>>(&self, surfaces: &[S], doubts: &Doubts) -> Vec<usize> {
        (1..surfaces.len())
            .filter(|i| self.reaches(surfaces[*i].as_ref(), doubts, self.settings.automatic))
            .collect()
    }

    fn reaches(&self, surface: &str, doubts: &Doubts, threshold: f64) -> bool {
        doubts.get(surface).is_some_and(|doubt| doubt >= threshold)
    }
}

/// The candidates as they are to be shown, and what was doubted of them.
#[derive(Debug, Default, PartialEq)]
pub struct Judged {
    pub surfaces: Vec<String>,
    pub doubts: Doubts,
    /// Why nothing was judged although there is a judge.
    pub failed: Option<ValidityError>,
}

/// Judges and orders the candidates. Without a judge, or with one whose
/// dictionary turns out to be damaged, they stay as they are.
pub fn apply(judge: Option<&mut Validity>, surfaces: Vec<String>, reading: &str) -> Judged {
    let Some(judge) = judge else {
        return Judged {
            surfaces,
            ..Judged::default()
        };
    };
    match judge.judge(&surfaces, reading) {
        Ok(doubts) => Judged {
            surfaces: judge.reorder(surfaces, &doubts),
            doubts,
            failed: None,
        },
        Err(error) => Judged {
            surfaces,
            failed: Some(error),
            ..Judged::default()
        },
    }
}
