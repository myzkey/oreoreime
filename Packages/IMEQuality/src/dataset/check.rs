//! Looks at finished sets again, without knowing how they were made. Counts only:
//! nothing that is held out is shown.
use super::{
    build::{self, Places, MANIFEST, SETS},
    item::Item,
    overlap::{self, Marks},
    plan::{self, CATEGORIES},
    reading::{self, Reader},
    sources::{self, Record},
    text, trained,
};
use crate::{
    error::{refused, Result},
    json, paths,
};
use oreoreime_core::sha256;
use serde_json::Value;
use std::{collections::HashSet, path::Path};

/// What must not be, and what is only good to know.
pub struct Found {
    pub problems: Vec<String>,
    pub notes: Vec<String>,
}

/// Text of the project that is in the sets, and that something is learned from.
fn own_in_training(own: &[Marks], pool: &[(Marks, String)]) -> usize {
    let sentences: HashSet<&str> = own.iter().map(|m| m.sentence.as_str()).collect();
    let readings: HashSet<&str> = own.iter().map(|m| m.reading.as_str()).collect();
    pool.iter()
        .filter(|(marks, _)| {
            sentences.contains(marks.sentence.as_str()) || readings.contains(marks.reading.as_str())
        })
        .count()
}

pub fn run(places: &Places, reader: &mut Reader, folder: &Path) -> Result<Found> {
    let manifest: Value = json::read(&folder.join(MANIFEST))?;
    if manifest["format"] != build::FORMAT {
        return refused("a manifest of another version");
    }
    let plan = plan::plan(&places.root, places.collection.plan)?;
    let mut problems = Vec::new();
    for (name, set) in [
        ("plan_sha256", places.collection.plan),
        ("sources_sha256", places.collection.sources),
    ] {
        if manifest[name] != sha256::hex(&paths::read(&places.root.join(set))?) {
            problems.push(format!("{set} has changed since the sets were made"));
        }
    }
    let mut compared: Vec<Vec<(Marks, String)>> = Vec::new();
    // First what existed before.
    let mut before = Vec::new();
    let all = plan::sources(&places.root, places.collection.sources)?;
    let mut own = Vec::new();
    for source in all.sources.iter().filter(|source| source.own) {
        for record in sources::read(source, &places.root, &places.corpora)? {
            let reading = record.reading.as_deref().unwrap_or_default();
            own.push(build::marks_of(reading, &record.text, reader)?);
        }
    }
    for set in &plan.existing {
        let first = before.len();
        let path = set.path(&places.root, &places.data);
        for (reading, surface) in build::existing(set, &path)? {
            before.push((
                build::marks_of(&reading, &surface, reader)?,
                format!("existing/{}", set.name),
            ));
        }
        let taught = own_in_training(&own, &before[first..]);
        if set.trains() && taught > 0 {
            problems.push(format!(
                "{}: {taught} sentences that were written for the sets are in this training data",
                set.name
            ));
        }
    }
    compared.push(before);
    let mut finished: Vec<(&str, Vec<Item>)> = Vec::new();
    for (set, file) in SETS {
        let bytes = paths::read(&folder.join(file))?;
        if manifest["sets"][set]["sha256"] != sha256::hex(&bytes) {
            problems.push(format!("{file} is not the one of the manifest"));
        }
        let items: Vec<Item> = json::parse(&bytes, file)?;
        if set != "regression" {
            problems.extend(alone(set, &items));
            // Made of others of the same set, and like them on purpose.
            let whole = items.iter().filter(|item| item.from.is_none());
            compared.push(
                whole
                    .map(|item| {
                        let marks = build::marks_of(&item.reading, &item.surface, reader)?;
                        Ok((marks, item.family.clone().unwrap_or_default()))
                    })
                    .collect::<Result<_>>()?,
            );
            finished.push((set, items));
        }
    }
    let words: HashSet<&str> = all
        .sources
        .iter()
        .filter(|source| sources::is_dictionary(source))
        .map(|source| source.id.as_str())
        .collect();
    let sentences: Vec<(&str, Vec<&Item>)> = finished
        .iter()
        .map(|(set, items)| {
            let whole = items
                .iter()
                .filter(|i| i.from.is_none() && !words.contains(i.source.as_str()));
            (*set, whole.collect())
        })
        .collect();
    let mut notes = Vec::new();
    for (set, same, near) in trained::shared(
        &plan.trained_on,
        &places.root,
        &places.data,
        plan.near,
        &sentences,
    )? {
        if same > 0 {
            problems.push(format!("{set}: {same} inputs are in the training text"));
        }
        notes.push(format!(
            "{set}: {near} inputs are nearly the same as a sentence of the training text"
        ));
    }
    let shared = overlap::shared_between(plan.near, &compared);
    let mut shared: Vec<_> = shared.into_iter().collect();
    shared.sort_unstable();
    problems.extend(
        shared
            .iter()
            .map(|(kind, count)| format!("{count} inputs share a {kind} with another set")),
    );
    Ok(Found { problems, notes })
}

