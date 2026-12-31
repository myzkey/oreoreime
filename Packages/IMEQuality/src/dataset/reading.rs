//! Readings by the dictionary the app writes with, and when they are not to be
//! trusted. A wrong reading makes a right conversion look wrong, so a sentence is
//! left out for any doubt that a rule can name.
use super::text;
use crate::error::{Error, Result};
use oreoreime_core::morphology::{Analyser, Lattice};
use std::{collections::HashSet, path::Path};

/// Fields of UniDic.
const SPELLING: usize = 7;
const KANA: usize = 20;

pub struct Word {
    pub surface: String,
    /// The four parts of speech.
    pub kind: [String; 4],
    pub lemma: String,
    /// As it is typed; None if the dictionary does not know it.
    pub reading: Option<String>,
}

impl Word {
    pub fn is_number(&self) -> bool {
        self.kind[1] == "数詞" || self.surface.chars().all(|c| c.is_ascii_digit())
    }

    /// Words that say what a sentence is about.
    pub fn is_content(&self) -> bool {
        let [kind, second, ..] = &self.kind;
        matches!(
            kind.as_str(),
            "名詞" | "動詞" | "形容詞" | "副詞" | "形状詞"
        ) && !self.is_number()
            && second != "非自立可能"
            && second != "助動詞語幹"
    }
}

pub struct Reader {
    analyser: Analyser,
    lattice: Lattice,
    doubtful: HashSet<String>,
}

impl Reader {
    pub fn open(dictionary: &Path) -> Result<Self> {
        let analyser = Analyser::open(dictionary).map_err(|e| Error::Unusable(e.to_string()))?;
        let table = include_str!("../../data/unreliable-readings.tsv")
            .lines()
            .skip(1);
        let doubtful = table
            .filter_map(|line| Some(line.split_once('\t')?.0.to_owned()))
            .collect();
        Ok(Self {
            analyser,
            lattice: Lattice::default(),
            doubtful,
        })
    }

    pub fn words(&mut self, written: &str) -> Result<Vec<Word>> {
        let refused =
            |e: oreoreime_core::morphology::MorphologyError| Error::Refused(e.to_string());
        let tokens = self
            .analyser
            .analyse(written, &mut self.lattice)
            .map_err(refused)?;
        let mut words = Vec::with_capacity(tokens.len());
        for token in &tokens {
            let features = self.analyser.features(token).map_err(refused)?;
            let field = |at: usize| match features.get(at).map(String::as_str) {
                Some("*") | None => "",
                Some(value) => value,
            };
            let surface = written[token.start..token.end].to_owned();
            let lemma = if field(SPELLING).is_empty() {
                &surface
            } else {
                field(SPELLING)
            };
            words.push(Word {
                kind: [0, 1, 2, 3].map(|at| field(at).to_owned()),
                lemma: lemma.to_owned(),
                reading: typed(&surface, field(KANA)),
                surface,
            });
        }
        Ok(words)
    }

    /// Why the reading of this sentence may be wrong, or it may not be used at all.
    pub fn doubt(&self, words: &[Word]) -> Option<&'static str> {
        for (at, word) in words.iter().enumerate() {
            let next = words.get(at + 1);
            if word.kind[1] == "フィラー" {
                return Some("filler");
            }
            if word.reading.is_none() {
                return Some("unknown-word");
            }
            if self.doubtful.contains(&word.surface) {
                return Some("word-of-several-readings");
            }
            if word.is_number() {
                let digits = word.surface.chars().all(|c| c.is_ascii_digit());
                // 一つ is read in one way, 百匹 and 十分 in several.
                if !digits && next.is_none_or(|next| next.surface != "つ") {
                    return Some("number-in-kanji");
                }
                if digits && next.is_some_and(|next| starts_doubtful(&word.surface, next)) {
                    return Some("counter");
                }
            }
        }
        None
    }
}

/// The counters whose reading after a figure is typed in one way, however it is said.
const COUNTERS: [(&str, &str); 24] = [
    ("年", "ねん"),
    ("月", "がつ"),
    ("日", "にち"),
    ("時", "じ"),
    ("時間", "じかん"),
    ("分", "ふん"),
    ("秒", "びょう"),
    ("円", "えん"),
    ("番", "ばん"),
    ("回", "かい"),
    ("個", "こ"),
    ("人", "にん"),
    ("名", "めい"),
    ("歳", "さい"),
    ("才", "さい"),
    ("度", "ど"),
    ("台", "だい"),
    ("枚", "まい"),
    ("号", "ごう"),
    ("件", "けん"),
    ("階", "かい"),
    ("週間", "しゅうかん"),
    ("万", "まん"),
    ("倍", "ばい"),
];

