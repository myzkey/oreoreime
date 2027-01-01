//! Well-known names of several words for the dictionary of the engine (#167,
//! docs/proper-nouns.md): people, works, facilities and organisations from Wikidata,
//! asked and checked as the name list is (`name_list`), in a pull of their own.
//!
//! Only the label and its reading go into the table, with the kind and a cost:
//! nothing else about a person. A name that the dictionary has already, or one whose
//! reading is short, is left out. Where the name list is at hand, how many of the
//! names are on its development part and on its check part is counted; the check is
//! not opened for it, its items are made again from the pages of the list.
use crate::{
    error::{refused, Error, Result},
    json,
    lexicon::Lexicon,
    name_list::{self, Entry, Page, KINDS},
    paths, today,
    value::Value,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use unicode_normalization::UnicodeNormalization;

pub const MANIFEST: &str = "Data/proper-nouns.json";
/// The pages as Wikidata answered; under build/ and not kept in Git.
pub const FOLDER: &str = "build/data/proper-nouns";
/// What the engine reads (`--proper-nouns`).
pub const OUTPUT: &str = "build/data/engine/proper-nouns/entries.tsv";
pub const FORMAT: &str = "# oreoreime-proper-nouns-1";

/// Asked at these sitelinks or more: fewer than the settings need, so that they can
/// be raised without asking again.
pub const FETCHED: [(&str, u32); 4] = [
    ("person", 10),
    ("work", 3),
    ("facility", 5),
    ("organisation", 3),
];

fn fetched(kind: &name_list::Kind) -> u32 {
    let found = FETCHED.iter().find(|(name, _)| *name == kind.name);
    found.map_or(u32::MAX, |(_, links)| *links)
}

/// Which names are taken, and at what cost.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// The fewest sitelinks of each kind.
    pub links: BTreeMap<String, u32>,
    /// The lexical cost of a name, before the engine raises it above the words of
    /// its reading.
    pub cost: f64,
    /// The fewest characters of a reading.
    pub shortest: usize,
}

impl Settings {
    fn check(&self) -> Result<()> {
        for (kind, least) in FETCHED {
            match self.links.get(kind) {
                Some(links) if *links >= least => {}
                _ => {
                    return refused(format!(
                        "{MANIFEST}: {kind} needs {least} sitelinks or more, as asked"
                    ))
                }
            }
        }
        if self.links.len() != FETCHED.len() {
            return refused(format!("{MANIFEST}: links of an unknown kind"));
        }
        if !(0.0..=100.0).contains(&self.cost) || !(1..=64).contains(&self.shortest) {
            return refused(format!("{MANIFEST}: cost or shortest out of range"));
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Made {
    pub file: String,
    pub sha256: String,
}

#[derive(Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Counts {
    /// Items that Wikidata gave, each once.
    pub items: usize,
    /// Kept by the rules of the name list.
    pub kept: usize,
    pub fewer_links: usize,
    pub short: usize,
    /// The dictionary has the label for the reading already.
    pub in_dictionary: usize,
    pub entries: usize,
    /// Of the entries, how many are on each part of the name list.
    pub on_development: Option<usize>,
    pub on_check: Option<usize>,
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u32,
    pub about: String,
    pub source: String,
    pub license: String,
    pub endpoint: String,
    pub agent: String,
    pub fetched: String,
    pub query: String,
    pub asked: BTreeMap<String, u32>,
    pub rules: Vec<String>,
    pub settings: Settings,
    pub pages: Vec<Page>,
    pub dictionary: Made,
    pub counts: BTreeMap<String, Counts>,
    pub entries: usize,
    pub output: Made,
}

const RULES: [&str; 6] = [
    "the classes, the order of the kinds and the rules of the label and the reading are those of the name list (Data/quality/name-list.json)",
    "fewer_links: the item has fewer sitelinks than settings.links gives its kind",
    "short: the reading has fewer characters than settings.shortest",
    "in_dictionary: the lexicon of the dictionary has the label for the reading already",
    "each line is the reading, the label (NFC), the kind and settings.cost; sorted by reading and label",
    "on_development and on_check count the entries whose reading and label are on that part of the name list, made again from its pages; the check part is not opened",
];

/// One line of the table.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub reading: String,
    pub surface: String,
    pub kind: &'static str,
}

/// Why a name kept by the name list's rules is not in the table, if it is not.
pub fn leave_out(
    entry: &Entry,
    settings: &Settings,
    known: &impl Fn(&str, &str) -> Result<bool>,
) -> Result<Option<&'static str>> {
    let least = settings.links.get(entry.kind).copied().unwrap_or(u32::MAX);
    if entry.links < i64::from(least) {
        return Ok(Some("fewer_links"));
    }
    if entry.reading.chars().count() < settings.shortest {
        return Ok(Some("short"));
    }
    let surface: String = entry.label.nfc().collect();
    if known(&entry.reading, &surface)? {
        return Ok(Some("in_dictionary"));
    }
    Ok(None)
}

