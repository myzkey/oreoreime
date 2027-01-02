//! Well-known names of several words for the dictionary of the engine (#167,
//! docs/proper-nouns.md): people, works, facilities, organisations and places from
//! Wikidata, asked and checked as the name list is (`name_list`), in a pull of their
//! own.
//!
//! Only the label and its reading go into the table, with the kind and a cost:
//! nothing else about a person. A name that the dictionary has already, or one whose
//! reading is short, is left out. One in ten of the items is held out, chosen by their
//! number alone (`held_out`): two tables are made, the one that ships, with them, and
//! one for evaluation only, without them; the names among them are the set on which
//! the evaluation table is measured without measuring its own names. Where the name
//! list is at hand, how many of the names are on its development part and on its check
//! part is counted, and the names of its check part are kept out of the held-out set;
//! the check is not opened for it, its items are made again from the pages of the list.
use crate::{
    dataset::ledger::{Ledger, Set},
    error::{refused, Error, Result},
    json,
    lexicon::Lexicon,
    name_list::{self, Entry, Kind, KindRecord, Page},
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
pub const VERSION: u32 = 2;
/// The pages as Wikidata answered; under build/ and not kept in Git.
pub const FOLDER: &str = "build/data/proper-nouns/v2";
/// What the engine reads (`--proper-nouns`): every name, the held-out ones too.
pub const OUTPUT: &str = "build/data/engine/proper-nouns/entries-v2.tsv";
/// The same without the held-out names: for measuring on them only, never shipped.
pub const EVALUATION: &str = "build/data/engine/proper-nouns/entries-v2-eval.tsv";
pub const FORMAT: &str = "# oreoreime-proper-nouns-1";
/// The names held out of the table, as a set that `proper-nouns` reads.
pub const HELD_OUT_SET: &str = "build/quality/proper-nouns/held-out.json";
/// The share of the items held out, and what is hashed with each item's number.
pub const HELD_OUT: f64 = 0.1;
pub const HELD_OUT_SEED: &str = "167-held-out";

/// Places: municipalities of Japan, old and new, the names of parts of towns and
/// of wider areas, and the names of mountains, rivers, lakes, islands, hot springs
/// and waterfalls. The threshold is that of the settings.
pub const PLACE: Kind = Kind {
    name: "place",
    threshold: 5,
    classes: &[
        ("Q50337", "prefecture of Japan"),
        ("Q860290", "province of Japan"),
        ("Q494721", "city of Japan"),
        ("Q1059478", "town of Japan"),
        ("Q4174776", "village of Japan"),
        ("Q137773", "ward of Japan"),
        ("Q5327704", "special ward of Tokyo"),
        ("Q1122846", "district of Japan"),
        ("Q18663566", "dissolved municipality of Japan"),
        ("Q424857", "ōaza"),
        ("Q5327369", "chōchō"),
        ("Q65948724", "neighborhood in Japan"),
        ("Q123705", "neighborhood"),
        ("Q486972", "human settlement"),
        ("Q11484330", "kōiki chimei"),
        ("Q8502", "mountain"),
        ("Q4022", "river"),
        ("Q23397", "lake"),
        ("Q23442", "island"),
        ("Q655311", "onsen"),
        ("Q34038", "waterfall"),
    ],
};

/// The kinds of the name list, in its order, and then places: an item of two kinds
/// is of the first.
pub const KINDS: [Kind; 5] = [
    name_list::KINDS[0],
    name_list::KINDS[1],
    name_list::KINDS[2],
    name_list::KINDS[3],
    PLACE,
];

/// Asked at these sitelinks or more: no more than the settings need, so that they
/// can be raised without asking again.
pub const FETCHED: [(&str, u32); 5] = [
    ("person", 10),
    ("work", 1),
    ("facility", 5),
    ("organisation", 3),
    ("place", 3),
];

fn fetched(kind: &Kind) -> u32 {
    let found = FETCHED.iter().find(|(name, _)| *name == kind.name);
    found.map_or(u32::MAX, |(_, links)| *links)
}

/// Whether an item is held out of the table: by SHA-256 of the seed and its number
/// alone, so the same item is held out in every pull.
pub fn held_out(item: &str) -> bool {
    let digest = oreoreime_core::sha256::hex(format!("{HELD_OUT_SEED}:{item}").as_bytes());
    let head = u64::from_str_radix(&digest[..16], 16).unwrap_or(u64::MAX);
    (head as f64) < HELD_OUT * 2f64.powi(64)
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

/// The set of the held-out names.
#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MadeSet {
    pub file: String,
    pub sha256: String,
    pub inputs: usize,
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HeldOut {
    pub share: f64,
    pub seed: String,
    /// None where the name list was not at hand: its check cannot be kept out.
    pub set: Option<MadeSet>,
}

#[derive(Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Counts {
    /// Items that Wikidata gave, each once.
    pub items: usize,
    /// Kept by the rules of the name list.
    pub kept: usize,
    pub fewer_links: usize,
    /// Well known enough, but held out of the evaluation table.
    pub held_out: usize,
    /// Of those, how many the shipped table has (not short, not in the dictionary).
    pub held_out_entries: usize,
    pub short: usize,
    /// The dictionary has the label for the reading already.
    pub in_dictionary: usize,
    /// Entries of the evaluation table; the shipped one has held_out_entries more.
    pub entries: usize,
    /// Of the entries of the shipped table, how many are on each part of the name list.
    pub on_development: Option<usize>,
    pub on_check: Option<usize>,
    /// Of the held-out names, how many are in the held-out set.
    pub measured: Option<usize>,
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
    pub kinds: BTreeMap<String, KindRecord>,
    pub asked: BTreeMap<String, u32>,
    pub rules: Vec<String>,
    pub settings: Settings,
    pub held_out: HeldOut,
    pub pages: Vec<Page>,
    pub dictionary: Made,
    pub counts: BTreeMap<String, Counts>,
    /// Lines of the shipped table.
    pub entries: usize,
    pub output: Made,
    pub evaluation: Evaluation,
}

/// The table without the held-out names.
#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Evaluation {
    pub file: String,
    pub sha256: String,
    pub entries: usize,
}

