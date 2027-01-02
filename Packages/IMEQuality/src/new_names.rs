//! Names that no table has (#167, docs/proper-nouns.md): people, works, facilities,
//! organisations and places from Wikidata, asked and checked as the name list is
//! (`name_list`), but only below the sitelinks at which the table of the engine takes
//! a name, and never one that the pull of the table has (`proper_noun_entries`), at
//! any setting its pages allow: so people of 10 sitelinks or more, whom a wider table
//! would take, are not on it either. Nothing of the name list, of the names held out
//! of the table, or of the sets for development, regression or training is on it.
//!
//! Split into a part for development and a closed part that is looked at once, to
//! measure how well the engine converts names that it was never given. Only the
//! label, the reading, the item and its number of sitelinks are kept: nothing else
//! about a person. Wikidata's data is CC0.
use crate::{
    dataset::ledger::{Ledger, Set},
    error::{refused, Error, Result},
    json,
    name_list::{self, Entry, Kind, Row},
    paths, proper_noun_entries, today,
    value::Value,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::Path,
    time::Duration,
};
use unicode_normalization::UnicodeNormalization;

pub const MANIFEST: &str = "Data/quality/new-names.json";
pub const FOLDER: &str = "build/quality/new-names";
/// What is hashed with each item to draw and split, apart from the other sets.
pub const SEED: &str = "167-new-names";
/// The most names of one kind on the set; the rest are not used.
pub const CAP: usize = 1000;
/// The share of each kind for development; the rest is closed and used once.
pub const DEVELOPMENT: f64 = 0.6;
/// No upper bound.
const NONE_ABOVE: u32 = 1_000_000;

pub const QUERY: &str = "SELECT ?item ?label ?kana ?links WHERE {
  ?item wdt:P31 wd:{class}; wdt:P1814 ?kana; wikibase:sitelinks ?links; rdfs:label ?label.
  FILTER(LANG(?label) = \"ja\")
  FILTER(?links >= {least} && ?links < {below})
}
ORDER BY ?item ?kana
LIMIT {limit} OFFSET {offset}";

/// Works of classes that the table does not ask for. Wikidata has few works with a
/// reading in kana, and the table has nearly all of those of its own classes.
const OTHER_WORKS: [(&str, &str); 14] = [
    ("Q1555508", "radio program"),
    ("Q18219090", "woodcut print"),
    ("Q19960510", "series of prints"),
    ("Q3305213", "painting"),
    ("Q277759", "book series"),
    ("Q24856", "film series"),
    ("Q220898", "original video animation"),
    ("Q1259759", "miniseries"),
    ("Q24862", "short film"),
    ("Q838795", "comic strip"),
    ("Q1667921", "novel series"),
    ("Q7725310", "series of creative works"),
    ("Q202866", "animated film"),
    ("Q21191270", "television series episode"),
];

/// One pull: the items of a kind's classes with at least `least` sitelinks and fewer
/// than `below`.
#[derive(Clone, Copy)]
pub struct Pull {
    pub kind: &'static str,
    pub classes: &'static [(&'static str, &'static str)],
    pub least: u32,
    pub below: u32,
}

/// Below the table (Data/proper-nouns.json: person 20, and 10 for a wider table, work
/// 1, facility 5, organisation 3, place 5). People start at 5 sitelinks: names that
/// are still known, the nearest below what a table would take.
pub const PULLS: [Pull; 6] = [
    Pull {
        kind: "person",
        classes: proper_noun_entries::KINDS[0].classes,
        least: 5,
        below: 10,
    },
    Pull {
        kind: "work",
        classes: proper_noun_entries::KINDS[1].classes,
        least: 0,
        below: 1,
    },
    Pull {
        kind: "work",
        classes: &OTHER_WORKS,
        least: 0,
        below: NONE_ABOVE,
    },
    Pull {
        kind: "facility",
        classes: proper_noun_entries::KINDS[2].classes,
        least: 1,
        below: 5,
    },
    Pull {
        kind: "organisation",
        classes: proper_noun_entries::KINDS[3].classes,
        least: 1,
        below: 3,
    },
    Pull {
        kind: "place",
        classes: proper_noun_entries::KINDS[4].classes,
        least: 1,
        below: 5,
    },
];

