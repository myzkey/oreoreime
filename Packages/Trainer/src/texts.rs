//! `texts`: sentences to train the next judge with, from text that this project
//! already trains with and may (`Data/sources.lock.json`). No sentence of the
//! development sets is among them.
//!
//!   texts --tatoeba FILE.tsv --wikipedia FILE.parquet --seen DOCUMENTS.json[,...]
//!         --avoid FILE[,...] --dictionary DIR --output NEW.json [--seed N]
//!         [--for judge|preference]
//!
//! For preference there are more of them, and parts of them too: phrases, for that
//! is how most is typed, and phrases that begin with a figure.
//!
//! From Tatoeba come only sentences that the models were trained with: one in
//! twenty is kept for measuring for good. From Wikipedia come only articles of the
//! archive that the models never saw, for with text they know every pair of words
//! would be one that was found.
use crate::{
    arguments::Arguments,
    chance::Chance,
    items,
    manifest::{write_new, Manifest},
    measure::length_group,
    parquet,
    quality::{
        reading::{whole, Reader, Word},
        text::{
            balanced, bare, has_contact, is_kanji, is_mark, is_plain, is_symbol, sentences, tidy,
        },
    },
    Result,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

const SHORTEST: usize = 4;
const LONGEST: usize = 60;
/// How many of each source, kind and length (up to 16 kana, 17 to 24, 25 and more).
/// Long, mixed and names are what v1's judge was never trained with.
const WANTED: [(&str, &str, [usize; 3]); 6] = [
    ("tatoeba", "plain", [300, 350, 300]),
    ("tatoeba", "name", [50, 100, 100]),
    ("tatoeba", "mixed", [30, 50, 80]),
    ("wikipedia", "plain", [100, 150, 250]),
    ("wikipedia", "name", [100, 150, 300]),
    ("wikipedia", "mixed", [80, 150, 350]),
];

const WANTED_FOR_PREFERENCE: [(&str, &str, [usize; 3]); 10] = [
    ("tatoeba", "plain", [4000, 1500, 1000]),
    ("tatoeba", "name", [300, 300, 200]),
    ("tatoeba", "mixed", [400, 300, 300]),
    ("tatoeba", "phrase", [2500, 0, 0]),
    ("tatoeba", "figure", [700, 0, 0]),
    ("wikipedia", "plain", [1000, 800, 700]),
    ("wikipedia", "name", [400, 400, 400]),
    ("wikipedia", "mixed", [600, 700, 700]),
    ("wikipedia", "phrase", [2500, 0, 0]),
    ("wikipedia", "figure", [900, 0, 0]),
];
/// Kana of a phrase.
const PHRASE: std::ops::RangeInclusive<usize> = 2..=12;

/// CRC-32, as `zlib` has it: what decides which sentences are left out for good.
fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |mut crc, byte| {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
        crc
    })
}

/// One in twenty, always the same: `everyday-models` leaves these out of the models.
pub(crate) fn is_left_out(text: &str) -> bool {
    use unicode_normalization::UnicodeNormalization;
    let marks = |c: &char| !"。、！？!?「」 ".contains(*c);
    let bare: String = text.nfkc().filter(marks).collect();
    crc32(bare.as_bytes()).is_multiple_of(20)
}

fn is_usable(text: &str) -> bool {
    let fits = |c: char| is_plain(c) || is_mark(c) || is_symbol(c) || c.is_ascii_alphanumeric();
    text.chars().all(fits) && text.chars().any(is_kanji) && balanced(text) && !has_contact(text)
}

fn kind(words: &[Word]) -> Option<&'static str> {
    let proper = |w: &Word| w.kind[1] == "固有名詞";
    // Readings of people's names are guesses, and people are nobody's example.
    if words.iter().any(|w| proper(w) && w.kind[2] == "人名") {
        return None;
    }
    let other = |c: char| c.is_ascii() || is_symbol(c);
    Some(if words.iter().any(|w| w.surface.chars().any(other)) {
        "mixed"
    } else if words.iter().any(proper) {
        "name"
    } else {
        "plain"
    })
}

/// Where a phrase begins: at a word that can stand alone, after one that ends the
/// phrase before.
fn begins(words: &[Word], at: usize) -> bool {
    let leans = |w: &Word| matches!(w.kind[0].as_str(), "助詞" | "助動詞" | "接尾辞");
    let ends = |w: &Word| leans(w) || matches!(w.kind[0].as_str(), "補助記号" | "副詞");
    match words.get(at) {
        None => true,
        Some(word) if leans(word) || word.kind[0] == "補助記号" => false,
        Some(word) => at == 0 || ends(&words[at - 1]) && word.kind[1] != "非自立可能",
    }
}

/// Whether there is a figure like 3.5.
fn has_point(text: &str) -> bool {
    with_points(text) != text
}