const RULES: [&str; 10] = [
    "the rules of the label and the reading are those of the name list (Data/quality/name-list.json); its kinds and classes are kept, and places come after them",
    "fewer_links: the item has fewer sitelinks than settings.links gives its kind",
    "held_out: the first 16 hex digits of SHA-256 of \"{seed}:{item}\", as a number, are below share times 2^64; such an item never enters the evaluation table (evaluation), whatever else holds; the shipped table (output) has it when the other rules let it in (held_out_entries)",
    "short: the reading has fewer characters than settings.shortest",
    "in_dictionary: the lexicon of the dictionary has the label for the reading already",
    "each line is the reading, the label (NFC), the kind and settings.cost; sorted by reading and label",
    "on_development and on_check count the entries of the shipped table whose reading and label are on that part of the name list, made again from its pages; the check part is not opened",
    "the held-out set has every held-out item with the sitelinks of its kind, short or in the dictionary or not, except those whose item, or reading and label, are on the check part of the name list; role development in dataset-uses.json",
    "measured counts the names of each kind in the held-out set",
    "the held-out set is measured with the evaluation table, which has none of its names; the shipped table has them",
];

/// One line of the table.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub reading: String,
    pub surface: String,
    pub kind: &'static str,
}

/// Why a name kept by the name list's rules is not in the table, if it is not: with
/// `holding` the evaluation table, without it the shipped one.
pub fn leave_out(
    entry: &Entry,
    settings: &Settings,
    known: &impl Fn(&str, &str) -> Result<bool>,
    holding: bool,
) -> Result<Option<&'static str>> {
    let least = settings.links.get(entry.kind).copied().unwrap_or(u32::MAX);
    if entry.links < i64::from(least) {
        return Ok(Some("fewer_links"));
    }
    if holding && held_out(&entry.item) {
        return Ok(Some("held_out"));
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
/// settings or with those of a trial. A trial writes only its tables, to `output`
/// and `evaluation`, and the set of `newly_held`; never the manifest.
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
    /// Where the evaluation table of the trial goes, if anywhere.
    pub evaluation: Option<std::path::PathBuf>,
    /// Where the held-out names go that the trial takes and the settings of the
    /// manifest do not (fewer sitelinks), as a set for development, if anywhere.
    pub newly_held: Option<std::path::PathBuf>,
}