pub fn table(lines: &[Line], cost: f64) -> String {
    let mut text = String::from(FORMAT);
    text.push('\n');
    for line in lines {
        text += &format!(
            "{}\t{}\t{}\t{cost}\n",
            line.reading, line.surface, line.kind
        );
    }
    text
}

/// What is asked for: from the pages of the manifest, or fetched anew, with its
/// settings or with those of a trial. A trial writes only its table, to `output`.
pub struct Wish {
    pub fetching: bool,
    /// Writes the manifest anew when the table is not the one it records.
    pub record: bool,
    pub trial: Option<Trial>,
}

pub struct Trial {
    pub person_links: Option<u32>,
    pub cost: Option<f64>,
    pub output: std::path::PathBuf,
}

/// What was chosen on the development part of the name list (docs/proper-nouns.md).
pub fn default_settings() -> Settings {
    let mut links: BTreeMap<String, u32> = FETCHED.iter().map(|(k, n)| ((*k).into(), *n)).collect();
    links.insert("person".into(), 20);
    Settings {
        links,
        cost: 16.0,
        shortest: 4,
    }
}

pub fn make(root: &Path, wish: Wish) -> Result<Value> {
    let folder = root.join(FOLDER);
    let manifest_path = root.join(MANIFEST);
    let known: Option<Manifest> = if manifest_path.is_file() {
        Some(json::read(&manifest_path)?)
    } else {
        None
    };
    let (pages, fetched_on) = if wish.fetching {
        (name_list::fetch_at(root, &folder, fetched)?, today::date())
    } else {
        let Some(known) = &known else {
            return refused(format!("{MANIFEST}: none yet; run with --fetch"));
        };
        (known.pages.clone(), known.fetched.clone())
    };
    let mut settings = known
        .as_ref()
        .map_or_else(default_settings, |k| k.settings.clone());
    if let Some(trial) = &wish.trial {
        if let Some(links) = trial.person_links {
            settings.links.insert("person".into(), links);
        }
        if let Some(cost) = trial.cost {
            settings.cost = cost;
        }
    }
    settings.check()?;
    let rows = name_list::stored_at(&folder, &pages, MANIFEST, fetched)?;
    let picked = name_list::pick(&rows);
    let profile: serde_json::Value = json::read(&root.join("Data/engine-profile.json"))?;
    let Some(dictionary) = profile["dictionary"].as_str() else {
        return refused("Data/engine-profile.json: no dictionary");
    };
    let dictionary = format!("{dictionary}/lexicon.sqlite3");
    let lexicon = Lexicon::open(&root.join(&dictionary))?;
    let known_word = |reading: &str, surface: &str| -> Result<bool> {
        Ok(lexicon.words(reading)?.contains_key(surface))
    };
    let mut counts: BTreeMap<String, Counts> = BTreeMap::new();
    for kind in &KINDS {
        let items = picked.items.get(kind.name).copied().unwrap_or_default();
        counts.insert(
            kind.name.into(),
            Counts {
                items,
                ..Counts::default()
            },
        );
    }
    let mut lines = Vec::new();
    for entry in &picked.kept {
        let count = counts.entry(entry.kind.into()).or_default();
        count.kept += 1;
        match leave_out(entry, &settings, &known_word)? {
            Some("fewer_links") => count.fewer_links += 1,
            Some("short") => count.short += 1,
            Some(_) => count.in_dictionary += 1,
            None => {
                count.entries += 1;
                lines.push(Line {
                    reading: entry.reading.clone(),
                    surface: entry.label.nfc().collect(),
                    kind: entry.kind,
                });
            }
        }
    }
    lines.sort_by(|a, b| (&a.reading, &a.surface).cmp(&(&b.reading, &b.surface)));
    lines.dedup_by(|a, b| a.reading == b.reading && a.surface == b.surface);
    // The name list, where it is.
    if root.join(name_list::MANIFEST).is_file() && root.join(name_list::FOLDER).is_dir() {
        let (development, check) = name_list::parts(root)?;
        let on = |part: &[Entry]| -> BTreeSet<(String, String, &'static str)> {
            let pair = |e: &Entry| (e.reading.clone(), e.label.nfc().collect(), e.kind);
            part.iter().map(pair).collect()
        };
        let (development, check) = (on(&development), on(&check));
        for count in counts.values_mut() {
            count.on_development = Some(0);
            count.on_check = Some(0);
        }
        for line in &lines {
            let key = (line.reading.clone(), line.surface.clone(), line.kind);
            let count = counts.entry(line.kind.into()).or_default();
            if development.contains(&key) {
                *count.on_development.get_or_insert(0) += 1;
            }
            if check.contains(&key) {
                *count.on_check.get_or_insert(0) += 1;
            }
        }
    }
    let text = table(&lines, settings.cost);
    let sha256 = oreoreime_core::sha256::hex(text.as_bytes());
    // The same pages, settings and dictionary make the same table, or the rules
    // changed. A table that is meant to change (other settings, another dictionary)
    // is recorded with --record.
    if let (None, Some(known)) = (&wish.trial, &known) {
        if !wish.fetching && !wish.record && known.output.sha256 != sha256 {
            return Err(Error::Refused(format!(
                "{OUTPUT}: SHA-256 {sha256}, not {} of {MANIFEST}; to record it, --record",
                known.output.sha256
            )));
        }
    }
    let output = match &wish.trial {
        Some(trial) => trial.output.clone(),
        None => root.join(OUTPUT),
    };
    paths::write(root, &output, text.as_bytes(), &[])?;
    let manifest = Manifest {
        version: 1,
        about: "Well-known names of several words that the engine adds to its dictionary (#167, docs/proper-nouns.md), made by `ime-quality-rs proper-noun-entries`. The table and the pages are under build/ and not kept in Git.".into(),
        source: "Wikidata, the labels in Japanese and P1814 (name in kana) of items; a pull of its own, not the name list".into(),
        license: "CC0 1.0: Wikidata's structured data is in the public domain, and needs no attribution".into(),
        endpoint: name_list::ENDPOINT.into(),
        agent: name_list::AGENT.into(),
        fetched: fetched_on,
        query: name_list::QUERY.into(),
        asked: FETCHED.iter().map(|(k, n)| ((*k).into(), *n)).collect(),
        rules: RULES.iter().map(|r| (*r).into()).collect(),
        settings,
        pages,
        dictionary: Made {
            sha256: crate::hash::file(&root.join(&dictionary))
                .map_err(crate::error::about(&root.join(&dictionary)))?,
            file: dictionary,
        },
        counts,
        entries: lines.len(),
        output: Made {
            file: OUTPUT.into(),
            sha256,
        },
    };
    let text = json::pretty(&manifest)?;
    if wish.trial.is_none() {
        paths::write(root, &manifest_path, text.as_bytes(), &[MANIFEST])?;
    }
    Value::parse(text.as_bytes()).map_err(Error::Refused)
}

