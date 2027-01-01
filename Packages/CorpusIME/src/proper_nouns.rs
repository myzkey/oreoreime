//! Well-known names of several words that the dictionary lacks: people, works,
//! facilities, organisations and places (#167, docs/proper-nouns.md). The table
//! is made by `ime-quality-rs proper-noun-entries` from Wikidata and given with
//! `--proper-nouns`. A name joins the ordinary search as one word, so it also
//! works inside a sentence, and it never comes before a word of its own reading
//! that the dictionary has.
use crate::Word;
use std::{collections::BTreeMap, fs, ops::Bound, path::Path, sync::Arc};

pub const FORMAT: &str = "# oreoreime-proper-nouns-1";
/// A person takes the left context of a family name and the right one of a given
/// name, as if the two were said together; every other name is a proper noun.
pub const FAMILY: (&str, &str) = ("さとう", "佐藤");
pub const GIVEN: (&str, &str) = ("たろう", "太郎");
/// How much more a name costs than the cheapest word of its reading at least.
const STEP: f64 = 1.5;
const MOST: f64 = 100.0;

struct Name {
    surface: Arc<str>,
    person: bool,
    cost: f64,
}

/// The grammar that names take.
pub struct Templates {
    pub person: Word,
    pub other: Word,
}

pub struct ProperNouns {
    index: BTreeMap<Box<str>, Vec<Name>>,
}

fn is_reading(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| ('ぁ'..='ゖ').contains(&c) || c == 'ー' || c == '・')
}

