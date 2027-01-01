//! One input of a set, and how a text becomes one.
use super::{
    overlap::{self, Marks},
    plan::{Plan, Source},
    reading::{self, Reader, Word},
    sources::Record,
    text,
};
use crate::error::Result;
use serde::{Deserialize, Serialize};

/// As `sentences.read_items` of the Python tool reads it: reading, surface, family
/// and category. The rest says where it is from.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Item {
    pub id: String,
    pub reading: String,
    pub surface: String,
    pub family: Option<String>,
    pub category: Option<String>,
    pub source: String,
    /// Who wrote the sentence: people, or a model for this project.
    pub written_by: String,
    /// Who gave the reading: people, or the dictionary (unidic).
    pub reading_by: String,
    /// Made by a rule from another input of the same set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

pub struct Candidate {
    pub item: Item,
    pub marks: Marks,
    /// With 、 and so on inside: surface and reading.
    pub marked: Option<(String, String)>,
}

fn category(
    plan: &Plan,
    source: &Source,
    record: &Record,
    words: &[Word],
    reading: &str,
) -> &'static str {
    let length = reading.chars().count();
    match source.kind.as_str() {
        _ if !reading.chars().all(text::is_hiragana) => "mixed",
        "business" => "business",
        "word" if !record.term => "word",
        "word" | "name" => "name",
        _ if length >= plan.long => "long",
        "conversation" => "conversation",
        _ if words.iter().any(|word| word.kind[1] == "固有名詞") => "name",
        _ => "general",
    }
}

/// The sentences of a record: one, if it is a word or people gave its reading.
pub fn texts(source: &Source, record: &Record) -> Vec<String> {
    if record.reading.is_some() {
        return vec![record.text.clone()];
    }
    // An article has headings and lists; only what ends like a sentence is one.
    text::sentences(
        &record.text,
        matches!(source.format.as_str(), "wiki" | "ntrex" | "conllu"),
    )
}

/// An input of one sentence, or the rule that leaves it out.
pub fn candidate(
    plan: &Plan,
    source: &Source,
    record: &Record,
    number: usize,
    sentence: &str,
    reader: &mut Reader,
) -> Result<std::result::Result<Candidate, &'static str>> {
    if text::has_contact(sentence) {
        return Ok(Err("contact"));
    }
    let written = text::tidy(sentence);
    if !text::balanced(&written) {
        return Ok(Err("brackets"));
    }
    let known = |c: char| {
        text::is_plain(c) || text::is_mark(c) || c.is_ascii_alphanumeric() || text::is_symbol(c)
    };
    if !written.chars().all(known) {
        return Ok(Err("other-characters"));
    }
    // Nobody types the spelling of old texts today.
    if source.since.is_some() && written.chars().any(text::is_old_spelling) {
        return Ok(Err("old-spelling"));
    }
    let surface = text::bare(&written);
    let wanted = matches!(source.kind.as_str(), "word" | "name");
    if !surface
        .chars()
        .any(|c| text::is_kanji(c) || wanted && text::is_katakana(c))
    {
        return Ok(Err("no-kanji"));
    }
    let words = reader.words(&written)?;
    let by_people = record.reading.is_some();
    // What a lexeme of Wikidata is, people only sometimes wrote down: the dictionary
    // looks for names in it once more.
    let lexeme = source.format == "lexemes";
    if !by_people || source.private || lexeme {
        if words.iter().any(|word| word.kind[2] == "人名") {
            return Ok(Err("name-of-a-person"));
        }
        if lexeme && words.iter().any(|word| word.kind[1] == "固有名詞") {
            return Ok(Err("proper-noun"));
        }
        if source.private
            && (words
                .iter()
                .any(|w| w.kind[1] == "固有名詞" || w.is_number())
                || surface.contains(|c: char| c.is_ascii_alphanumeric()))
        {
            return Ok(Err("private"));
        }
    }
    if !wanted {
        let first = words.first().map_or("", |word| word.kind[0].as_str());
        if words.len() < 2
            || matches!(first, "助詞" | "助動詞" | "接尾辞" | "補助記号")
                && !written.starts_with('「')
        {
            return Ok(Err("fragment"));
        }
    }
    let whole = match &record.reading {
        Some(reading) => text::hiragana(&text::tidy(reading)),
        None => {
            if let Some(why) = reader.doubt(&words) {
                return Ok(Err(why));
            }
            match reading::whole(&words) {
                Some(reading) => reading,
                None => return Ok(Err("unknown-word")),
            }
        }
    };
    let bare = text::bare(&whole);
    let typed = |c: char| text::is_hiragana(c) || c.is_ascii_alphanumeric() || text::is_symbol(c);
    if !bare.chars().all(typed) {
        return Ok(Err("reading-not-kana"));
    }
    let length = bare.chars().count();
    let shortest = if wanted { 2 } else { plan.shortest };
    if !(shortest..=plan.longest).contains(&length) {
        return Ok(Err("length"));
    }
    // What is stored has no marks, and may be taken apart otherwise then.
    let stored = reader.words(&surface)?;
    let inside = written.trim_matches(text::is_mark).contains('、');
    let id = if number == 0 {
        record.id.clone()
    } else {
        format!("{}#{number}", record.id)
    };
    Ok(Ok(Candidate {
        marks: overlap::marks(&surface, &text::skeleton(&bare), &words).also(&stored),
        marked: (inside && bare.chars().all(text::is_hiragana)).then_some((written, whole)),
        item: Item {
            id,
            category: Some(category(plan, source, record, &words, &bare).into()),
            reading: bare,
            surface,
            family: None,
            source: source.id.clone(),
            written_by: if source.own { "model" } else { "people" }.into(),
            reading_by: match (source.own, by_people) {
                (true, _) => "model",
                (_, true) => "people",
                _ => "unidic",
            }
            .into(),
            from: None,
            rule: None,
        },
    }))
}