/// The kinds in the order of the table: an item of two kinds is of the first. Only
/// their names count here.
const KINDS: [Kind; 5] = proper_noun_entries::KINDS;

const RULES: [&str; 11] = [
    "the rules of the label and the reading are those of the name list (Data/quality/name-list.json); an item of two kinds is of the first of person, work, facility, organisation, place",
    "pulls: each kind's classes at least sitelinks and below: fewer than the table takes (person 20, and 10 for a wider table; work 1; facility 5; organisation 3; place 5); works also of classes that the table does not ask for",
    "table: the item is on a page of the pull of the table (Data/proper-nouns.json), at whatever sitelinks, or its reading and label are those of a name kept from those pages or of a line of the shipped table",
    "name-list: the item, or its reading and label, is on a part of the name list, made again from its pages; the check part is not opened",
    "held-out: the item, or its reading and label, is in the set of the names held out of the table (build/quality/proper-nouns/held-out.json)",
    "sets: the label is found in a sentence or word of a set for development, regression or training (sets); sets that are closed are not opened",
    "the checks are in this order, and an item is counted once, at the first",
    "what is left of each kind is sorted by SHA-256 of \"{seed}:{item}\"; the first cap are the set, the rest are not used",
    "of those, the first development share (rounded) are for development, the others are closed: role release in dataset-uses.json, used once",
    "both parts are sorted by kind and item, and written as the name list writes its parts",
    "a closed part that was opened already is not made again",
];

/// The sets whose sentences and words no name may be in: for development, for
/// regression and for training. Each with its form: objects with a surface, pairs of
/// reading and surface, or Tatoeba's lines.
const SETS: [(&str, &str); 6] = [
    ("build/quality/datasets/development.json", "objects"),
    ("build/quality/datasets/regression.json", "objects"),
    ("build/quality/sentences/development.json", "pairs"),
    (
        "build/quality/validity-next-datasets/development.json",
        "objects",
    ),
    ("build/data/local-costs/training.json", "pairs"),
    ("build/quality/datasets-input/tatoeba.tsv", "tatoeba"),
];

pub fn query(class: &str, least: u32, below: u32, offset: usize) -> String {
    QUERY
        .replace("{class}", class)
        .replace("{least}", &least.to_string())
        .replace("{below}", &below.to_string())
        .replace("{limit}", &name_list::PAGE.to_string())
        .replace("{offset}", &offset.to_string())
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub kind: String,
    pub class: String,
    pub least: u32,
    pub below: u32,
    pub offset: usize,
    pub rows: usize,
    pub sha256: String,
}

