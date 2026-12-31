//! What the character model is asked, and what each path costs with its answer.
use super::{settings::Weights, ArrangeError};
use crate::{python::sum, Alternative};
use std::cmp::Ordering::Equal;

/// The cost of the character language model, among the numbers of the search.
const CHARACTERS: usize = 3;

/// The places of the best LIMIT by the search alone, or all as they are.
pub fn chosen(alternatives: &[Alternative], weights: &Weights, limit: Option<usize>) -> Vec<usize> {
    let mut places: Vec<usize> = (0..alternatives.len()).collect();
    let Some(limit) = limit.filter(|limit| *limit < places.len()) else {
        return places;
    };
    let cost = |a: &Alternative| sum(a.features.iter().zip(weights).map(|(f, w)| f * w));
    let costs: Vec<f64> = alternatives.iter().map(cost).collect();
    places.sort_by(|a, b| {
        let order = costs[*a].partial_cmp(&costs[*b]).unwrap_or(Equal);
        order.then_with(|| alternatives[*a].surface.cmp(&alternatives[*b].surface))
    });
    places.truncate(limit);
    places
}

/// A cost for each, with SCORES for those CHOSEN. The others are estimated from
/// the language model, moved by the usual difference.
pub fn estimated(
    alternatives: &[Alternative],
    chosen: &[usize],
    scores: &[f64],
) -> Result<Vec<f64>, ArrangeError> {
    if chosen.len() != scores.len() || scores.iter().any(|score| score.is_nan()) {
        return Err(ArrangeError::Costs);
    }
    let known = |place: usize| alternatives[place].features[CHARACTERS];
    let mut costs = vec![None; alternatives.len()];
    let mut offsets = Vec::with_capacity(chosen.len());
    for (place, score) in chosen.iter().zip(scores) {
        costs[*place] = Some(*score);
        offsets.push(score - known(*place));
    }
    offsets.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Equal));
    let offset = offsets.get(offsets.len() / 2).copied().unwrap_or(0.0);
    let filled = costs.into_iter().enumerate();
    Ok(filled
        .map(|(place, cost)| cost.unwrap_or_else(|| known(place) + offset))
        .collect())
}

pub fn totals(
    alternatives: &[Alternative],
    costs: &[f64],
    weights: &Weights,
) -> Result<Vec<f64>, ArrangeError> {
    if alternatives.len() != costs.len() {
        return Err(ArrangeError::Costs);
    }
    let total = |(a, cost): (&Alternative, &f64)| {
        let numbers = a.features.iter().chain([cost]);
        sum(numbers.zip(weights).map(|(number, weight)| number * weight))
    };
    Ok(alternatives.iter().zip(costs).map(total).collect())
}