/// `3.5` is typed 3てん5.
fn with_points(reading: &str) -> String {
    let all: Vec<char> = reading.chars().collect();
    let digit = |at: Option<usize>| {
        at.and_then(|at| all.get(at))
            .is_some_and(char::is_ascii_digit)
    };
    let typed = |(at, c): (usize, &char)| match c {
        '.' if digit(at.checked_sub(1)) && digit(Some(at + 1)) => "てん".to_owned(),
        c => c.to_string(),
    };
    all.iter().enumerate().map(typed).collect()
}

struct Chosen<'a> {
    reader: Reader,
    avoid: HashSet<String>,
    chance: &'a mut Chance,
    left: BTreeMap<(&'static str, &'static str, usize), usize>,
    parts: bool,
    rows: Vec<Value>,
}

impl Chosen<'_> {
    fn full(&self, source: &str) -> bool {
        self.left
            .iter()
            .all(|((of, ..), left)| *of != source || *left == 0)
    }

    fn offer(&mut self, source: &'static str, family: &str, written: &str) -> Result<()> {
        let tidied = tidy(written);
        // Most is typed without marks, and some with them.
        let surface = if self.chance.below(5) == 0 {
            tidied
        } else {
            bare(&tidied)
        };
        if !is_usable(&surface) {
            return Ok(());
        }
        let words = self.reader.words(&surface).map_err(|e| e.to_string())?;
        let (None, Some(kind)) = (self.reader.doubt(&words), kind(&words)) else {
            return Ok(());
        };
        let Some(reading) = whole(&words) else {
            return Ok(());
        };
        if !self.parts {
            if (SHORTEST..=LONGEST).contains(&reading.chars().count()) {
                self.add(source, kind, family, reading, surface);
            }
            return Ok(());
        }
        let reading = with_points(&reading);
        if (SHORTEST..=LONGEST).contains(&reading.chars().count()) {
            self.add(source, kind, family, reading, surface);
        }
        // One phrase of each sentence, and one that begins with a figure.
        let starts: Vec<usize> = (0..=words.len()).filter(|at| begins(&words, *at)).collect();
        let mut phrases: Vec<(usize, usize)> = Vec::new();
        for (at, from) in starts.iter().enumerate() {
            phrases.extend(starts[at + 1..].iter().take(2).map(|to| (*from, *to)));
        }
        self.chance.shuffle(&mut phrases);
        let mut found = [false; 2];
        for (from, to) in phrases {
            let part = &words[from..to];
            let figure = part[0].is_number();
            let Some(reading) = whole(part).map(|reading| with_points(&reading)) else {
                continue;
            };
            let surface: String = part.iter().map(|word| word.surface.as_str()).collect();
            let fits = PHRASE.contains(&reading.chars().count())
                && !surface.contains(is_mark)
                && surface.chars().any(is_kanji);
            // 3.5 alone is worth learning too, and has no kanji.
            let decimal = figure && has_point(&surface);
            if !(fits || decimal) || std::mem::replace(&mut found[usize::from(figure)], true) {
                continue;
            }
            let kind = if figure { "figure" } else { "phrase" };
            self.add(source, kind, family, reading, surface);
        }
        Ok(())
    }

    fn add(
        &mut self,
        source: &'static str,
        kind: &'static str,
        family: &str,
        reading: String,
        surface: String,
    ) {
        let left = self.left.get_mut(&(source, kind, length_group(&reading)));
        let Some(left) = left.filter(|left| **left > 0) else {
            return;
        };
        if self.avoid.contains(&bare(&surface)) || !self.avoid.insert(reading.clone()) {
            return;
        }
        self.avoid.insert(bare(&surface));
        *left -= 1;
        self.rows.push(json!({
            "id": format!("{source}/{family}"), "family": format!("{source}/{family}"),
            "category": format!("{source}-{kind}"), "reading": reading, "surface": surface,
        }));
    }
}

