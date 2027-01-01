//! From what the search found and what the character model says of it to the list
//! that is shown, as `worker.py` did it for v1 (#132). Used by `worker`; see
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
//! to be the same as `worker.py` was; `Arranger::arrange` says where. With
//! `"retention": "reserved"` in the profile no order decides about that.
pub(crate) mod cli;
mod consensus;
mod costs;
mod display;
mod order;
pub mod preference;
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
    validity::{
        next::{self, Answer, Costs, Entry, Judgements, Policy},
        Doubts, Validity, ValidityError,
    },
    Alternative,
};
pub use display::{doubts, origins, shown, Shown};
use order::{ByCost, Doubted, Invalid, Names, Preferred};
use preference::Preference;
use retain::{List, Retention};
pub use settings::Settings;
use spelling::Spelling;
use std::{fmt, sync::Arc};
use unicode_normalization::{is_nfc, UnicodeNormalization};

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
    /// The same of the next judge, which then judged in place of v1's.
    pub judgements: Option<Judgements>,
    /// Why nothing was judged although there is a judge.
    pub failed: Option<ValidityError>,
    /// The list before it was judged, and before anything was added for the
    /// reading as a whole. For comparison.
    pub(crate) ranked: Vec<String>,
    /// What each of these cost.
    pub(crate) costs: Vec<Option<f64>>,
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
    next: Option<next::Judge>,
    preference: Option<Preference>,
}

/// What the search and the character model said of the first of these SURFACES,
/// from the cheapest path of each, as `List::best` keeps it.
fn entries<'a>(
    surfaces: &'a [String],
    found: &Found<'a>,
    costs: &'a [f64],
    totals: &[f64],
) -> Vec<Entry<'a>> {
    let surfaces = &surfaces[..next::WINDOW.min(surfaces.len())];
    let mut places: Vec<Option<usize>> = vec![None; surfaces.len()];
    for (at, alternative) in found.alternatives.iter().enumerate() {
        let written = &alternative.surface;
        let normal = |s: &String| s == written || !is_nfc(written) && written.nfc().eq(s.chars());
        if let Some(place) = surfaces.iter().position(normal) {
            let known = &mut places[place];
            if known.is_none_or(|other| totals[at] < totals[other]) {
                *known = Some(at);
            }
        }
    }
    let entry = |(surface, place): (&'a String, Option<usize>)| Entry {
        surface,
        costs: place.map(|at| Costs {
            search: &found.alternatives[at].features,
            neural: costs[at],
            phrases: &found.alternatives[at].phrases,
        }),
    };
    surfaces.iter().zip(places).map(entry).collect()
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
            next: None,
            preference: None,
        })
    }

    /// With preference after the judge. Without it nothing here changes.
    pub fn with_preference(mut self, preference: Preference) -> Self {
        self.preference = Some(preference);
        self
    }

    /// With this judge in place of v1's. Without it nothing here changes.
    pub fn with_next(mut self, judge: next::Judge) -> Self {
        (self.judge, self.next) = (None, Some(judge));
        self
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
        let mut list = match self.settings.retention {
            Retention::V1 => List::best(found.alternatives, &totals)?,
            // Then nothing is cut off after this, whatever the order.
            Retention::Reserved => List::with_room(found.alternatives, &totals, extras, reading)?,
        };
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
        let before: Vec<Option<f64>> = list.candidates().iter().map(|c| c.cost).collect();
        check()?;

        // From here to the extras only the order changes.
        // What names a symbol is not for preference to order.
        let preferring = self.preference.is_some() && extras.symbols.is_empty();
        let (entries, mut rows) = match self.next.is_some() || preferring {
            true => (entries(&ranked, found, costs, &totals), Some(Vec::new())),
            false => (Vec::new(), None),
        };
        let (mut doubts, mut judgements, mut failed) = (None, None, None);
        if let Some(judge) = &mut self.next {
            match judge.describer().rows(&entries, reading) {
                Ok(described) => {
                    // The app itself keeps what the user registered or chose.
                    judgements = Some(judge.judged(&entries, &described, &|_| false));
                    rows = Some(described);
                }
                Err(error) => (failed, rows) = (Some(error), None),
            }
        } else if let Some(judge) = &mut self.judge {
            match judge.judge(&ranked, reading) {
                Ok(found) => doubts = Some(found),
                Err(error) => failed = Some(error),
            }
        }
        if let (Some(judge), Some(doubts)) = (&self.judge, &doubts) {
            list.arrange(&Doubted(judge, doubts))?;
        }
        if let Some(judgements) = &judgements {
            list.arrange(&Invalid(judgements))?;
        }
        if let Some(preference) = self.preference.as_mut().filter(|_| preferring) {
            check()?;
            if let Some(describer) = preference.describer().filter(|_| self.next.is_none()) {
                // Without a description the order stays as it is.
                rows = describer.rows(&entries, reading).ok();
            }
            if let Some(rows) = &rows {
                let threshold = self.judge.as_ref().map(Validity::threshold);
                let invalid = |surface: &str| match (&judgements, &doubts, threshold) {
                    (Some(judged), ..) => {
                        judged.answer(surface, Policy::Conversion) == Answer::Invalid
                    }
                    (None, Some(doubts), Some(from)) => {
                        doubts.get(surface).is_some_and(|doubt| doubt >= from)
                    }
                    _ => false,
                };
                let listed = list.candidates().iter().map(|one| preference::Listed {
                    surface: &one.surface,
                    cost: one.cost,
                    invalid: invalid(&one.surface),
                    row: (rows.iter())
                        .find(|(at, _)| entries[*at].surface == one.surface)
                        .map(|(_, row)| row),
                });
                let listed: Vec<preference::Listed> = listed.collect();
                let order = Preferred(preference.order(&listed));
                list.arrange(&order)?;
            }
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
            judgements,
            failed,
            ranked,
            costs: before,
        })
    }

    /// The costs of the first of SURFACES, for training.
    pub(crate) fn entries<'a>(
        &self,
        surfaces: &'a [String],
        found: &Found<'a>,
        costs: &'a [f64],
    ) -> Result<Vec<Entry<'a>>, ArrangeError> {
        let weights = self.settings.weights(found.reading);
        let totals = costs::totals(found.alternatives, costs, weights)?;
        Ok(entries(surfaces, found, costs, &totals))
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
