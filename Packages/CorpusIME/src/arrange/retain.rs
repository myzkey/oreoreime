//! Retention: which candidates there are. Only what is in this file adds a
//! candidate or takes one away.
use super::{
    order::{Order, Permutation},
    spelling::Key,
    ArrangeError,
};
use crate::{
    finish::{Extras, LONGEST},
    python, Alternative,
};
use std::{cmp::Ordering::Equal, collections::HashSet};
use unicode_normalization::UnicodeNormalization;

/// Where the reading goes at the latest, and the same in katakana.
const HIRAGANA_PLACE: usize = 9;
const KATAKANA_PLACE: usize = 99;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Candidate {
    pub surface: String,
    /// None for what the search did not find.
    pub cost: Option<f64>,
    /// None until someone asks for it.
    pub key: Option<Key>,
}

/// How what is added later finds its place (`retention` in the profile).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Retention {
    /// As in `worker.py`: it pushes out the last ones of the order so far.
    #[default]
    V1,
    /// It has its place from the beginning, so no order decides who stays.
    Reserved,
}

/// What a list has in the end whatever it costs: the reading, the same in
/// katakana, and what the reading as a whole adds.
fn always(extras: &Extras, reading: &str) -> HashSet<String> {
    let emoji = extras.emoji.iter().map(|(_, emoji)| emoji);
    let added = extras.symbols.iter().chain(&extras.everyday).chain(emoji);
    let kana = [reading.to_owned(), python::katakana(reading)];
    added.cloned().chain(kana).collect()
}

/// Different spellings, best first. Outside of this file its order and its costs
/// may change, but not what is in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct List(Vec<Candidate>);

impl List {
    /// The cheapest spellings that the search found, by TOTALS, one for each.
    pub fn best(alternatives: &[Alternative], totals: &[f64]) -> Result<Self, ArrangeError> {
        Self::cheapest(alternatives, totals, LONGEST, &HashSet::new())
    }

    /// The same, but only as many as leave room for what is added later. What the
    /// search found of that itself is there too.
    pub fn with_room(
        alternatives: &[Alternative],
        totals: &[f64],
        extras: &Extras,
        reading: &str,
    ) -> Result<Self, ArrangeError> {
        let always = always(extras, reading);
        let room = LONGEST.saturating_sub(always.len());
        Self::cheapest(alternatives, totals, room, &always)
    }

    /// The first MOST by TOTALS, not counting those that ALWAYS stay.
    fn cheapest(
        alternatives: &[Alternative],
        totals: &[f64],
        most: usize,
        always: &HashSet<String>,
    ) -> Result<Self, ArrangeError> {
        // Python's order of a list with NaN depends on how it sorts.
        if alternatives.len() != totals.len() || totals.iter().any(|t| t.is_nan()) {
            return Err(ArrangeError::Costs);
        }
        let mut found: Vec<(&str, f64)> = alternatives
            .iter()
            .map(|a| a.surface.as_str())
            .zip(totals.iter().copied())
            .collect();
        // Not `total_cmp`: 0.0 and -0.0 tie.
        found.sort_by(|a, b| {
            let costs = a.1.partial_cmp(&b.1).unwrap_or(Equal);
            costs.then_with(|| a.0.cmp(b.0))
        });
        let mut seen = HashSet::new();
        let mut list = Vec::new();
        let mut others = 0;
        for (surface, total) in found {
            if others == most && always.is_empty() {
                break;
            }
            let surface: String = surface.nfc().collect();
            let counts = !always.contains(&surface);
            if (!counts || others < most) && seen.insert(surface.clone()) {
                others += usize::from(counts);
                list.push(Candidate {
                    surface,
                    cost: Some(total),
                    key: None,
                });
            }
        }
        Ok(Self(list))
    }

    /// The reading as it is, and in katakana, are always there, and not far down.
    pub fn add_kana(&mut self, reading: &str) {
        let katakana = python::katakana(reading);
        for (surface, latest) in [
            (reading, HIRAGANA_PLACE),
            (katakana.as_str(), KATAKANA_PLACE),
        ] {
            let candidate = match self.0.iter().position(|c| c.surface == surface) {
                Some(place) if place <= latest => continue,
                Some(place) => self.0.remove(place),
                None => Candidate {
                    surface: surface.to_owned(),
                    ..Candidate::default()
                },
            };
            self.0.insert(latest.min(self.0.len()), candidate);
        }
    }

    /// What is usually meant by the reading, symbols and emoji. They push out as
    /// many of the last candidates as there is no room for.
    pub fn add_extras(&mut self, extras: &Extras, reading: &str) {
        let surfaces = std::mem::take(self).into_surfaces();
        let surfaces = extras.add_to(surfaces, reading).into_iter();
        self.0 = surfaces
            .map(|surface| Candidate {
                surface,
                ..Candidate::default()
            })
            .collect();
    }

    pub fn cut(&mut self) {
        self.0.truncate(LONGEST);
    }

    pub fn candidates(&self) -> &[Candidate] {
        &self.0
    }
    pub fn surfaces(&self) -> Vec<&str> {
        self.0.iter().map(|c| c.surface.as_str()).collect()
    }
    pub fn into_surfaces(self) -> Vec<String> {
        self.0.into_iter().map(|c| c.surface).collect()
    }

    /// Asks for the keys that are not known yet.
    pub fn describe<E>(&mut self, mut key: impl FnMut(&str) -> Result<Key, E>) -> Result<(), E> {
        for candidate in self.0.iter_mut().filter(|c| c.key.is_none()) {
            candidate.key = Some(key(&candidate.surface)?);
        }
        Ok(())
    }

    /// Other costs for what is there, which do not move it yet.
    pub fn weigh(&mut self, costs: Vec<Option<f64>>) -> Result<(), ArrangeError> {
        if costs.len() != self.0.len() || costs.iter().flatten().any(|cost| cost.is_nan()) {
            return Err(ArrangeError::Costs);
        }
        for (candidate, cost) in self.0.iter_mut().zip(costs) {
            candidate.cost = cost;
        }
        Ok(())
    }

    pub fn arrange(&mut self, stage: &impl Order) -> Result<(), ArrangeError> {
        let order = stage.order(self)?;
        self.apply(&order)
    }
    fn apply(&mut self, order: &Permutation) -> Result<(), ArrangeError> {
        if order.places().len() != self.0.len() {
            return Err(ArrangeError::Order);
        }
        self.0 = order
            .places()
            .iter()
            .map(|place| std::mem::take(&mut self.0[*place]))
            .collect();
        Ok(())
    }
}
