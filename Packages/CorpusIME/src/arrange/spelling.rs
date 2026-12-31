//! Which candidates are the same words in another spelling, as `orthography.py`
//! says it: the lemmas of UniDic. Homophones are different words.
use super::retain::Candidate;
use crate::morphology::{Analyser, Lattice, MorphologyError};
use std::{collections::HashMap, sync::Arc};

/// How many features a word of UniDic has, and which of them count.
const FEATURES: usize = 29;
const PART_OF_SPEECH: usize = 0;
const LEMMA: usize = 7;
const FULL: [usize; 4] = [PART_OF_SPEECH, 6, LEMMA, 20];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The lemma, how it is read, and how it is read here.
    Full,
    Lemma,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Piece {
    /// A word without a lemma stands for itself.
    Literal(String),
    /// The part of speech, then the rest.
    Word(Vec<String>),
}
impl Piece {
    pub fn part_of_speech(&self) -> Option<&str> {
        match self {
            Self::Literal(_) => None,
            Self::Word(fields) => fields.first().map(String::as_str),
        }
    }
}
/// Equal for spellings of the same words.
pub type Key = Vec<Piece>;

pub struct Spelling {
    analyser: Arc<Analyser>,
    lattice: Lattice,
    mode: Mode,
}
impl Spelling {
    pub fn new(analyser: Arc<Analyser>, mode: Mode) -> Self {
        Self {
            analyser,
            lattice: Lattice::default(),
            mode,
        }
    }

    pub fn key(&mut self, surface: &str) -> Result<Key, MorphologyError> {
        let tokens = match self.analyser.analyse(surface, &mut self.lattice) {
            // Far longer than any reading: it is like nothing else.
            Err(MorphologyError::Budget(_)) => return Ok(vec![Piece::Literal(surface.into())]),
            found => found?,
        };
        let piece = |token| {
            let line = self.analyser.feature_line(token)?;
            let word = if line.contains('"') {
                self.word(self.analyser.features(token)?.iter().map(String::as_str))
            } else {
                self.word(line.split(','))
            };
            Ok(word.unwrap_or_else(|| Piece::Literal(surface[token.start..token.end].into())))
        };
        tokens.iter().map(piece).collect()
    }

    fn word<'a>(&self, features: impl Iterator<Item = &'a str>) -> Option<Piece> {
        let (mut found, mut count) = ([""; FEATURES], 0);
        for feature in features {
            *found.get_mut(count)? = feature;
            count += 1;
        }
        if count != FEATURES || matches!(found[LEMMA], "" | "*") {
            return None;
        }
        let counted: &[usize] = match self.mode {
            Mode::Full => &FULL,
            Mode::Lemma => &[PART_OF_SPEECH, LEMMA],
        };
        Some(Piece::Word(
            counted.iter().map(|i| found[*i].to_owned()).collect(),
        ))
    }
}

/// The best cost of the same words stays; other spellings of them come nearer to
/// it as TEMPERATURE goes from 1 to 0.
pub fn compressed(candidates: &[Candidate], temperature: f64) -> Vec<Option<f64>> {
    let mut best: HashMap<&Option<Key>, f64> = HashMap::new();
    for candidate in candidates {
        if let Some(cost) = candidate.cost {
            let least = best.entry(&candidate.key).or_insert(f64::INFINITY);
            if cost < *least {
                *least = cost;
            }
        }
    }
    let nearer = |c: &Candidate| {
        let least = *best.get(&c.key)?;
        Some(least + temperature * (c.cost? - least))
    };
    candidates.iter().map(nearer).collect()
}
