//! Learned corrections to what single dictionary words cost.
//!
//! The ten weights of the ranking are the same for every word, so they cannot
//! say that one spelling of a reading is usually meant where another is about
//! as cheap. A table learned from sentences with known answers
//! (`Packages/Trainer`, `local-costs-fit`) adds a small, capped amount to the lexical
//! cost of a few words, each known by its reading, spelling and grammar.
//! Without the file nothing changes.
//!
//! The table was learned from sentences, and may push single words or short
//! phrases toward what fits in a sentence. `--local-costs-min-length N` leaves
//! readings of fewer than N kana alone, and `--local-costs-ramp R` lets the
//! correction grow over R more kana: a reading of N + k kana gets
//! (k + 1) / (R + 1) of it, at most all. By default both are 0: all of it,
//! always.
use crate::Word;
use serde::Deserialize;
use std::{collections::HashMap, fs, path::Path};

/// What the file names itself, and the largest correction it may hold.
pub const FORMAT: &str = "oreoreime-local-costs-1";
pub const LARGEST: f64 = 10.0;
/// The most words a table may correct: it is meant to stay small.
const MOST: usize = 200_000;

#[derive(Deserialize)]
struct File {
    format: String,
    /// Reading, spelling, left context, correction.
    words: Vec<(String, String, u16, f64)>,
}

/// The longest reading a length setting may name.
pub const LONGEST_SETTING: usize = 64;

/// Corrections by reading, then by spelling and left context.
#[derive(Default)]
pub struct LocalCosts {
    words: HashMap<String, Vec<(Box<str>, u16, f64)>>,
    /// Readings shorter than this, in kana, are not corrected.
    min_length: usize,
    /// Over how many kana past `min_length` the correction grows to all of it.
    ramp: usize,
}

