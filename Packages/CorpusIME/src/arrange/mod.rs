//! From what the search found and what the character model says of it to the list
//! that is shown, as `worker.py` does it for v1 (#132). Used by `worker`; see
//! `docs/rust-arrange.md`.
//!
//! Three kinds of steps, which stay apart:
//!
//! - retention (`retain`): which candidates there are;
//! - ordering (`order`): what comes before what, and nothing else;
//! - display (`display`): which part of the list is shown.
//!
//! In v1 they take turns: candidates are cut and added again after they were
//! ordered, so an order also decides about the last places. That is kept here,
//! to be the same as `worker.py`; `Arranger::arrange` says where.
pub(crate) mod cli;
mod consensus;
mod costs;
mod display;
mod order;
mod retain;
mod settings;
mod spelling;
#[cfg(test)]
mod tests;

use crate::{
    finish::{self, Extras},
    morphology::{Analyser, MorphologyError},
    v2::{
        stages::{Cancel, InferenceBackend},
        V2Error,
    },
    validity::{Doubts, Validity, ValidityError},
    Alternative,
};
pub use display::{doubts, origins, shown, Shown};
use order::{ByCost, Doubted, Names};
use retain::List;
pub use settings::Settings;
use spelling::Spelling;
use std::{fmt, sync::Arc};

/// The most candidates that the search hands over.
const LARGEST_POOL: usize = 8192;

/// Why there is no answer. Messages never have the candidates or the reading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArrangeError {
    /// A setting of the profile is not there or is not allowed.
    Settings(&'static str),
    /// The search found nothing, or more than it may.
    Pool,
    /// The costs are not one number for each candidate.
    Costs,
    /// A stage gave an order that is not one of its candidates.
    Order,
    /// The morphological dictionary cannot be used.
    Dictionary(MorphologyError),
    /// The character model gave no scores.
    Scoring(String),
    Cancelled,
}

impl fmt::Display for ArrangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Settings(field) => write!(f, "Invalid ranking setting: {field}"),
            Self::Pool => write!(f, "Invalid candidate pool"),
            Self::Costs => write!(f, "Invalid candidate costs"),
            Self::Order => write!(f, "Invalid candidate order"),
            Self::Dictionary(error) => error.fmt(f),
            Self::Scoring(why) => write!(f, "No scores: {why}"),
            Self::Cancelled => write!(f, "Cancelled"),
        }
    }
}

impl From<MorphologyError> for ArrangeError {
    fn from(error: MorphologyError) -> Self {
        Self::Dictionary(error)
    }
}

impl From<V2Error> for ArrangeError {
    fn from(error: V2Error) -> Self {
        match error {
            V2Error::Cancelled => Self::Cancelled,
            other => Self::Scoring(format!("{other:?}")),
        }
    }
}

/// What the search found for a reading.
pub struct Found<'a> {
    /// Normalized, as `crate::normalize` does.
    pub reading: &'a str,
    pub alternatives: &'a [Alternative],
    /// Usually `Extras::of` the reading.
    pub extras: &'a Extras,
}

/// The whole list of an answer. It may have one candidate more than is ever shown.
#[derive(Debug, Default, PartialEq)]
pub struct Arranged {
    pub surfaces: Vec<String>,
    pub phrases: Vec<Option<Vec<(usize, String)>>>,
    /// None without a judge, or when it failed.
    pub doubts: Option<Doubts>,
    /// Why nothing was judged although there is a judge.
    pub failed: Option<ValidityError>,
    /// The list before it was judged, and before anything was added for the
    /// reading as a whole. For comparison.
    ranked: Vec<String>,
}

impl Arranged {
    /// What the search says is best, SURFACES, with what every list gets: the
    /// answer when nothing can rank.
    pub fn unranked(surfaces: Vec<String>, found: &Found) -> Self {
        let surfaces = finish::ordered(surfaces, found.reading);
        Self {
            phrases: finish::phrases(&surfaces, found.alternatives),
            surfaces,
            ..Self::default()
        }
    }
}

pub struct Arranger {
    settings: Settings,
    spelling: Option<Spelling>,
    judge: Option<Validity>,
}