impl ProperNouns {
    pub fn open(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path).map_err(|e| format!("Proper nouns: {e}"))?;
        Self::parse(&text)
    }

    /// The first line is the format; then reading, spelling, kind and cost.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines();
        if lines.next() != Some(FORMAT) {
            return Err("Proper nouns: not oreoreime-proper-nouns-1".into());
        }
        let mut index: BTreeMap<Box<str>, Vec<Name>> = BTreeMap::new();
        for (number, line) in lines.enumerate() {
            let bad = || format!("Proper nouns: line {} is malformed", number + 2);
            let fields: Vec<&str> = line.split('\t').collect();
            let [reading, surface, kind, cost] = fields[..] else {
                return Err(bad());
            };
            let person = match kind {
                "person" => true,
                "work" | "facility" | "organisation" | "place" => false,
                _ => return Err(bad()),
            };
            let cost: f64 = cost.parse().map_err(|_| bad())?;
            if !is_reading(reading) || surface.is_empty() || !(0.0..=MOST).contains(&cost) {
                return Err(bad());
            }
            let names = index.entry(reading.into()).or_default();
            if names.iter().any(|name| name.surface.as_ref() == surface) {
                return Err(bad());
            }
            names.push(Name {
                surface: Arc::from(surface),
                person,
                cost,
            });
        }
        Ok(Self { index })
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.index.values().map(Vec::len).sum()
    }

    /// Whether a longer name starts with `key`, so the search keeps going.
    pub fn continues(&self, key: &str) -> bool {
        self.index
            .range::<str, _>((Bound::Excluded(key), Bound::Unbounded))
            .next()
            .is_some_and(|(reading, _)| reading.starts_with(key))
    }

    /// Adds the names read `key` that are not among `words` already, each at
    /// least STEP dearer than the cheapest of them.
    pub fn add(&self, key: &str, words: &mut Vec<Word>, templates: &Templates) {
        let Some(names) = self.index.get(key) else {
            return;
        };
        let total = |word: &Word| word.lexical + word.prior;
        let floor = words.iter().map(total).min_by(f64::total_cmp);
        for name in names {
            if words.iter().any(|word| word.surface == name.surface) {
                continue;
            }
            let base = if name.person {
                &templates.person
            } else {
                &templates.other
            };
            let cost = floor.map_or(name.cost, |floor| name.cost.max(floor + STEP));
            words.push(Word {
                surface: name.surface.clone(),
                lexical: cost,
                prior: 0.0,
                kana: 0.0,
                structural: 0,
                ..base.clone()
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn word(surface: &str, left: u16, right: u16, lexical: f64) -> Word {
        Word {
            surface: Arc::from(surface),
            left,
            right,
            lexical,
            prior: 0.5,
            kana: 0.0,
            word_id: u32::from(left),
            structural: 0,
        }
    }
    fn templates() -> Templates {
        Templates {
            person: word("佐藤", 3, 4, 15.0),
            other: word("グーグル", 9, 9, 4.0),
        }
    }
    const TABLE: &str = "# oreoreime-proper-nouns-1
みやざきはやお\t宮崎駿\tperson\t16
こうし\t孔子\tperson\t16
こうし\t講師\twork\t16
きめつのやいば\t鬼滅の刃\twork\t12.5
わっかないし\t稚内市\tplace\t16";

    #[test]
    fn names_take_their_grammar_and_cost() {
        let table = ProperNouns::parse(TABLE).unwrap();
        assert_eq!(table.len(), 5);
        let mut words = Vec::new();
        table.add("みやざきはやお", &mut words, &templates());
        assert_eq!(words.len(), 1);
        let name = &words[0];
        assert_eq!(name.surface.as_ref(), "宮崎駿");
        assert_eq!((name.left, name.right, name.word_id), (3, 4, 3));
        assert_eq!((name.lexical, name.prior), (16.0, 0.0));
        let mut words = Vec::new();
        table.add("きめつのやいば", &mut words, &templates());
        assert_eq!((words[0].left, words[0].lexical), (9, 12.5));
        let mut words = Vec::new();
        table.add("わっかないし", &mut words, &templates());
        assert_eq!((words[0].left, words[0].lexical), (9, 16.0));
        let mut plain = vec![word("猫", 1, 1, 3.0)];
        table.add("ねこ", &mut plain, &templates());
        assert_eq!(plain.len(), 1);
    }

    #[test]
    fn dictionary_words_stay_first_and_are_not_doubled() {
        let table = ProperNouns::parse(TABLE).unwrap();
        let mut words = vec![word("講師", 1, 1, 20.0)];
        table.add("こうし", &mut words, &templates());
        let surfaces: Vec<&str> = words.iter().map(|w| w.surface.as_ref()).collect();
        assert_eq!(surfaces, ["講師", "孔子"]);
        // 20 + 0.5 of the dictionary's word, and the step.
        assert_eq!(words[1].lexical, 22.0);
        assert_eq!(words[0].lexical, 20.0);
    }

    #[test]
    fn prefixes_continue_only_toward_longer_names() {
        let table = ProperNouns::parse(TABLE).unwrap();
        assert!(table.continues("みやざき") && table.continues("きめつの"));
        assert!(!table.continues("みやざきはやお") && !table.continues("ねこ"));
    }

    #[test]
    fn malformed_tables_are_refused() {
        for text in [
            "",
            "みやざきはやお\t宮崎駿\tperson\t16",
            "# oreoreime-proper-nouns-1\nみやざきはやお\t宮崎駿\tperson",
            "# oreoreime-proper-nouns-1\nみやざきはやお\t宮崎駿\tthing\t16",
            "# oreoreime-proper-nouns-1\nミヤザキ\t宮崎駿\tperson\t16",
            "# oreoreime-proper-nouns-1\nみやざき\t\tperson\t16",
            "# oreoreime-proper-nouns-1\nみやざき\t宮崎\tperson\tNaN",
            "# oreoreime-proper-nouns-1\nみやざき\t宮崎\tperson\t-1",
            "# oreoreime-proper-nouns-1\nみやざき\t宮崎\tperson\t1\nみやざき\t宮崎\twork\t2",
        ] {
            assert!(ProperNouns::parse(text).is_err(), "{text}");
        }
        assert_eq!(ProperNouns::parse(FORMAT).unwrap().len(), 0);
    }
}