impl LocalCosts {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file: File = serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
            .map_err(|_| "Invalid local costs")?;
        Self::new(file)
    }
    fn new(file: File) -> Result<Self, String> {
        if file.format != FORMAT || file.words.len() > MOST {
            return Err("Invalid local costs".into());
        }
        let mut words: HashMap<String, Vec<(Box<str>, u16, f64)>> = HashMap::new();
        for (reading, surface, left, cost) in file.words {
            if reading.is_empty() || surface.is_empty() || !cost.is_finite() || cost.abs() > LARGEST
            {
                return Err("Invalid local costs".into());
            }
            let found = words.entry(reading).or_default();
            if found.iter().any(|(s, l, _)| **s == *surface && *l == left) {
                return Err("Invalid local costs".into());
            }
            found.push((surface.into(), left, cost));
        }
        Ok(Self {
            words,
            min_length: 0,
            ramp: 0,
        })
    }
    /// Corrects only readings of at least `min_length` kana, growing over `ramp` more.
    pub fn set_length(&mut self, min_length: usize, ramp: usize) -> Result<(), String> {
        if min_length > LONGEST_SETTING || ramp > LONGEST_SETTING {
            return Err("Invalid local costs length".into());
        }
        (self.min_length, self.ramp) = (min_length, ramp);
        Ok(())
    }
    /// How much of the correction a reading of `size` kana gets, from 0 to 1.
    pub fn scale(&self, size: usize) -> f64 {
        if size < self.min_length {
            0.0
        } else {
            ((size - self.min_length + 1) as f64 / (self.ramp + 1) as f64).min(1.0)
        }
    }
    /// Whether any word read `reading` is corrected.
    pub fn names(&self, reading: &str) -> bool {
        self.words.contains_key(reading)
    }
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.words.values().map(Vec::len).sum()
    }
    /// Adds `scale` times the corrections of the words read `reading`.
    pub fn apply(&self, reading: &str, words: &mut [Word], scale: f64) {
        let Some(found) = self.words.get(reading) else {
            return;
        };
        for word in words.iter_mut().filter(|w| w.structural == 0) {
            if let Some((_, _, cost)) = found
                .iter()
                .find(|(s, l, _)| **s == *word.surface && *l == word.left)
            {
                // Times 1.0 exactly when all of it is used, as before there was a scale.
                word.lexical += if scale == 1.0 { *cost } else { cost * scale };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn word(surface: &str, left: u16) -> Word {
        Word {
            surface: Arc::from(surface),
            left,
            right: left,
            lexical: 5.0,
            prior: 0.0,
            kana: 0.0,
            word_id: 1,
            structural: 0,
        }
    }
    fn table(words: Vec<(&str, &str, u16, f64)>) -> Result<LocalCosts, String> {
        LocalCosts::new(File {
            format: FORMAT.into(),
            words: words
                .into_iter()
                .map(|(r, s, l, c)| (r.into(), s.into(), l, c))
                .collect(),
        })
    }

    #[test]
    fn only_the_named_word_of_that_reading_and_grammar_changes() {
        let costs = table(vec![
            ("ください", "下さい", 7, 1.5),
            ("いく", "行く", 3, -2.0),
        ])
        .unwrap();
        assert_eq!(costs.len(), 2);
        let mut words = [word("下さい", 7), word("下さい", 8), word("ください", 7)];
        costs.apply("ください", &mut words, 1.0);
        let lexical: Vec<f64> = words.iter().map(|w| w.lexical).collect();
        assert_eq!(lexical, [6.5, 5.0, 5.0]);
        let mut other = [word("下さい", 7)];
        costs.apply("くださいね", &mut other, 1.0);
        assert_eq!(other[0].lexical, 5.0);
        let mut kana = [Word {
            structural: 1,
            ..word("行く", 3)
        }];
        costs.apply("いく", &mut kana, 1.0);
        assert_eq!(kana[0].lexical, 5.0);
    }

    #[test]
    fn length_settings_scale_the_correction() {
        let mut costs = table(vec![("いく", "行く", 3, -2.0)]).unwrap();
        // By default every reading gets all of it.
        assert!((0..=40).all(|size| costs.scale(size) == 1.0));
        costs.set_length(6, 0).unwrap();
        assert_eq!(
            (1..=8).map(|n| costs.scale(n)).collect::<Vec<_>>(),
            [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0]
        );
        costs.set_length(6, 3).unwrap();
        assert_eq!(
            (5..=10).map(|n| costs.scale(n)).collect::<Vec<_>>(),
            [0.0, 0.25, 0.5, 0.75, 1.0, 1.0]
        );
        let mut words = [word("行く", 3)];
        costs.apply("いく", &mut words, 0.5);
        assert_eq!(words[0].lexical, 4.0);
        assert!(costs.names("いく") && !costs.names("いくら"));
        assert!(costs.set_length(LONGEST_SETTING + 1, 0).is_err());
        assert!(costs.set_length(0, LONGEST_SETTING + 1).is_err());
    }

    #[test]
    fn rejects_what_is_not_a_small_finite_table() {
        assert!(table(vec![("あ", "亜", 1, f64::NAN)]).is_err());
        assert!(table(vec![("あ", "亜", 1, LARGEST + 0.1)]).is_err());
        assert!(table(vec![("", "亜", 1, 1.0)]).is_err());
        assert!(table(vec![("あ", "亜", 1, 1.0), ("あ", "亜", 1, 2.0)]).is_err());
        assert!(LocalCosts::new(File {
            format: "other".into(),
            words: Vec::new()
        })
        .is_err());
        let path = std::env::temp_dir().join(format!("oreoreime-local-{}", std::process::id()));
        fs::write(
            &path,
            b"{\"format\":\"oreoreime-local-costs-1\",\"words\":[]}",
        )
        .unwrap();
        assert_eq!(LocalCosts::open(&path).unwrap().len(), 0);
        fs::write(&path, b"{\"format\":").unwrap();
        assert!(LocalCosts::open(&path).is_err());
        fs::remove_file(path).unwrap();
    }
}