pub fn describe(result: &Value) -> String {
    let count = |v: &Value| v.as_int().map_or("-".into(), |n| n.to_string());
    let mut lines = vec![format!(
        "fetched {}; kind: items, kept, fewer links, short, in the dictionary, entries (on development, on check)",
        result["fetched"].as_str().unwrap_or("-")
    )];
    for (kind, c) in result["counts"].pairs() {
        lines.push(format!(
            "  {kind:13} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} ({}, {})",
            count(&c["items"]),
            count(&c["kept"]),
            count(&c["fewer_links"]),
            count(&c["short"]),
            count(&c["in_dictionary"]),
            count(&c["entries"]),
            count(&c["on_development"]),
            count(&c["on_check"]),
        ));
    }
    lines.push(format!(
        "  {} entries, SHA-256 {}",
        count(&result["entries"]),
        result["output"]["sha256"].as_str().unwrap_or("-")
    ));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: &'static str, label: &str, reading: &str, links: i64) -> Entry {
        Entry {
            item: "Q1".into(),
            kind,
            label: label.into(),
            reading: reading.into(),
            links,
        }
    }

    #[test]
    fn names_are_left_out_by_links_length_and_the_dictionary() {
        let mut settings = default_settings();
        settings.links.insert("person".into(), 20);
        let known = |reading: &str, surface: &str| Ok(reading == "こうし" && surface == "孔子");
        let why = |e: Entry| leave_out(&e, &settings, &known).unwrap();
        assert_eq!(why(entry("person", "宮崎駿", "みやざきはやお", 80)), None);
        assert_eq!(
            why(entry("person", "宮崎駿", "みやざきはやお", 19)),
            Some("fewer_links")
        );
        assert_eq!(why(entry("person", "孔子", "こうし", 80)), Some("short"));
        settings.shortest = 2;
        let why = |e: Entry| leave_out(&e, &settings, &known).unwrap();
        assert_eq!(
            why(entry("person", "孔子", "こうし", 80)),
            Some("in_dictionary")
        );
        assert_eq!(why(entry("work", "鬼滅の刃", "きめつのやいば", 3)), None);
    }

    #[test]
    fn the_table_has_a_format_line_and_one_name_a_line() {
        let lines = [Line {
            reading: "みやざきはやお".into(),
            surface: "宮崎駿".into(),
            kind: "person",
        }];
        assert_eq!(
            table(&lines, 16.0),
            "# oreoreime-proper-nouns-1\nみやざきはやお\t宮崎駿\tperson\t16\n"
        );
        assert_eq!(FORMAT, "# oreoreime-proper-nouns-1");
    }

    #[test]
    fn settings_may_not_ask_for_fewer_links_than_were_fetched() {
        assert!(default_settings().check().is_ok());
        let mut settings = default_settings();
        settings.links.insert("person".into(), 5);
        assert!(settings.check().is_err());
        let mut settings = default_settings();
        settings.links.remove("work");
        assert!(settings.check().is_err());
        let mut settings = default_settings();
        settings.cost = -1.0;
        assert!(settings.check().is_err());
    }
}