/// Persons of 10 sitelinks or more, as the conditions decided before they were
/// measured let them (Data/quality/proper-noun-person-links-check.json); works, places
/// and the held-out share decided before anything was measured with them
/// (Data/quality/proper-noun-places-check.json).
pub fn default_settings() -> Settings {
    let mut links: BTreeMap<String, u32> = FETCHED.iter().map(|(k, n)| ((*k).into(), *n)).collect();
    links.insert("place".into(), 5);
    Settings {
        links,
        cost: 16.0,
        shortest: 4,
    }
}

/// The manifest of this version, if there is one.
fn known_manifest(path: &Path) -> Result<Option<Manifest>> {
    if !path.is_file() {
        return Ok(None);
    }
    let value: serde_json::Value = json::read(path)?;
    if value["version"].as_u64() != Some(u64::from(VERSION)) {
        return Ok(None);
    }
    Ok(Some(json::read(path)?))
}

pub fn make(root: &Path, wish: Wish) -> Result<Value> {
    let folder = root.join(FOLDER);
    let manifest_path = root.join(MANIFEST);
    let known = known_manifest(&manifest_path)?;
    let (pages, fetched_on) = if wish.fetching {
        let pages = name_list::fetch_at(root, &folder, &KINDS, fetched)?;
        (pages, today::date())
    } else {
        let Some(known) = &known else {
            return refused(format!(
                "{MANIFEST}: none of version {VERSION} yet; run with --fetch"
            ));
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
    let rows = name_list::stored_at(&folder, &pages, MANIFEST, &KINDS, fetched)?;
    let picked = name_list::pick_of(&KINDS, &rows);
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
    // The evaluation table, and the held-out names that the shipped one has besides.
    let mut evaluation = Vec::new();
    let mut besides = Vec::new();
    let mut withheld: Vec<&Entry> = Vec::new();
    let line = |entry: &Entry| Line {
        reading: entry.reading.clone(),
        surface: entry.label.nfc().collect(),
        kind: entry.kind,
    };
    for entry in &picked.kept {
        let count = counts.entry(entry.kind.into()).or_default();
        count.kept += 1;
        match leave_out(entry, &settings, &known_word, true)? {
            Some("fewer_links") => count.fewer_links += 1,
            Some("held_out") => {
                count.held_out += 1;
                withheld.push(entry);
                if leave_out(entry, &settings, &known_word, false)?.is_none() {
                    count.held_out_entries += 1;
                    besides.push(line(entry));
                }
            }
            Some("short") => count.short += 1,
            Some(_) => count.in_dictionary += 1,
            None => {
                count.entries += 1;
                evaluation.push(line(entry));
            }
        }
    }
    let sorted = |mut lines: Vec<Line>| {
        lines.sort_by(|a, b| (&a.reading, &a.surface).cmp(&(&b.reading, &b.surface)));
        lines.dedup_by(|a, b| a.reading == b.reading && a.surface == b.surface);
        lines
    };
    let evaluation = sorted(evaluation);
    let lines = sorted(evaluation.iter().cloned().chain(besides).collect());
    // The name list, where it is.
    let mut measured: Option<Vec<Entry>> = None;
    if root.join(name_list::MANIFEST).is_file() && root.join(name_list::FOLDER).is_dir() {
        let (development, check) = name_list::parts(root)?;
        let on = |part: &[Entry]| -> BTreeSet<(String, String)> {
            let pair = |e: &Entry| (e.reading.clone(), e.label.nfc().collect());
            part.iter().map(pair).collect()
        };
        let check_items: BTreeSet<&str> = check.iter().map(|e| e.item.as_str()).collect();
        let (development, check) = (on(&development), on(&check));
        for count in counts.values_mut() {
            count.on_development = Some(0);
            count.on_check = Some(0);
            count.measured = Some(0);
        }
        for line in &lines {
            let key = (line.reading.clone(), line.surface.clone());
            let count = counts.entry(line.kind.into()).or_default();
            if development.contains(&key) {
                *count.on_development.get_or_insert(0) += 1;
            }
            if check.contains(&key) {
                *count.on_check.get_or_insert(0) += 1;
            }
        }
        let mut kept_out = Vec::new();
        for entry in withheld {
            let key = (entry.reading.clone(), entry.label.nfc().collect::<String>());
            if check_items.contains(entry.item.as_str()) || check.contains(&key) {
                continue;
            }
            let count = counts.entry(entry.kind.into()).or_default();
            *count.measured.get_or_insert(0) += 1;
            kept_out.push(entry.clone());
        }
        measured = Some(kept_out);
    }
    let text = table(&lines, settings.cost);
    let sha256 = oreoreime_core::sha256::hex(text.as_bytes());
    let evaluation_text = table(&evaluation, settings.cost);
    let evaluation_sha256 = oreoreime_core::sha256::hex(evaluation_text.as_bytes());
    // The same pages, settings and dictionary make the same tables, or the rules
    // changed. Tables that are meant to change (other settings, another dictionary)
    // are recorded with --record.
    if let (None, Some(known)) = (&wish.trial, &known) {
        if !wish.fetching && !wish.record {
            for (file, made, wanted) in [
                (OUTPUT, &sha256, &known.output.sha256),
                (EVALUATION, &evaluation_sha256, &known.evaluation.sha256),
            ] {
                if made != wanted {
                    return Err(Error::Refused(format!(
                        "{file}: SHA-256 {made}, not {wanted} of {MANIFEST}; to record it, --record"
                    )));
                }
            }
        }
    }
    let output = match &wish.trial {
        Some(trial) => trial.output.clone(),
        None => root.join(OUTPUT),
    };
    paths::write(root, &output, text.as_bytes(), &[])?;
    if let Some(trial) = &wish.trial {
        let mut manifest = object_of_trial(&counts, lines.len(), &sha256);
        if let Some(place) = &trial.evaluation {
            paths::write(root, place, evaluation_text.as_bytes(), &[])?;
            manifest.set(
                "evaluation",
                crate::object! {
                    "entries": evaluation.len(),
                    "sha256": evaluation_sha256.as_str(),
                },
            );
        }
        if let Some(place) = &trial.newly_held {
            let Some(entries) = &measured else {
                return refused(format!(
                    "{}: the name list is not at hand, so its check cannot be kept out",
                    name_list::MANIFEST
                ));
            };
            let before = known
                .as_ref()
                .map_or_else(default_settings, |k| k.settings.clone());
            let newly: Vec<Entry> = entries
                .iter()
                .filter(|e| {
                    let least = before.links.get(e.kind).copied().unwrap_or(u32::MAX);
                    e.links < i64::from(least)
                })
                .cloned()
                .collect();
            let made = write_set_at(root, place, &newly)?;
            manifest.set(
                "newly_held",
                crate::object! {
                    "file": made.file.as_str(),
                    "inputs": made.inputs,
                    "sha256": made.sha256.as_str(),
                },
            );
        }
        return Ok(manifest);
    }
    paths::write(
        root,
        &root.join(EVALUATION),
        evaluation_text.as_bytes(),
        &[],
    )?;
    let set = match &measured {
        Some(entries) => Some(write_set(root, entries)?),
        None => None,
    };
    let manifest = Manifest {
        version: VERSION,
        about: "Well-known names of several words that the engine adds to its dictionary (#167, docs/proper-nouns.md), made by `ime-quality-rs proper-noun-entries`. The table, the held-out set and the pages are under build/ and not kept in Git.".into(),
        source: "Wikidata, the labels in Japanese and P1814 (name in kana) of items; a pull of its own, not the name list".into(),
        license: "CC0 1.0: Wikidata's structured data is in the public domain, and needs no attribution".into(),
        endpoint: name_list::ENDPOINT.into(),
        agent: name_list::AGENT.into(),
        fetched: fetched_on,
        query: name_list::QUERY.into(),
        kinds: KINDS
            .iter()
            .map(|k| {
                let classes = k.classes.iter().map(|(c, l)| ((*c).into(), (*l).into()));
                let record = KindRecord {
                    threshold: fetched(k),
                    classes: classes.collect(),
                };
                (k.name.into(), record)
            })
            .collect(),
        asked: FETCHED.iter().map(|(k, n)| ((*k).into(), *n)).collect(),
        rules: RULES.iter().map(|r| (*r).into()).collect(),
        settings,
        held_out: HeldOut {
            share: HELD_OUT,
            seed: HELD_OUT_SEED.into(),
            set,
        },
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
        evaluation: Evaluation {
            file: EVALUATION.into(),
            sha256: evaluation_sha256,
            entries: evaluation.len(),
        },
    };
    let text = json::pretty(&manifest)?;
    paths::write(root, &manifest_path, text.as_bytes(), &[MANIFEST])?;
    Value::parse(text.as_bytes()).map_err(Error::Refused)
}

/// A reading and a label.
pub type Pair = (String, String);

/// Everything that the pull of the table could put into a table, at any setting its
/// pages allow: every item of its pages, and the reading and label of every name kept
/// from them, with those of the shipped table as Data/proper-nouns.json records it.
/// For keeping a set of names that no table has (`new_names`).
pub fn pulled(root: &Path) -> Result<(BTreeSet<String>, BTreeSet<Pair>)> {
    let Some(known) = known_manifest(&root.join(MANIFEST))? else {
        return refused(format!("{MANIFEST}: none of version {VERSION}"));
    };
    let rows = name_list::stored_at(&root.join(FOLDER), &known.pages, MANIFEST, &KINDS, fetched)?;
    let items = rows
        .iter()
        .flat_map(|(_, rows)| rows.iter().map(|row| row.0.clone()))
        .collect();
    let mut pairs: BTreeSet<(String, String)> = name_list::pick_of(&KINDS, &rows)
        .kept
        .iter()
        .map(|e| (e.reading.clone(), e.label.nfc().collect()))
        .collect();
    let shipped = root.join(OUTPUT);
    let bytes = paths::read(&shipped)?;
    let digest = oreoreime_core::sha256::hex(&bytes);
    if digest != known.output.sha256 {
        return refused(format!(
            "{OUTPUT}: SHA-256 {digest}, not {} of {MANIFEST}",
            known.output.sha256
        ));
    }
    let text =
        String::from_utf8(bytes).map_err(|_| Error::Refused(format!("{OUTPUT}: not UTF-8")))?;
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let mut fields = line.split('\t');
        if let (Some(reading), Some(surface)) = (fields.next(), fields.next()) {
            pairs.insert((reading.to_owned(), surface.nfc().collect()));
        }
    }
    Ok((items, pairs))
}

/// What a trial reports: its counts and its table, no manifest.
fn object_of_trial(counts: &BTreeMap<String, Counts>, entries: usize, sha256: &str) -> Value {
    let text = serde_json::json!({
        "fetched": "trial",
        "counts": counts,
        "entries": entries,
        "output": {"sha256": sha256},
    });
    Value::parse(text.to_string().as_bytes()).unwrap_or_else(|_| Value::map())
}

/// Writes the held-out set and puts it into the ledger as a set for development.
fn write_set(root: &Path, entries: &[Entry]) -> Result<MadeSet> {
    write_set_at(root, &root.join(HELD_OUT_SET), entries)
}

/// Writes a set of names to `place`, which is under build/quality, and puts it into
/// the ledger as a set for development, by its path below build/quality.
fn write_set_at(root: &Path, place: &Path, entries: &[Entry]) -> Result<MadeSet> {
    let quality = root.join("build/quality");
    let Some(name) = place
        .strip_prefix(&quality)
        .ok()
        .and_then(|p| p.to_str())
        .map(str::to_owned)
    else {
        return refused(format!(
            "{}: a set goes under build/quality",
            place.display()
        ));
    };
    let text = name_list::set_text(entries);
    let sha256 = oreoreime_core::sha256::hex(text.as_bytes());
    paths::write(root, place, text.as_bytes(), &[])?;
    let mut ledger = Ledger::read(root)?;
    ledger.replace_unused(&name);
    ledger.add(
        sha256.clone(),
        Set {
            name: name.clone(),
            role: "development".into(),
            inputs: entries.len(),
            made: today::date(),
            moved: None,
        },
    )?;
    ledger.write(root)?;
    Ok(MadeSet {
        file: format!("build/quality/{name}"),
        sha256,
        inputs: entries.len(),
    })
}

pub fn describe(result: &Value) -> String {
    let count = |v: &Value| v.as_int().map_or("-".into(), |n| n.to_string());
    let mut lines = vec![format!(
        "fetched {}; kind: items, kept, fewer links, held out, short, in the dictionary, entries (on development, on check), measured, held-out entries",
        result["fetched"].as_str().unwrap_or("-")
    )];
    for (kind, c) in result["counts"].pairs() {
        lines.push(format!(
            "  {kind:13} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} ({}, {}) {} {}",
            count(&c["items"]),
            count(&c["kept"]),
            count(&c["fewer_links"]),
            count(&c["held_out"]),
            count(&c["short"]),
            count(&c["in_dictionary"]),
            count(&c["entries"]),
            count(&c["on_development"]),
            count(&c["on_check"]),
            count(&c["measured"]),
            count(&c["held_out_entries"]),
        ));
    }
    lines.push(format!(
        "  {} entries, SHA-256 {}",
        count(&result["entries"]),
        result["output"]["sha256"].as_str().unwrap_or("-")
    ));
    if let Some(sha256) = result["evaluation"]["sha256"].as_str() {
        lines.push(format!(
            "  evaluation: {} entries, SHA-256 {sha256}",
            count(&result["evaluation"]["entries"])
        ));
    }
    let set = &result["held_out"]["set"];
    if let Some(file) = set["file"].as_str() {
        lines.push(format!(
            "  held out: {file} ({} names, SHA-256 {})",
            count(&set["inputs"]),
            set["sha256"].as_str().unwrap_or("-")
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: &'static str, item: &str, label: &str, reading: &str, links: i64) -> Entry {
        Entry {
            item: item.into(),
            kind,
            label: label.into(),
            reading: reading.into(),
            links,
        }
    }

    /// An item that is not held out, and one that is.
    fn items() -> (String, String) {
        let number = |held: bool| {
            (1..)
                .map(|n| format!("Q{n}"))
                .find(|q| held_out(q) == held)
                .unwrap()
        };
        (number(false), number(true))
    }

    #[test]
    fn names_are_left_out_by_links_holding_out_length_and_the_dictionary() {
        let settings = default_settings();
        let (kept, held) = items();
        let known = |reading: &str, surface: &str| Ok(reading == "こうし" && surface == "孔子");
        let why = |e: Entry| leave_out(&e, &settings, &known, true).unwrap();
        assert_eq!(
            why(entry("person", &kept, "宮崎駿", "みやざきはやお", 80)),
            None
        );
        assert_eq!(
            why(entry("person", &kept, "宮崎駿", "みやざきはやお", 9)),
            Some("fewer_links")
        );
        assert_eq!(
            why(entry("person", &held, "宮崎駿", "みやざきはやお", 80)),
            Some("held_out")
        );
        // The shipped table has it, as if it were not held out.
        let shipped = |e: Entry| leave_out(&e, &settings, &known, false).unwrap();
        assert_eq!(
            shipped(entry("person", &held, "宮崎駿", "みやざきはやお", 80)),
            None
        );
        assert_eq!(
            shipped(entry("person", &held, "孔子", "こうし", 80)),
            Some("short")
        );
        assert_eq!(
            why(entry("person", &kept, "孔子", "こうし", 80)),
            Some("short")
        );
        let mut short = default_settings();
        short.shortest = 2;
        let why = |e: Entry| leave_out(&e, &short, &known, true).unwrap();
        assert_eq!(
            why(entry("person", &kept, "孔子", "こうし", 80)),
            Some("in_dictionary")
        );
        assert_eq!(
            why(entry("work", &kept, "鬼滅の刃", "きめつのやいば", 1)),
            None
        );
        assert_eq!(
            why(entry("place", &kept, "稚内市", "わっかないし", 4)),
            Some("fewer_links")
        );
        assert_eq!(
            why(entry("place", &kept, "稚内市", "わっかないし", 5)),
            None
        );
    }

    #[test]
    fn about_one_in_ten_items_is_held_out_always_the_same() {
        let held = (1..=20_000).filter(|n| held_out(&format!("Q{n}"))).count();
        assert!((1_800..=2_200).contains(&held), "{held}");
        assert_eq!(held_out("Q55400"), held_out("Q55400"));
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
    fn places_come_after_the_kinds_of_the_name_list() {
        let names: Vec<&str> = KINDS.iter().map(|k| k.name).collect();
        assert_eq!(
            names,
            ["person", "work", "facility", "organisation", "place"]
        );
        assert_eq!(FETCHED.len(), KINDS.len());
        for (kind, (name, _)) in KINDS.iter().zip(FETCHED) {
            assert_eq!(kind.name, name);
        }
    }

    #[test]
    fn settings_may_not_ask_for_fewer_links_than_were_fetched() {
        assert!(default_settings().check().is_ok());
        let mut settings = default_settings();
        settings.links.insert("person".into(), 5);
        assert!(settings.check().is_err());
        let mut settings = default_settings();
        settings.links.insert("place".into(), 2);
        assert!(settings.check().is_err());
        let mut settings = default_settings();
        settings.links.remove("work");
        assert!(settings.check().is_err());
        let mut settings = default_settings();
        settings.cost = -1.0;
        assert!(settings.check().is_err());
    }
}