/// How often the dictionary reads a sentence otherwise than people wrote it down, in
/// the corpora that have both. By the rules of `Reader::doubt`: what they leave out
/// and what is still wrong of the rest.
#[derive(Debug, Default, PartialEq)]
pub struct Readings {
    pub sentences: usize,
    pub left_out: usize,
    pub wrong: usize,
    /// Wrong without the rules, of all that could be read.
    pub wrong_without: usize,
    pub unread: usize,
}

pub fn readings<'a>(
    records: impl Iterator<Item = &'a Record>,
    reader: &mut Reader,
) -> Result<Readings> {
    let mut found = Readings::default();
    for record in records {
        let Some(given) = &record.reading else {
            continue;
        };
        let given = text::bare(&text::hiragana(&text::tidy(given)));
        let words = reader.words(&text::tidy(&record.text))?;
        found.sentences += 1;
        let doubtful = reader.doubt(&words).is_some();
        found.left_out += usize::from(doubtful);
        match reading::whole(&words) {
            None => found.unread += 1,
            Some(read) if text::bare(&read) != given => {
                found.wrong_without += 1;
                found.wrong += usize::from(!doubtful);
            }
            Some(_) => {}
        }
    }
    Ok(found)
}

/// What can be wrong with one set.
fn alone(set: &str, items: &[Item]) -> Vec<String> {
    let ids: HashSet<&str> = items.iter().map(|item| item.id.as_str()).collect();
    let typed = |c: char| {
        text::is_hiragana(c) || text::is_mark(c) || text::is_symbol(c) || c.is_ascii_alphanumeric()
    };
    let bad = |item: &&Item| {
        let category = item.category.as_deref().unwrap_or_default();
        !CATEGORIES.contains(&category)
            || item.family.as_deref().is_none_or(str::is_empty)
            || item.surface.is_empty()
            || !(1..=256).contains(&item.reading.chars().count())
            || !item.reading.chars().all(typed)
            || category != "mixed" && !item.reading.chars().all(text::is_hiragana)
    };
    let mut problems = Vec::new();
    let mut say = |count: usize, what: &str| {
        if count > 0 {
            problems.push(format!("{set}: {count} {what}"));
        }
    };
    say(items.len() - ids.len(), "ids are there twice");
    say(
        items.iter().filter(bad).count(),
        "inputs lack something or cannot be typed",
    );
    let lost = |item: &&Item| item.from.as_deref().is_some_and(|from| !ids.contains(from));
    say(
        items.iter().filter(lost).count(),
        "inputs are not beside what they are made of",
    );
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_sentences_in_training_data_are_noticed() {
        let marks = |sentence: &str, reading: &str| overlap::marks(sentence, reading, &[]);
        let own = [marks("書類を送ります", "しよるいをおくります")];
        let pool = |sentence, reading| [(marks(sentence, reading), String::new())];
        assert_eq!(own_in_training(&own, &pool("雨が降る", "あめがふる")), 0);
        assert_eq!(own_in_training(&own, &pool("書類を送ります", "")), 1);
        let kana = pool("しょるいを送ります", "しよるいをおくります");
        assert_eq!(own_in_training(&own, &kana), 1);
    }

    #[test]
    fn a_damaged_set_is_noticed() {
        let item = |id: &str, reading: &str| Item {
            id: id.into(),
            reading: reading.into(),
            surface: "雨".into(),
            family: Some("f".into()),
            category: Some("word".into()),
            ..Item::default()
        };
        assert!(alone("release", &[item("a", "あめ")]).is_empty());
        let lost = Item {
            from: Some("z".into()),
            ..item("c", "あめ")
        };
        let found = alone("release", &[item("a", "あめ"), item("a", "雨"), lost]);
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found.iter().all(|problem| !problem.contains('雨')));
    }
}
