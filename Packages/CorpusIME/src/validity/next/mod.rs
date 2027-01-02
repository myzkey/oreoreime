//! The next judge of candidates (#137), an opt-in stage in place of v1's: see
//! `docs/validity-next.md`. It has three answers. Only `Invalid` moves anything,
//! and what it cannot know, it says it does not know.
//!
//! The two lists have policies of their own. The list while typing may leave out
//! what is invalid, for it is one key away. The list after the conversion key only
//! puts it after the others of the first `WINDOW`, and never loses anything.
pub mod features;
pub(crate) mod model;

use super::{read, Result, ValidityError};
use crate::{
    morphology::{Analyser, Lattice, MorphologyError},
    python,
    validity::{features::Tools, Lexicon},
};
use features::{Spelled, COUNT, NAMES};
use std::{path::Path, sync::Arc};

pub use features::{Associations, Costs};
pub use model::{Model, FORMAT};

/// How far down candidates are judged, and moved back.
pub const WINDOW: usize = 20;
const LARGEST_MODEL: u64 = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// No Japanese, surely enough and with grounds.
    Invalid,
    Valid,
    /// Neither, or nothing like it was seen in training. Never moved.
    Unknown,
}

/// Which list is being made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    Typing,
    Conversion,
}

/// One candidate, best first. COSTS are None for what the search did not find.
#[derive(Clone, Copy, Debug)]
pub struct Entry<'a> {
    pub surface: &'a str,
    pub costs: Option<Costs<'a>>,
}

#[derive(Clone, Debug, PartialEq)]
struct Judgement {
    surface: String,
    doubt: f64,
    grounds: bool,
    /// Beyond what training saw.
    far: bool,
}

/// What was said of the candidates that were judged; the thresholds are inside.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Judgements {
    list: Vec<Judgement>,
    /// From where on a doubt makes a candidate invalid, for each of the lists.
    pub typing: f64,
    pub conversion: f64,
}

impl Judgements {
    /// `Unknown` for a candidate that was not judged.
    pub fn answer(&self, surface: &str, policy: Policy) -> Answer {
        let Some(found) = self.list.iter().find(|j| j.surface == surface) else {
            return Answer::Unknown;
        };
        let threshold = match policy {
            Policy::Typing => self.typing,
            Policy::Conversion => self.conversion,
        };
        match found.doubt {
            _ if found.far => Answer::Unknown,
            doubt if doubt >= threshold && found.grounds => Answer::Invalid,
            doubt if doubt < 0.5 => Answer::Valid,
            _ => Answer::Unknown,
        }
    }
    pub fn doubt(&self, surface: &str) -> Option<f64> {
        let found = self.list.iter().find(|j| j.surface == surface);
        found.map(|j| j.doubt)
    }
    fn invalid(&self, surface: &str, policy: Policy) -> bool {
        self.answer(surface, policy) == Answer::Invalid
    }

    /// The places that the candidates come from in the list after the conversion
    /// key: the invalid ones of the first `WINDOW` after the others there.
    pub fn order<S: AsRef<str>>(&self, surfaces: &[S]) -> Vec<usize> {
        let mut order: Vec<usize> = (0..surfaces.len()).collect();
        let end = WINDOW.min(surfaces.len());
        if let Some(page) = order.get_mut(1..end) {
            page.sort_by_key(|at| self.invalid(surfaces[*at].as_ref(), Policy::Conversion));
        }
        order
    }
    /// The places that the list while typing may leave out: never the first.
    pub fn left_out<S: AsRef<str>>(&self, surfaces: &[S]) -> Vec<usize> {
        let invalid = |at: &usize| self.invalid(surfaces[*at].as_ref(), Policy::Typing);
        (1..surfaces.len()).filter(invalid).collect()
    }
}

pub struct Judge {
    model: Model,
    describer: Describer,
}

impl Judge {
    pub fn open(model: &Path, lexicon: &Path, analyser: impl Into<Arc<Analyser>>) -> Result<Self> {
        Self::of(&read(model, "model", LARGEST_MODEL)?, lexicon, analyser)
    }

    /// The same of a model that must be the one with this SHA256.
    pub fn open_recorded(
        model: &Path,
        sha256: &str,
        lexicon: &Path,
        analyser: impl Into<Arc<Analyser>>,
    ) -> Result<Self> {
        let bytes = read(model, "model", LARGEST_MODEL)?;
        if crate::sha256::hex(&bytes) != sha256 {
            return Err(ValidityError::Corrupt("next model: not as recorded".into()));
        }
        Self::of(&bytes, lexicon, analyser)
    }

    fn of(model: &[u8], lexicon: &Path, analyser: impl Into<Arc<Analyser>>) -> Result<Self> {
        let model = Model::parse(model)?;
        let describer = Describer::open(lexicon, analyser)?;
        Ok(Self { model, describer })
    }

    /// With the word models that a model with `d_local_words` needs.
    pub fn with(mut self, associations: Associations) -> Self {
        self.describer = self.describer.with(associations);
        self
    }
    /// Whether the model was trained with the costs of the word models, and so
    /// judges nothing without them.
    pub fn needs_associations(&self) -> bool {
        let has = self.model.has();
        (NAMES.iter().zip(has)).any(|(name, has)| *has && name.starts_with("d_local_"))
    }

