//! Learned corrections to what single dictionary words cost.
//!
//! The ten weights of the ranking are the same for every word, so they cannot
//! say that one spelling of a reading is usually meant where another is about
//! as cheap. A table learned from sentences with known answers
//! (`Python/train_local_costs.py`) adds a small, capped amount to the lexical
//! cost of a few words, each known by its reading, spelling and grammar.
//! Without the file nothing changes.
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

/// Corrections by reading, then by spelling and left context.
#[derive(Default)]
pub struct LocalCosts {
    words: HashMap<String, Vec<(Box<str>, u16, f64)>>,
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
        Ok(Self { words })
    }
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.words.values().map(Vec::len).sum()
    }
    /// Adds the corrections of the words read `reading`.
    pub fn apply(&self, reading: &str, words: &mut [Word]) {
        let Some(found) = self.words.get(reading) else {
            return;
        };
        for word in words.iter_mut().filter(|w| w.structural == 0) {
            if let Some((_, _, cost)) = found
                .iter()
                .find(|(s, l, _)| **s == *word.surface && *l == word.left)
            {
                word.lexical += cost;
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
        costs.apply("ください", &mut words);
        let lexical: Vec<f64> = words.iter().map(|w| w.lexical).collect();
        assert_eq!(lexical, [6.5, 5.0, 5.0]);
        let mut other = [word("下さい", 7)];
        costs.apply("くださいね", &mut other);
        assert_eq!(other[0].lexical, 5.0);
        let mut kana = [Word {
            structural: 1,
            ..word("行く", 3)
        }];
        costs.apply("いく", &mut kana);
        assert_eq!(kana[0].lexical, 5.0);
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