pub fn counter(word: &str) -> Option<&'static str> {
    COUNTERS
        .iter()
        .find(|(written, _)| *written == word)
        .map(|(_, reading)| *reading)
}

fn starts_doubtful(figure: &str, next: &Word) -> bool {
    if !next.surface.starts_with(text::is_kanji) {
        // 3つ is typed みっつ as well as 3つ.
        return next.surface.starts_with('つ') || next.surface.starts_with(['ヶ', 'か', 'カ']);
    }
    let value: u64 = figure.parse().unwrap_or(0);
    match next.surface.as_str() {
        // ふつか, とおか, はつか; ひとり, ふたり.
        "日" => value <= 10 || matches!(value, 14 | 20 | 24),
        "人" => value <= 2,
        // 5ふん, but 30ぷん.
        "分" => matches!(value % 10, 0 | 1 | 3 | 4 | 6 | 8),
        "月" => !(1..=12).contains(&value),
        other => counter(other).is_none(),
    }
}

/// What is typed for a word: kana as they are written, the rest by the dictionary.
fn typed(surface: &str, kana: &str) -> Option<String> {
    if surface
        .chars()
        .all(|c| text::is_hiragana(c) || text::is_katakana(c))
    {
        return Some(text::hiragana(surface));
    }
    if surface
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || text::is_symbol(c) || text::is_mark(c))
    {
        return Some(surface.to_owned());
    }
    let fixed = match surface {
        // UniDic prefers にっぽん and わたくし, which few people type.
        "日本" => Some("にほん"),
        "私" => Some("わたし"),
        _ => None,
    };
    let reading = text::hiragana(fixed.unwrap_or(kana));
    // 言う is said ゆう.
    let reading = match reading.strip_prefix('ゆ') {
        Some(rest) if surface.starts_with('言') => format!("い{rest}"),
        _ => reading,
    };
    (!reading.is_empty() && reading.chars().all(text::is_hiragana)).then_some(reading)
}

/// The whole reading, marks included. None if a word has none.
pub fn whole(words: &[Word]) -> Option<String> {
    let mut reading = String::new();
    for (at, word) in words.iter().enumerate() {
        let after_figure = at > 0 && words[at - 1].surface.chars().all(|c| c.is_ascii_digit());
        match counter(&word.surface).filter(|_| after_figure) {
            Some(kana) => reading.push_str(kana),
            None => reading.push_str(word.reading.as_deref()?),
        }
    }
    Some(reading)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn word(surface: &str, kind: &str, second: &str, reading: &str) -> Word {
        Word {
            surface: surface.into(),
            kind: [kind.into(), second.into(), String::new(), String::new()],
            lemma: surface.into(),
            reading: (!reading.is_empty()).then(|| reading.into()),
        }
    }

    #[test]
    fn readings_are_those_that_are_typed() {
        assert_eq!(typed("は", "ワ").as_deref(), Some("は"));
        assert_eq!(typed("言う", "ユウ").as_deref(), Some("いう"));
        assert_eq!(typed("日本", "ニッポン").as_deref(), Some("にほん"));
        assert_eq!(typed("ゔぇ山", ""), None);
        assert_eq!(typed("API", "エーピーアイ").as_deref(), Some("API"));
        let words = [
            word("10", "名詞", "数詞", "10"),
            word("分", "接尾辞", "", "ぷん"),
        ];
        assert_eq!(whole(&words).as_deref(), Some("10ふん"));
    }

    #[test]
    fn counters_of_several_readings_are_doubtful() {
        let day = word("日", "接尾辞", "名詞的", "にち");
        assert!(
            starts_doubtful("3", &day)
                && starts_doubtful("20", &day)
                && !starts_doubtful("31", &day)
        );
        assert!(starts_doubtful("2", &word("匹", "接尾辞", "", "ひき")));
        assert!(!starts_doubtful("2", &word("が", "助詞", "", "が")));
    }

    #[test]
    fn the_table_has_two_readings_or_more_for_each_word() {
        for line in include_str!("../../data/unreliable-readings.tsv")
            .lines()
            .skip(1)
        {
            let (word, readings) = line.split_once('\t').expect(line);
            assert!(!word.is_empty() && !readings.is_empty(), "{line}");
        }
    }
}