impl Page {
    pub fn file(&self) -> String {
        format!(
            "raw/{}-{}-{}-{}-{}.json",
            self.kind, self.class, self.least, self.below, self.offset
        )
    }
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PullRecord {
    pub kind: String,
    pub least: u32,
    pub below: u32,
    pub classes: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Made {
    pub file: String,
    pub sha256: String,
    pub inputs: usize,
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SetRecord {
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
    /// Of those, left out because a table, list or set has them.
    pub table: usize,
    pub name_list: usize,
    pub held_out: usize,
    pub sets: usize,
    /// What was left; the first `cap` are the set.
    pub left: usize,
    pub development: usize,
    pub closed: usize,
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u32,
    pub about: String,
    pub purpose: String,
    pub source: String,
    pub license: String,
    pub endpoint: String,
    pub agent: String,
    pub fetched: String,
    pub query: String,
    pub pulls: Vec<PullRecord>,
    pub rules: Vec<String>,
    pub seed: String,
    pub cap: usize,
    pub development: f64,
    pub pages: Vec<Page>,
    /// What the names are kept apart from, with the SHA-256 each had.
    pub table: SetRecord,
    pub sets: Vec<SetRecord>,
    pub dropped: BTreeMap<String, BTreeMap<String, usize>>,
    pub counts: BTreeMap<String, Counts>,
    pub files: BTreeMap<String, Made>,
}

const ABOUT: &str = "Names that no table of the engine has, from Wikidata, for #167 (docs/proper-nouns.md), made by `ime-quality-rs new-names`. The set is under build/ and not kept in Git; its closed part is a release holdout in dataset-uses.json, looked at once.";
const PURPOSE: &str = "decided 2027-01-02, before anything was measured on it: the closed part is used once, to measure how well the engine converts names that are not in its table (the second condition of #167 being done); the development part is for looking at errors and trying things";

/// Fetches every page anew into `folder`/raw.
fn fetch(root: &Path, folder: &Path) -> Result<Vec<Page>> {
    let mut pages = Vec::new();
    for pull in &PULLS {
        for (class, _) in pull.classes {
            let mut offset = 0;
            loop {
                let bytes = name_list::ask(&query(class, pull.least, pull.below, offset))?;
                let count = name_list::rows(&bytes)?.len();
                let page = Page {
                    kind: pull.kind.into(),
                    class: (*class).into(),
                    least: pull.least,
                    below: pull.below,
                    offset,
                    rows: count,
                    sha256: oreoreime_core::sha256::hex(&bytes),
                };
                paths::write(root, &folder.join(page.file()), &bytes, &[])?;
                eprintln!(
                    "{} {} {}..{} +{}: {} rows",
                    pull.kind, class, pull.least, pull.below, offset, count
                );
                pages.push(page);
                // Politely, one query after the other.
                std::thread::sleep(Duration::from_secs(2));
                if count < name_list::PAGE {
                    break;
                }
                offset += name_list::PAGE;
            }
        }
    }
    Ok(pages)
}

/// The pages as fetched, each with the SHA-256 the manifest has, and asked as this
/// version asks.
fn stored(folder: &Path, pages: &[Page]) -> Result<Vec<(&'static str, Vec<Row>)>> {
    let mut found = Vec::new();
    for page in pages {
        let pull = PULLS.iter().find(|p| {
            p.kind == page.kind
                && p.least == page.least
                && p.below == page.below
                && p.classes.iter().any(|(c, _)| *c == page.class)
        });
        let Some(pull) = pull else {
            return refused(format!(
                "{MANIFEST}: {} {} at {}..{} is not asked by this version; fetch again",
                page.kind, page.class, page.least, page.below
            ));
        };
        let path = folder.join(page.file());
        let bytes = paths::read(&path)?;
        let digest = oreoreime_core::sha256::hex(&bytes);
        if digest != page.sha256 {
            return refused(format!(
                "{}: SHA-256 {digest}, not {} of {MANIFEST}",
                path.display(),
                page.sha256
            ));
        }
        found.push((pull.kind, name_list::rows(&bytes)?));
    }
    // In the order of the kinds, so that an item of two kinds is of the first.
    let rank = |kind: &str| KINDS.iter().position(|k| k.name == kind).unwrap_or(0);
    found.sort_by_key(|(kind, _)| rank(kind));
    Ok(found)
}

/// The sentences and words of a set, as text.
fn texts(bytes: &[u8], form: &str, name: &str) -> Result<Vec<String>> {
    if form == "tatoeba" {
        let text =
            std::str::from_utf8(bytes).map_err(|_| Error::Refused(format!("{name}: not UTF-8")))?;
        return Ok(text
            .lines()
            .filter_map(|line| line.split('\t').nth(2).map(str::to_owned))
            .collect());
    }
    let value: serde_json::Value = json::parse(bytes, name)?;
    let Some(list) = value.as_array() else {
        return refused(format!("{name}: not a list"));
    };
    let mut found = Vec::new();
    for one in list {
        let text = match form {
            "objects" => one["surface"].as_str(),
            _ => one[1].as_str(),
        };
        match text {
            Some(text) => found.push(text.to_owned()),
            None => return refused(format!("{name}: an item without its text")),
        }
    }
    Ok(found)
}

/// Which of `labels` are found in any of `texts`.
pub fn found_in(labels: &BTreeSet<String>, texts: &[String]) -> BTreeSet<String> {
    let lengths: BTreeSet<usize> = labels.iter().map(|l| l.chars().count()).collect();
    let wanted: HashSet<&str> = labels.iter().map(String::as_str).collect();
    let mut found = BTreeSet::new();
    for text in texts {
        let text: String = text.nfc().collect();
        let starts: Vec<usize> = text
            .char_indices()
            .map(|(at, _)| at)
            .chain([text.len()])
            .collect();
        for (n, &at) in starts.iter().enumerate() {
            for &length in &lengths {
                let Some(&end) = starts.get(n + length) else {
                    break;
                };
                let piece = &text[at..end];
                if wanted.contains(piece) {
                    found.insert(piece.to_owned());
                }
            }
        }
    }
    found
}

/// Each kind on its own: sorted by SHA-256 of the seed and the item, the first `cap`
/// taken, and of those the first share for development. Both parts sorted by kind
/// and item.
pub fn draw(left: &[Entry], seed: &str, cap: usize) -> (Vec<Entry>, Vec<Entry>) {
    let (mut development, mut closed) = (Vec::new(), Vec::new());
    for kind in &KINDS {
        let mut of_kind: Vec<&Entry> = left.iter().filter(|e| e.kind == kind.name).collect();
        of_kind
            .sort_by_key(|e| oreoreime_core::sha256::hex(format!("{seed}:{}", e.item).as_bytes()));
        of_kind.truncate(cap);
        let cut = (of_kind.len() as f64 * DEVELOPMENT).round() as usize;
        let (a, b) = of_kind.split_at(cut);
        development.extend(a.iter().map(|e| (*e).clone()));
        closed.extend(b.iter().map(|e| (*e).clone()));
    }
    let number = |item: &str| item.trim_start_matches('Q').parse::<u64>().unwrap_or(0);
    for part in [&mut development, &mut closed] {
        part.sort_by_key(|e| {
            let rank = KINDS.iter().position(|k| k.name == e.kind).unwrap_or(0);
            (rank, number(&e.item))
        });
    }
    (development, closed)
}

fn pair(entry: &Entry) -> (String, String) {
    (entry.reading.clone(), entry.label.nfc().collect())
}

/// Makes the set: fetched anew with `fetch`, otherwise from the pages of the
/// manifest. Writes both parts, the manifest, and the parts into the ledger, the
/// closed one as a release holdout that nobody has opened.
pub fn make(root: &Path, fetching: bool) -> Result<Value> {
    let folder = root.join(FOLDER);
    let manifest_path = root.join(MANIFEST);
    let (pages, fetched) = if fetching {
        (fetch(root, &folder)?, today::date())
    } else {
        if !manifest_path.is_file() {
            return refused(format!("{MANIFEST}: none yet; run with --fetch"));
        }
        let known: Manifest = json::read(&manifest_path)?;
        (known.pages, known.fetched)
    };
    let picked = name_list::pick_of(&KINDS, &stored(&folder, &pages)?);
    // What the names are kept apart from.
    let (table_items, table_pairs) = proper_noun_entries::pulled(root)?;
    let table_record = SetRecord {
        file: proper_noun_entries::OUTPUT.into(),
        sha256: crate::hash::file(&root.join(proper_noun_entries::OUTPUT))
            .map_err(crate::error::about(&root.join(proper_noun_entries::OUTPUT)))?,
    };
    let (list_development, list_check) = name_list::parts(root)?;
    let list: Vec<&Entry> = list_development.iter().chain(&list_check).collect();
    let list_items: BTreeSet<&str> = list.iter().map(|e| e.item.as_str()).collect();
    let list_pairs: BTreeSet<(String, String)> = list.iter().map(|e| pair(e)).collect();
    let held_path = paths::readable(root, &root.join(proper_noun_entries::HELD_OUT_SET))?;
    let held: serde_json::Value = json::read(&held_path)?;
    let (mut held_items, mut held_pairs) = (BTreeSet::new(), BTreeSet::new());
    for one in held.as_array().into_iter().flatten() {
        let (Some(id), Some(reading), Some(surface)) = (
            one["id"].as_str(),
            one["reading"].as_str(),
            one["surface"].as_str(),
        ) else {
            return refused(format!(
                "{}: an item without id, reading or surface",
                proper_noun_entries::HELD_OUT_SET
            ));
        };
        held_items.insert(id.trim_start_matches("wikidata/").to_owned());
        held_pairs.insert((reading.to_owned(), surface.nfc().collect::<String>()));
    }
    let mut set_records = vec![SetRecord {
        file: proper_noun_entries::HELD_OUT_SET.into(),
        sha256: crate::hash::file(&held_path).map_err(crate::error::about(&held_path))?,
    }];
    let labels: BTreeSet<String> = picked
        .kept
        .iter()
        .map(|e| e.label.nfc().collect())
        .collect();
    let mut in_sets: BTreeSet<String> = BTreeSet::new();
    for (file, form) in SETS {
        // A set that the ledger keeps closed is refused here, never opened.
        let place = paths::readable(root, &root.join(file))?;
        let bytes = paths::read(&place)?;
        in_sets.extend(found_in(&labels, &texts(&bytes, form, file)?));
        set_records.push(SetRecord {
            file: file.into(),
            sha256: oreoreime_core::sha256::hex(&bytes),
        });
    }
    let mut counts: BTreeMap<String, Counts> = BTreeMap::new();
    for kind in &KINDS {
        counts.insert(
            kind.name.into(),
            Counts {
                items: picked.items.get(kind.name).copied().unwrap_or_default(),
                ..Counts::default()
            },
        );
    }
    let mut left = Vec::new();
    for entry in &picked.kept {
        let count = counts.entry(entry.kind.into()).or_default();
        count.kept += 1;
        let key = pair(entry);
        let item = entry.item.as_str();
        if table_items.contains(item) || table_pairs.contains(&key) {
            count.table += 1;
        } else if list_items.contains(item) || list_pairs.contains(&key) {
            count.name_list += 1;
        } else if held_items.contains(item) || held_pairs.contains(&key) {
            count.held_out += 1;
        } else if in_sets.contains(&key.1) {
            count.sets += 1;
        } else {
            count.left += 1;
            left.push(entry.clone());
        }
    }
    let (development, closed) = draw(&left, SEED, CAP);
    let mut files = BTreeMap::new();
    let mut ledger = Ledger::read(root)?;
    for (part, entries) in [("development", &development), ("closed", &closed)] {
        let name = format!("new-names/{part}.json");
        let place = folder.join(format!("{part}.json"));
        let text = name_list::set_text(entries);
        let sha256 = oreoreime_core::sha256::hex(text.as_bytes());
        // A closed part that is there already and was opened is not written over.
        if part == "closed" && place.is_file() {
            let before = crate::hash::file(&place).map_err(crate::error::about(&place))?;
            let used = ledger.uses.iter().any(|u| u.sha256 == before);
            if used && before != sha256 {
                return refused(format!("{name}: opened already; it is not made again"));
            }
        }
        paths::write(root, &place, text.as_bytes(), &[])?;
        ledger.replace_unused(&name);
        let role = if part == "closed" {
            "release"
        } else {
            "development"
        };
        ledger.add(
            sha256.clone(),
            Set {
                name: name.clone(),
                role: role.into(),
                inputs: entries.len(),
                made: today::date(),
                moved: None,
            },
        )?;
        files.insert(
            part.to_owned(),
            Made {
                file: format!("{FOLDER}/{part}.json"),
                sha256,
                inputs: entries.len(),
            },
        );
    }
    for kind in &KINDS {
        let of = |part: &[Entry]| part.iter().filter(|e| e.kind == kind.name).count();
        let count = counts.entry(kind.name.into()).or_default();
        count.development = of(&development);
        count.closed = of(&closed);
    }
    let manifest = Manifest {
        version: 1,
        about: ABOUT.into(),
        purpose: PURPOSE.into(),
        source: "Wikidata, the labels in Japanese and P1814 (name in kana) of items".into(),
        license:
            "CC0 1.0: Wikidata's structured data is in the public domain, and needs no attribution"
                .into(),
        endpoint: name_list::ENDPOINT.into(),
        agent: name_list::AGENT.into(),
        fetched,
        query: QUERY.into(),
        pulls: PULLS
            .iter()
            .map(|p| PullRecord {
                kind: p.kind.into(),
                least: p.least,
                below: p.below,
                classes: p
                    .classes
                    .iter()
                    .map(|(c, l)| ((*c).into(), (*l).into()))
                    .collect(),
            })
            .collect(),
        rules: RULES.iter().map(|r| (*r).into()).collect(),
        seed: SEED.into(),
        cap: CAP,
        development: DEVELOPMENT,
        pages,
        table: table_record,
        sets: set_records,
        dropped: picked
            .dropped
            .iter()
            .map(|(k, reasons)| {
                let reasons = reasons.iter().map(|(r, n)| ((*r).into(), *n));
                ((*k).into(), reasons.collect())
            })
            .collect(),
        counts,
        files,
    };
    let text = json::pretty(&manifest)?;
    paths::write(root, &manifest_path, text.as_bytes(), &[MANIFEST])?;
    ledger.write(root)?;
    Value::parse(text.as_bytes()).map_err(Error::Refused)
}

pub fn describe(result: &Value) -> String {
    let count = |v: &Value| v.as_int().unwrap_or_default();
    let mut lines = vec![format!(
        "fetched {}; kind: items, kept, in the table, on the name list, held out, in a set, left, development, closed",
        result["fetched"].as_str().unwrap_or("-")
    )];
    for (kind, c) in result["counts"].pairs() {
        lines.push(format!(
            "  {kind:13} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6}",
            count(&c["items"]),
            count(&c["kept"]),
            count(&c["table"]),
            count(&c["name_list"]),
            count(&c["held_out"]),
            count(&c["sets"]),
            count(&c["left"]),
            count(&c["development"]),
            count(&c["closed"]),
        ));
    }
    for (part, made) in result["files"].pairs() {
        lines.push(format!(
            "  {part}: {} ({} names, SHA-256 {})",
            made["file"].as_str().unwrap_or("-"),
            count(&made["inputs"]),
            made["sha256"].as_str().unwrap_or("-")
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: &'static str, item: &str) -> Entry {
        Entry {
            item: item.into(),
            kind,
            label: "亜".into(),
            reading: "あ".into(),
            links: 1,
        }
    }

    #[test]
    fn every_pull_is_below_what_a_table_takes() {
        let table = proper_noun_entries::default_settings();
        for pull in &PULLS {
            let least = table.links[pull.kind];
            // People of 10 sitelinks or more are what a wider table would take.
            let least = if pull.kind == "person" { 10 } else { least };
            let own = proper_noun_entries::KINDS
                .iter()
                .find(|k| k.name == pull.kind)
                .unwrap();
            let same_classes = pull.classes.iter().all(|c| own.classes.contains(c));
            let other_classes = pull.classes.iter().all(|c| !own.classes.contains(c));
            assert!(same_classes || other_classes, "{}", pull.kind);
            if same_classes {
                assert!(pull.below <= least, "{} {}", pull.kind, pull.below);
            }
            assert!(pull.least < pull.below);
        }
        assert!(query("Q5", 5, 10, 2000).contains("?links >= 5 && ?links < 10"));
        assert!(query("Q5", 5, 10, 2000).contains("OFFSET 2000"));
    }

    #[test]
    fn labels_are_found_inside_of_sentences() {
        let labels: BTreeSet<String> = ["宮崎駿", "東京駅", "亜"].map(String::from).into();
        let texts = ["宮崎駿の映画を見た".to_owned(), "とうきょう".to_owned()];
        let found = found_in(&labels, &texts);
        assert_eq!(found, ["宮崎駿".to_owned()].into());
    }

    #[test]
    fn each_kind_is_capped_and_split_the_same_each_time() {
        let many: Vec<Entry> = (0..30)
            .map(|n| entry(if n < 20 { "person" } else { "place" }, &format!("Q{n}")))
            .collect();
        let (development, closed) = draw(&many, SEED, 10);
        assert_eq!((development.len(), closed.len()), (12, 8));
        assert_eq!(development.iter().filter(|e| e.kind == "person").count(), 6);
        assert_eq!(draw(&many, SEED, 10), (development.clone(), closed.clone()));
        assert_ne!(draw(&many, "other", 10).0, development);
        let both: BTreeSet<&str> = development
            .iter()
            .chain(&closed)
            .map(|e| e.item.as_str())
            .collect();
        assert_eq!(both.len(), 20);
    }
}