    /// Judges the first `WINDOW` of a list. Not judged are the first one, the
    /// reading in kana, letters and symbols as typed, what the search did not find,
    /// and what TRUSTED says the user registered or chose.
    pub fn judge(
        &mut self,
        entries: &[Entry],
        reading: &str,
        trusted: &dyn Fn(&str) -> bool,
    ) -> Result<Judgements> {
        let rows = self.rows(entries, reading)?;
        Ok(self.judged(entries, &rows, trusted))
    }

    /// The features of what can be judged, for `judged`.
    pub(crate) fn rows(
        &mut self,
        entries: &[Entry],
        reading: &str,
    ) -> Result<Vec<(usize, [f64; COUNT])>> {
        if self.needs_associations() && !self.describer.has_associations() {
            return Err(ValidityError::Missing(
                "the word models of the next judge".into(),
            ));
        }
        self.describer.rows(entries, reading)
    }

    /// The same from ROWS that `describer` made of these ENTRIES.
    pub(crate) fn judged(
        &self,
        entries: &[Entry],
        rows: &[(usize, [f64; COUNT])],
        trusted: &dyn Fn(&str) -> bool,
    ) -> Judgements {
        let judged = rows.iter().filter(|(at, _)| !trusted(entries[*at].surface));
        let list = judged.map(|(at, row)| Judgement {
            surface: entries[*at].surface.to_owned(),
            doubt: self.model.doubt(row),
            grounds: features::has_grounds(row, self.model.has()),
            far: self.model.is_far(row),
        });
        Judgements {
            list: list.collect(),
            typing: self.model.typing,
            conversion: self.model.conversion,
        }
    }
}

/// Makes the features, for the judge and for training alike.
pub struct Describer {
    tools: Tools,
    associations: Option<Associations>,
}

impl Describer {
    pub fn open(lexicon: &Path, analyser: impl Into<Arc<Analyser>>) -> Result<Self> {
        Ok(Self {
            tools: Tools {
                analyser: analyser.into(),
                lattice: Lattice::default(),
                lexicon: Lexicon::open(lexicon)?,
            },
            associations: None,
        })
    }

    /// With the word models, for `d_local_words` and `d_local_content`. Without
    /// them, those are 0.
    pub fn with(mut self, associations: Associations) -> Self {
        self.associations = Some(associations);
        self
    }
    pub fn has_associations(&self) -> bool {
        self.associations.is_some()
    }

    /// The features of each candidate that can be judged, with its place.
    pub fn rows(&mut self, entries: &[Entry], reading: &str) -> Result<Vec<(usize, [f64; COUNT])>> {
        let entries = &entries[..WINDOW.min(entries.len())];
        let mut rows = Vec::new();
        let Some(Entry {
            costs: Some(first_costs),
            ..
        }) = entries.first()
        else {
            return Ok(rows);
        };
        if entries.len() < 2 {
            return Ok(rows);
        }
        let mut found = Vec::with_capacity(entries.len());
        for entry in entries {
            found.push(self.spelled(reading, entry.surface)?);
        }
        let Some(Some(first)) = found.first() else {
            return Ok(rows);
        };
        let katakana = python::katakana(reading);
        for (at, entry) in entries.iter().enumerate().skip(1) {
            let offered = entry.surface == reading
                || entry.surface == katakana
                || !super::features::japanese(entry.surface);
            let (Some(own), Some(costs), false) = (&found[at], entry.costs, offered) else {
                continue;
            };
            let higher: Vec<&Spelled> = found[..at].iter().flatten().collect();
            let (first, associations) = ((first, *first_costs), self.associations.as_ref());
            let row = features::features((own, costs), at + 1, first, &higher, associations);
            // What cannot be counted cannot be judged.
            if row.iter().all(|value| value.is_finite()) {
                rows.push((at, row));
            }
        }
        Ok(rows)
    }

    /// How two spellings differ word by word. None if one is too long.
    pub fn aligned(
        &mut self,
        reading: &str,
        own: &str,
        other: &str,
    ) -> Result<Option<features::Aligned>> {
        let (a, b) = (self.spelled(reading, own)?, self.spelled(reading, other)?);
        Ok(a.zip(b).map(|(a, b)| features::aligned(&a, &b)))
    }

    /// Whether these are the same words, however they are written. No if one of
    /// them is too long to be analysed.
    pub fn same_words(&mut self, reading: &str, a: &str, b: &str) -> Result<bool> {
        let (a, b) = (self.spelled(reading, a)?, self.spelled(reading, b)?);
        Ok(a.zip(b).is_some_and(|(a, b)| a.same_words(&b)))
    }

    /// None for a text that is too long to be analysed.
    fn spelled(&mut self, reading: &str, surface: &str) -> Result<Option<Spelled>> {
        match features::spelled(&mut self.tools, reading, surface) {
            Err(ValidityError::Dictionary(MorphologyError::Budget(_))) => Ok(None),
            other => other.map(Some),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
