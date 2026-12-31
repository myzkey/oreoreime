//! The candidate that the first ones agree on, as `reranking.py` finds it: the
//! least cost, with the expected difference from the others added.
use super::{
    retain::Candidate,
    settings::number,
    spelling::{Key, Piece},
    ArrangeError,
};
use crate::python::sum;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Metric {
    /// How many characters, and pairs of them, two spellings share.
    Character,
    /// Whether they are the same words.
    Lemma,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Consensus {
    strength: f64,
    temperature: f64,
    /// How many of the first candidates have a say.
    support: usize,
    /// How many of them may become the first.
    decision: usize,
    metric: Metric,
    /// Only one whose words are of the same kinds as those of the first.
    same_pos: bool,
}

impl Consensus {
    /// The `consensus` part of the engine's profile.
    pub fn parse(profile: &Value) -> Result<Self, ArrangeError> {
        let invalid = || ArrangeError::Settings("consensus");
        let count = |field: &str, usual: usize| match profile.get(field) {
            None => Some(usual),
            Some(value) => value.as_u64().map(|n| n as usize),
        };
        let found = Self {
            strength: number(&profile["strength"]).ok_or_else(invalid)?,
            temperature: number(&profile["temperature"]).ok_or_else(invalid)?,
            support: count("support", 16).ok_or_else(invalid)?,
            decision: count("decision", 8).ok_or_else(invalid)?,
            metric: match profile.get("metric").map(Value::as_str) {
                None | Some(Some("character")) => Metric::Character,
                Some(Some("lemma")) => Metric::Lemma,
                _ => return Err(invalid()),
            },
            same_pos: match profile.get("same_pos") {
                None => false,
                Some(value) => value.as_bool().ok_or_else(invalid)?,
            },
        };
        let valid = (0.0..=32.0).contains(&found.strength)
            && found.temperature > 0.0
            && found.temperature <= 32.0
            && (2..=32).contains(&found.support)
            && (1..=10).contains(&found.decision);
        valid.then_some(found).ok_or_else(invalid)
    }

    /// The place of the best. COSTS are finite, one for each candidate, and the
    /// candidates have their keys.
    pub fn best(&self, candidates: &[Candidate], costs: &[f64]) -> usize {
        if candidates.len() < 2 || self.strength == 0.0 {
            return 0;
        }
        let candidates = &candidates[..self.support.min(candidates.len())];
        let costs = &costs[..candidates.len()];
        let least = costs.iter().copied().fold(f64::INFINITY, f64::min);
        let weight = |cost: &f64| (-(cost - least) / self.temperature).exp();
        let weights: Vec<f64> = costs.iter().map(weight).collect();
        let total = sum(weights.iter().copied());
        let likely: Vec<f64> = weights.into_iter().map(|weight| weight / total).collect();
        let grams: Vec<[Counts; 2]> = match self.metric {
            Metric::Character => candidates.iter().map(|c| grams(&c.surface)).collect(),
            Metric::Lemma => Vec::new(),
        };
        let alike = |a: usize, b: usize| match self.metric {
            Metric::Character => similarity(&grams[a], &grams[b]),
            Metric::Lemma => f64::from(candidates[a].key == candidates[b].key),
        };
        let mut best = (f64::INFINITY, 0);
        for place in 0..self.decision.min(candidates.len()) {
            if place > 0 && self.same_pos && !same_kinds(&candidates[0].key, &candidates[place].key)
            {
                continue;
            }
            let others = likely.iter().enumerate();
            let risk = sum(others.map(|(other, p)| p * (1.0 - alike(place, other))));
            let cost = costs[place] + self.strength * risk;
            if cost < best.0 {
                best = (cost, place);
            }
        }
        best.1
    }
}

/// Never for one that has a word without a lemma.
fn same_kinds(first: &Option<Key>, other: &Option<Key>) -> bool {
    let kinds = |key: &Option<Key>| -> Option<Vec<String>> {
        let pieces = key.as_ref()?.iter().map(Piece::part_of_speech);
        pieces.map(|kind| kind.map(str::to_owned)).collect()
    };
    kinds(other).is_some_and(|other| kinds(first) == Some(other))
}

type Counts = HashMap<(char, Option<char>), usize>;

/// The characters of a text, and the pairs of them.
fn grams(text: &str) -> [Counts; 2] {
    let characters: Vec<char> = text.chars().collect();
    let mut found = [Counts::new(), Counts::new()];
    for (i, first) in characters.iter().enumerate() {
        *found[0].entry((*first, None)).or_default() += 1;
        if let Some(second) = characters.get(i + 1) {
            *found[1].entry((*first, Some(*second))).or_default() += 1;
        }
    }
    found
}

fn similarity(a: &[Counts; 2], b: &[Counts; 2]) -> f64 {
    let values = a.iter().zip(b).map(|(a, b)| {
        let count = a.values().sum::<usize>() + b.values().sum::<usize>();
        let shared = |(gram, n): (&_, &usize)| b.get(gram).map_or(0, |m| *n.min(m));
        match count {
            0 => 1.0,
            _ => (2 * a.iter().map(shared).sum::<usize>()) as f64 / count as f64,
        }
    });
    sum(values) / 2.0
}