pub fn run(words: &[String]) -> Result<()> {
    let known = [
        "tatoeba",
        "wikipedia",
        "seen",
        "avoid",
        "dictionary",
        "output",
        "seed",
        "for",
    ];
    let given = Arguments::parse(words, &known)?;
    let seed = given.number("seed", 137)?;
    let (parts_too, wanted) = match given.get("for") {
        None | Some("judge") => (false, &WANTED[..]),
        Some("preference") => (true, &WANTED_FOR_PREFERENCE[..]),
        Some(_) => return Err("--for judge or --for preference".into()),
    };
    let mut manifest = Manifest::default();
    let mut avoid = HashSet::new();
    for (at, path) in given.need("avoid")?.split(',').enumerate() {
        manifest.read(&format!("avoid-{at}"), path.as_ref())?;
        for item in items::read(path.as_ref())? {
            avoid.insert(item.reading);
            avoid.extend(item.right.iter().map(|text| bare(&tidy(text))));
        }
    }
    let mut seen = HashSet::new();
    for (at, path) in given.need("seen")?.split(',').enumerate() {
        let list = manifest.read(&format!("seen-{at}"), path.as_ref())?;
        let list: Value = serde_json::from_slice(&list).map_err(|e| e.to_string())?;
        // One list, or one for each part they had.
        let one = list.as_array().into_iter().flatten();
        let parts = list
            .as_object()
            .into_iter()
            .flat_map(|parts| parts.values());
        let all = one.chain(parts.filter_map(Value::as_array).flatten());
        seen.extend(all.filter_map(|d| d["id"].as_str().map(str::to_owned)));
    }
    let dictionary = given.path("dictionary")?;
    manifest.read("dictionary", &dictionary.join("manifest.json"))?;
    let mut chance = Chance::new(seed);

    let tatoeba = manifest.read("tatoeba", &given.path("tatoeba")?)?;
    let tatoeba = String::from_utf8(tatoeba).map_err(|e| e.to_string())?;
    let mut everyday: Vec<(&str, &str)> = tatoeba
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let id = fields.next()?;
            let written = fields.nth(1)?;
            (!is_left_out(written)).then_some((id, written))
        })
        .collect();
    chance.shuffle(&mut everyday);

    let archive = manifest.read("wikipedia", &given.path("wikipedia")?)?;
    let mut ids = Vec::new();
    let column = |name: &str, see: &mut dyn FnMut(&str)| {
        parquet::column(&archive, name, see).map_err(|e| e.to_string())
    };
    column("id", &mut |id| ids.push(id.to_owned()))?;
    let (mut articles, mut at) = (Vec::new(), 0);
    // One in four is far more than is needed, and fits in memory.
    let mut taken = Chance::new(seed ^ 1);
    column("text", &mut |article| {
        if !seen.contains(&ids[at]) && taken.below(4) == 0 {
            articles.push((ids[at].clone(), article.to_owned()));
        }
        at += 1;
    })?;
    if at != ids.len() {
        return Err("Articles without a number".into());
    }
    chance.shuffle(&mut articles);

    let reader = Reader::open(&dictionary).map_err(|e| e.to_string())?;
    let left = wanted.iter().flat_map(|(source, kind, counts)| {
        (0..3).map(move |group| ((*source, *kind, group), counts[group]))
    });
    let mut chosen = Chosen {
        reader,
        avoid,
        chance: &mut chance,
        left: left.collect(),
        parts: parts_too,
        rows: Vec::new(),
    };
    for (id, written) in everyday {
        if chosen.full("tatoeba") {
            break;
        }
        chosen.offer("tatoeba", id, written)?;
    }
    for (id, article) in articles {
        if chosen.full("wikipedia") {
            break;
        }
        // One of each article: many say the same thing over and over.
        let parts = sentences(&article, true);
        if !parts.is_empty() {
            let part = chosen.chance.below(parts.len());
            chosen.offer("wikipedia", &id, &parts[part])?;
            // Figures like 3.5 are rare, and typed in a way of their own.
            let other = parts.iter().position(|other| has_point(other));
            if let Some(other) = other.filter(|other| parts_too && *other != part) {
                chosen.offer("wikipedia", &id, &parts[other])?;
            }
        }
    }
    let missing: usize = chosen.left.values().sum();
    let rows = chosen.rows;
    println!("{} sentences, {missing} fewer than wanted", rows.len());
    let output = given.path("output")?;
    write_new(&output, &json!(rows))?;
    manifest.read("output", &output)?;
    let settings = json!({ "seed": seed, "wanted": wanted, "missing": missing });
    write_new(
        &output.with_extension("manifest.json"),
        &manifest.written(settings),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_is_left_out_is_what_python_leaves_out() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        // By `sentences.is_left_out`.
        for (text, wanted) in LEFT_OUT {
            assert_eq!(is_left_out(text), wanted, "{text}");
        }
    }
    #[test]
    fn phrases_begin_where_words_can_stand_alone() {
        use crate::quality::reading::Word;
        let word = |surface: &str, kind: &str, second: &str| Word {
            surface: surface.into(),
            kind: [kind.into(), second.into(), String::new(), String::new()],
            lemma: surface.into(),
            reading: None,
        };
        let words = [
            word("駅", "名詞", "普通名詞"),
            word("まで", "助詞", "副助詞"),
            word("3", "名詞", "数詞"),
            word("分", "名詞", "普通名詞"),
            word("歩い", "動詞", "一般"),
            word("て", "助詞", "接続助詞"),
            word("いる", "動詞", "非自立可能"),
        ];
        let starts: Vec<usize> = (0..=7).filter(|at| begins(&words, *at)).collect();
        assert_eq!(starts, [0, 2, 7]);
    }
    #[test]
    fn a_decimal_is_typed_with_its_point_in_kana() {
        assert_eq!(with_points("3.5ばい"), "3てん5ばい");
        assert_eq!(with_points("a.b.1."), "a.b.1.");
    }
    const LEFT_OUT: [(&str, bool); 4] = [
        ("きみにちょっとしたものをもってきたよ。", false),
        ("何かしてみましょう。", false),
        ("「喋りすぎだと思う」。", true),
        ("ああ、君がやったんだね！", true),
    ];
}