impl Arranger {
    /// ANALYSER is needed when the settings compress spellings. Without JUDGE,
    /// nothing is doubted.
    pub fn new(
        settings: Settings,
        analyser: Option<Arc<Analyser>>,
        judge: Option<Validity>,
    ) -> Result<Self, ArrangeError> {
        let spelling = match settings.compression {
            None => None,
            Some((_, mode)) => {
                let analyser = analyser.ok_or(ArrangeError::Settings("orthography_model"))?;
                Some(Spelling::new(analyser, mode))
            }
        };
        Ok(Self {
            settings,
            spelling,
            judge,
        })
    }

    /// Which candidates the character model is to score, in this order.
    pub fn chosen(&self, found: &Found) -> Vec<usize> {
        let weights = self.settings.weights(found.reading);
        costs::chosen(found.alternatives, weights, self.settings.scored)
    }

    /// A cost for each alternative, from the SCORES of those CHOSEN.
    pub fn costs(
        &self,
        found: &Found,
        chosen: &[usize],
        scores: &[f64],
    ) -> Result<Vec<f64>, ArrangeError> {
        costs::estimated(found.alternatives, chosen, scores)
    }

    /// COSTS are the character model's, one for each alternative. A request that is given up is noticed
    /// between the steps; there is no limit of time, as in `worker.py`.
    pub fn arrange(
        &mut self,
        found: &Found,
        costs: &[f64],
        cancel: &dyn Cancel,
    ) -> Result<Arranged, ArrangeError> {
        let check = || match cancel.cancelled() {
            true => Err(ArrangeError::Cancelled),
            false => Ok(()),
        };
        let (reading, extras) = (found.reading, found.extras);
        if !(1..=LARGEST_POOL).contains(&found.alternatives.len()) {
            return Err(ArrangeError::Pool);
        }
        check()?;
        let weights = self.settings.weights(reading);
        let totals = costs::totals(found.alternatives, costs, weights)?;

        // Retention. The cost of the character model is in the totals, so it
        // decides about the hundredth place too.
        let mut list = List::best(found.alternatives, &totals)?;
        // Ordering.
        if let (Some(spelling), Some((temperature, _))) =
            (&mut self.spelling, self.settings.compression)
        {
            list.describe(|surface| spelling.key(surface))?;
            list.weigh(spelling::compressed(list.candidates(), temperature))?;
            list.arrange(&ByCost)?;
        }
        check()?;
        // Retention again: up to two more, for which the last ones of the order
        // just made have to go.
        list.add_kana(reading);
        if let (Some(consensus), Some(spelling), []) = (
            &self.settings.consensus,
            &mut self.spelling,
            extras.symbols.as_slice(),
        ) {
            list.describe(|surface| spelling.key(surface))?;
            list.arrange(consensus)?;
        }
        list.cut();
        let ranked: Vec<String> = list.surfaces().into_iter().map(str::to_owned).collect();
        check()?;

        // From here to the extras only the order changes.
        let (mut doubts, mut failed) = (None, None);
        if let Some(judge) = &mut self.judge {
            match judge.judge(&ranked, reading) {
                Ok(found) => doubts = Some(found),
                Err(error) => failed = Some(error),
            }
        }
        if let (Some(judge), Some(doubts)) = (&self.judge, &doubts) {
            list.arrange(&Doubted(judge, doubts))?;
        }
        list.arrange(&Names(&extras.names))?;
        // Retention a last time: each addition pushes out one of the last.
        list.add_extras(extras, reading);
        check()?;
        let surfaces = list.into_surfaces();
        Ok(Arranged {
            phrases: finish::phrases(&surfaces, found.alternatives),
            surfaces,
            doubts,
            failed,
            ranked,
        })
    }

    pub fn judge(&self) -> Option<&Validity> {
        self.judge.as_ref()
    }

    /// Scores and arranges, and shows the first LIMIT.
    pub fn answer(
        &mut self,
        found: &Found,
        limit: usize,
        model: &mut dyn InferenceBackend,
        cancel: &dyn Cancel,
    ) -> Result<(Arranged, Shown), ArrangeError> {
        if !(1..=LARGEST_POOL).contains(&found.alternatives.len()) {
            return Err(ArrangeError::Pool);
        }
        let chosen = self.chosen(found);
        let text = |place: &usize| found.alternatives[*place].surface.as_str();
        let texts: Vec<&str> = chosen.iter().map(text).collect();
        let scores = model.score(&texts, cancel)?;
        let costs = self.costs(found, &chosen, &scores)?;
        let arranged = self.arrange(found, &costs, cancel)?;
        let shown = shown(&arranged, self.judge.as_ref(), limit);
        Ok((arranged, shown))
    }
}
