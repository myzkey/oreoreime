//! Ordering: what comes before what. A stage here says only where each
//! candidate goes, so it can neither add one nor lose one.
use super::{consensus::Consensus, retain::List, ArrangeError};
use crate::{
    finish,
    validity::{next::Judgements, Doubts, Validity},
};
use std::cmp::Ordering::{self, Equal};

/// Every place of a list once, in a new order. It cannot be made otherwise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Permutation(Vec<usize>);

impl Permutation {
    /// None if a place is missing, is there twice, or is not in the list.
    pub fn checked(places: Vec<usize>) -> Option<Self> {
        let mut seen = vec![false; places.len()];
        for place in &places {
            if std::mem::replace(seen.get_mut(*place)?, true) {
                return None;
            }
        }
        Some(Self(places))
    }
    /// Equal ones stay as they are.
    pub fn sorted(length: usize, mut compare: impl FnMut(usize, usize) -> Ordering) -> Self {
        let mut places: Vec<usize> = (0..length).collect();
        places.sort_by(|a, b| compare(*a, *b));
        Self(places)
    }
    /// One goes before all the others.
    pub fn first(length: usize, place: usize) -> Self {
        let mut places: Vec<usize> = (0..length).collect();
        if let Some(before) = places.get_mut(..=place) {
            before.rotate_right(1);
        }
        Self(places)
    }
    pub fn places(&self) -> &[usize] {
        &self.0
    }
}

/// A stage that orders. What it is given, it can only read.
pub trait Order {
    fn order(&self, list: &List) -> Result<Permutation, ArrangeError>;
}

/// The cheapest first; then by spelling, code point by code point.
pub struct ByCost;
impl Order for ByCost {
    fn order(&self, list: &List) -> Result<Permutation, ArrangeError> {
        let found = list.candidates();
        Ok(Permutation::sorted(found.len(), |a, b| {
            let (a, b) = (&found[a], &found[b]);
            // Not `total_cmp`: 0.0 and -0.0 tie. There is no NaN; see `List::weigh`.
            let costs = a.cost.partial_cmp(&b.cost).unwrap_or(Equal);
            costs.then_with(|| a.surface.cmp(&b.surface))
        }))
    }
}

/// The candidate that the first ones agree on goes first.
impl Order for Consensus {
    fn order(&self, list: &List) -> Result<Permutation, ArrangeError> {
        let found = list.candidates();
        // The kana that was added has no cost: it is far behind.
        let known = found.iter().filter_map(|c| c.cost);
        let added = known
            .reduce(|a, b| if b > a { b } else { a })
            .unwrap_or(0.0)
            + 32.0;
        let costs: Vec<f64> = found.iter().map(|c| c.cost.unwrap_or(added)).collect();
        if costs.iter().any(|cost| !cost.is_finite()) {
            return Err(ArrangeError::Costs);
        }
        Ok(Permutation::first(found.len(), self.best(found, &costs)))
    }
}

/// What looks like broken Japanese goes after the others of the first page.
pub struct Doubted<'a>(pub &'a Validity, pub &'a Doubts);
impl Order for Doubted<'_> {
    fn order(&self, list: &List) -> Result<Permutation, ArrangeError> {
        checked(self.0.order(&list.surfaces(), self.1))
    }
}

/// What the next judge calls invalid, in the same way.
pub struct Invalid<'a>(pub &'a Judgements);
impl Order for Invalid<'_> {
    fn order(&self, list: &List) -> Result<Permutation, ArrangeError> {
        checked(self.0.order(&list.surfaces()))
    }
}

/// The order that preference gave.
pub struct Preferred(pub Permutation);
impl Order for Preferred {
    fn order(&self, _: &List) -> Result<Permutation, ArrangeError> {
        Ok(self.0.clone())
    }
}

/// The spellings of one name take their listed order, in the places they hold.
pub struct Names<'a>(pub &'a [String]);
impl Order for Names<'_> {
    fn order(&self, list: &List) -> Result<Permutation, ArrangeError> {
        checked(finish::name_order(&list.surfaces(), self.0))
    }
}

fn checked(places: Vec<usize>) -> Result<Permutation, ArrangeError> {
    Permutation::checked(places).ok_or(ArrangeError::Order)
}
