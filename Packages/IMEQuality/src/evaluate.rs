//! Measures a run against what is known, and one measurement against another.
//!
//! A measurement is one file. It holds what was seen and every label that it was judged
//! by, so that two of them can be judged alike later.
use crate::{
    candidate::{self, normalized_reading, FINGERPRINTS},
    error::{refused, Error, Result},
    generate, gzip, object, paths,
    store::Store,
    value::{Map, Value},
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
};

pub const VERSION: i64 = 1;
/// What the panel shows at once; as Observer.firstPage in Tools/QualityProbe.
pub const PAGE: usize = 8;
pub const DEEP: usize = 100;
pub const DATASETS: &str = "Tools/IMEQuality/datasets.json";
/// What a person gets: with corrections, where there are any.
pub const SHOWN: &str = "shown";
pub const SEEN_BY_PEOPLE: [&str; 3] = ["suggestion", "conversion", "handover"];
const BOUND: usize = 1 << 30;

pub fn mode_name(mode: &str) -> &str {
    match mode {
        "diagnostic" => "engine alone",
        "suggestion" => "automatic",
        "conversion" => "manual",
        "handover" => "automatic, then manual",
        other => other,
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// What times depend on. No name of the computer or of its user.
pub fn environment() -> Value {
    let said = |program: &str, words: &[&str]| {
        let done = std::process::Command::new(program).args(words).output();
        let text = done.map(|done| String::from_utf8_lossy(&done.stdout).trim().to_owned());
        text.unwrap_or_default()
    };
    let version = said("/usr/bin/sw_vers", &["-productVersion"]);
    let named = said("/usr/sbin/sysctl", &["-n", "machdep.cpu.brand_string"]);
    let processor = if named.is_empty() {
        std::env::consts::ARCH
    } else {
        named.as_str()
    };
    let cores = std::thread::available_parallelism().map_or(0, std::num::NonZero::get);
    object! {"system": format!("Darwin {version}"), "processor": processor, "cores": cores}
}

// What is measured -------------------------------------------------------

/// The inputs of a fixed dataset, made again and compared with its hash.
pub fn dataset(root: &Path, name: &str) -> Result<(Vec<Value>, Value)> {
    let known = paths::limited(root, &root.join(DATASETS), paths::MAX_FILE)?;
    let known = Value::parse(&known).map_err(|e| Error::Refused(format!("{DATASETS}: {e}")))?;
    let Some(wanted) = known.get(name) else {
        let names: Vec<&str> = known.pairs().map(|(name, _)| name.as_str()).collect();
        let names = names.join(", ");
        return refused(format!("{name}: no such dataset; there are {names}"));
    };
    let number = |field: &str| wanted[field].as_int().unwrap_or(-1);
    let prefixes = wanted["include_prefixes"].as_bool().unwrap_or_default();
    let made = generate::generate(root, number("count"), number("seed"), prefixes)?;
    if made.manifest["inputs_sha256"] != wanted["inputs_sha256"] {
        return refused(format!("{name}: the generator or its vocabulary makes something else now; what was measured with it cannot be compared any more, so give the new one a new name in datasets.json"));
    }
    let mut described = object! {"name": name};
    described.merge(wanted);
    Ok((made.records, described))
}

/// Everything that is known, not only about what this run brought up.
fn labels(store: &Store) -> Result<Value> {
    type Pair = (String, String);
    let mut records: HashMap<String, HashSet<Pair>> = HashMap::new();
    let mut contains: Vec<Pair> = Vec::new();
    store.db.each(
        "SELECT key_reading,key_surface,kind,match FROM current_records",
        &[],
        |row| {
            let key = (
                row.text("key_reading").to_owned(),
                row.text("key_surface").to_owned(),
            );
            match (row.text("kind"), row.text("match")) {
                ("excluded", "contains") => contains.push(key),
                ("excluded", _) => _ = records.entry("wrong".into()).or_default().insert(key),
                ("held", _) => _ = records.entry("held".into()).or_default().insert(key),
                _ => _ = records.entry("right".into()).or_default().insert(key),
            }
            Ok(())
        },
    )?;
    let mut take = |name: &str| records.remove(name).unwrap_or_default();
    let (mut right, mut wrong, held) = (take("right"), take("wrong"), take("held"));
    // Looked at by a person, who could not say that it is wrong or right.
    let mut other = BTreeMap::new();
    store.db.each("SELECT * FROM approved_labels", &[], |row| {
        let key = (
            row.text("key_reading").to_owned(),
            row.text("key_surface").to_owned(),
        );
        match row.text("label") {
            "valid" | "valid_variant" => _ = right.insert(key),
            "invalid" => _ = wrong.insert(key),
            label @ ("low_quality" | "context_dependent") => {
                other.insert(key, label.to_owned());
            }
            _ => {}
        }
        Ok(())
    })?;
    wrong.retain(|key| !right.contains(key) && !held.contains(key));
    other.retain(|key, _| !right.contains(key) && !wrong.contains(key));
    right.retain(|key| !held.contains(key));
    let pairs = |keys: Vec<Pair>| {
        let mut keys = keys;
        keys.sort_unstable();
        keys.into_iter()
            .map(|(reading, surface)| vec![reading, surface])
            .collect::<Value>()
    };
    let other = other
        .into_iter()
        .map(|((reading, surface), label)| vec![reading, surface, label]);
    Ok(object! {
        "right": pairs(right.into_iter().collect()),
        "wrong": pairs(wrong.into_iter().collect()),
        "contains": pairs(contains),
        "other": other.collect::<Value>(),
    })
}

/// Everything of a run that belongs to the dataset, or to a part of it, as one value.
pub fn measure(
    store: &Store,
    run: &str,
    (records, described): &(Vec<Value>, Value),
    only: Option<&HashSet<String>>,
) -> Result<Value> {
    let mut described = described.clone();
    if let Some(only) = only {
        let mut names: Vec<&String> = only.iter().collect();
        names.sort_unstable();
        described.set("part", names.into_iter().collect::<Value>().digest());
    }
    let taken = |record: &&Value| only.is_none_or(|only| only.contains(text(&record["id"])));
    let records: Vec<&Value> = records.iter().filter(taken).collect();
    let found = store
        .db
        .first("SELECT * FROM runs WHERE id=?", &[run.into()])?;
    let found = found.ok_or_else(|| Error::Refused(format!("run {run}: unknown")))?;
    let mut states: HashMap<String, bool> = HashMap::new();
    store.db.each(
        "SELECT input,status FROM collected WHERE run=?",
        &[run.into()],
        |row| {
            states.insert(row.text("input").into(), row.text("status") == "failed");
            Ok(())
        },
    )?;
    let missing = records
        .iter()
        .filter(|r| !states.contains_key(text(&r["id"])))
        .count();
    if missing > 0 {
        return refused(format!(
            "{run}: {missing} of the {} inputs of {} were not asked; collect them first (--resume goes on with a run)",
            records.len(),
            text(&described["name"])
        ));
    }
    let sql = "SELECT content FROM manifests WHERE hash=?";
    let manifest = store.db.first(sql, &[found["manifest"].clone()])?;
    let manifest = match manifest {
        Some(row) => Value::parse(row.text("content").as_bytes())
            .map_err(|e| Error::Refused(format!("{run}: its manifest is damaged: {e}")))?,
        None => Value::map(),
    };
    let mut inputs = Vec::new();
    for record in records {
        inputs.push(input(store, run, record, states[text(&record["id"])])?);
    }
    let options = manifest.get("options").cloned().unwrap_or_else(Value::map);
    let prints = FINGERPRINTS.iter().map(|name| {
        let column = if *name == "commit" {
            "commit_hash"
        } else {
            name
        };
        ((*name).to_owned(), found[column].clone())
    });
    Ok(sealed(object! {
        "version": VERSION,
        "dataset": described,
        "run": object! {
            "id": run,
            "status": &found["status"],
            "created": &found["created"],
            "options": options,
            "jobs": &manifest["jobs"],
            "environment": &manifest["environment"],
        },
        "fingerprints": prints.collect::<Map>(),
        "labels": labels(store)?,
        "inputs": inputs,
    }))
}

/// With the hash of everything in it.
pub fn sealed(value: Value) -> Value {
    let id = value.digest();
    let mut value = value;
    value.set("id", id);
    value
}

fn input(store: &Store, run: &str, record: &Value, failed: bool) -> Result<Value> {
    let reading = normalized_reading(text(&record["reading"]));
    let mut words: Vec<Value> = Vec::new();
    let mut places: HashMap<(Option<String>, String), usize> = HashMap::new();
    let mut lists = Value::map();
    let mut times = Value::Null;
    // The largest limit is the last thing that the app asked for.
    let asked = "SELECT * FROM retrievals WHERE run=? AND input=? ORDER BY retrieval_limit";
    for row in store.db.all(asked, &[run.into(), record["id"].clone()])? {
        let place = format!("{}/{}", row.text("mode"), row.text("stage"));
        if row.text("status") == "error" {
            lists.set(&place, Value::Null);
            continue;
        }
        let mut list: Vec<usize> = Vec::new();
        let seen =
            "SELECT key_reading,key_surface FROM observations WHERE retrieval=? ORDER BY rank";
        store.db.each(seen, &[row["id"].clone()], |seen| {
            let surface = seen.text("key_surface").to_owned();
            // A correction has a reading of its own.
            let other = Some(seen.text("key_reading").to_owned()).filter(|own| *own != reading);
            let next = words.len();
            let at = *places
                .entry((other.clone(), surface.clone()))
                .or_insert(next);
            if at == next {
                words.push(match other {
                    Some(other) => vec![other, surface].into(),
                    None => surface.into(),
                });
            }
            list.push(at);
            Ok(())
        })?;
        lists.set(&place, list);
        if place == "diagnostic/ranked" {
            times = row["milliseconds"].clone();
        }
    }
    Ok(object! {
        "id": &record["id"],
        "reading": reading,
        "category": &record["category"],
        "split": &record["split"],
        "beginning": !record["prefix_of"].is_null(),
        "answers": &record["accepted"],
        "failed": failed,
        "words": words,
        "lists": lists,
        "milliseconds": times,
    })
}

// Files ------------------------------------------------------------------

pub fn save(root: &Path, value: &Value, path: &Path) -> Result<()> {
    let place = paths::new(root, path)?;
    let data = gzip::packed(value.canonical().as_bytes())?;
    if data.len() as u64 > paths::MAX_FILE {
        let most = paths::MAX_FILE;
        return refused(format!(
            "{}: would be larger than {most} bytes",
            place.display()
        ));
    }
    paths::put(&place, &data)
}

pub fn load(root: &Path, path: &Path) -> Result<Value> {
    let place = paths::readable(root, path)?;
    let name = place.display();
    let bytes = std::fs::read(&place).ok();
    let bytes = bytes.and_then(|bytes| {
        if bytes.starts_with(b"\x1f\x8b") {
            gzip::unpacked(&bytes, BOUND).ok()
        } else {
            Some(bytes).filter(|bytes| bytes.len() <= BOUND)
        }
    });
    let value = bytes.and_then(|bytes| Value::parse(&bytes).ok());
    let Some(value) = value else {
        return refused(format!("{name}: not a measurement"));
    };
    let whole = value["version"].as_int() == Some(VERSION)
        && value["id"].as_str() == Some(&value.without(&["id"]).digest());
    if !whole {
        return refused(format!(
            "{name}: not a measurement of this version, or changed since it was written"
        ));
    }
    Ok(value)
}

/// Where a baseline of this name is.
pub fn baseline(root: &Path, name: &str) -> Result<PathBuf> {
    let small = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    let fine = name.starts_with(small)
        && name.len() <= 61
        && name.chars().all(|c| small(c) || "._-".contains(c));
    if !fine {
        return refused(format!(
            "{name}: only small letters, digits, dots, dashes and underscores"
        ));
    }
    Ok(root.join(format!("build/quality/baselines/{name}.json.gz")))
}

/// Whether the run came to its end and every input had an answer.
pub fn whole(value: &Value) -> bool {
    let failed = |item: &Value| item["failed"].as_bool() == Some(true);
    text(&value["run"]["status"]) == "finished" && !value["inputs"].items().any(failed)
}

// Judging ----------------------------------------------------------------

type Pairs = HashMap<String, HashSet<String>>;

/// Says what is known about a candidate; None is not known.
pub struct Judge {
    right: Pairs,
    wrong: Pairs,
    contains: Vec<candidate::Key>,
    other: HashMap<(String, String), String>,
}

fn part(row: &Value, at: usize) -> &str {
    row.as_list()
        .and_then(|row| row.get(at))
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn has(pairs: &Pairs, reading: &str, surface: &str) -> bool {
    pairs
        .get(reading)
        .is_some_and(|surfaces| surfaces.contains(surface))
}

/// The word itself, whatever reading it came with.
pub fn surface(word: &Value) -> &str {
    word.as_str().unwrap_or_else(|| part(word, 1))
}

/// The reading and the word: a correction has the reading that was meant.
pub fn reading_of<'a>(item: &'a Value, word: &'a Value) -> &'a str {
    match word {
        Value::List(_) => part(word, 0),
        _ => text(&item["reading"]),
    }
}

fn is_answer(item: &Value, surface: &str) -> bool {
    item["answers"]
        .items()
        .any(|answer| answer.as_str() == Some(surface))
}

impl Judge {
    pub fn new(labels: &Value) -> Self {
        let pairs = |name: &str| {
            let mut found = Pairs::new();
            for row in labels[name].items() {
                found
                    .entry(part(row, 0).into())
                    .or_default()
                    .insert(part(row, 1).into());
            }
            found
        };
        let key = |row: &Value| (part(row, 0).to_owned(), part(row, 1).to_owned());
        let other = labels["other"]
            .items()
            .map(|row| (key(row), part(row, 2).to_owned()));
        Self {
            right: pairs("right"),
            wrong: pairs("wrong"),
            contains: labels["contains"].items().map(key).collect(),
            other: other.collect(),
        }
    }

    pub fn of(&self, item: &Value, word: &Value) -> Option<&str> {
        let (reading, surface) = (reading_of(item, word), surface(word));
        // A correction has the reading that was meant, and the answer is the word.
        if is_answer(item, surface) || has(&self.right, reading, surface) {
            return Some("right");
        }
        let excluded = |rule| candidate::excluded(rule, reading, surface);
        if has(&self.wrong, reading, surface) || self.contains.iter().any(excluded) {
            return Some("wrong");
        }
        if self.other.is_empty() {
            return None;
        }
        self.other
            .get(&(reading.into(), surface.into()))
            .map(String::as_str)
    }
}

pub type List = Option<Vec<usize>>;

fn list(value: &Value) -> List {
    let numbers = value.as_list()?.iter().filter_map(Value::as_int);
    Some(numbers.map(|number| number as usize).collect())
}

/// The list that a person saw, if it was asked for; None inside after an error.
pub fn shown(item: &Value, mode: &str) -> Option<List> {
    ["corrected", "presented"]
        .iter()
        .find_map(|stage| item["lists"].get(&format!("{mode}/{stage}")))
        .map(list)
}

/// Always with what it is a part of. Of nothing there is no rate.
pub fn rate(part: i64, whole: i64) -> Value {
    let share = (whole != 0).then(|| part as f64 / whole as f64);
    object! {"part": part, "of": whole, "rate": share}
}

#[derive(Default)]
struct Count(BTreeMap<&'static str, i64>);

impl Count {
    fn set(&mut self, name: &'static str, value: impl Into<i64>) {
        self.0.insert(name, value.into());
    }

    fn get(&self, name: &str) -> i64 {
        self.0.get(name).copied().unwrap_or_default()
    }

    fn add(&mut self, other: &Count) {
        for (name, value) in &other.0 {
            *self.0.entry(name).or_default() += value;
        }
    }
}

fn known(labels: &[Option<&str>]) -> i64 {
    labels.iter().flatten().count() as i64
}

fn wrong(labels: &[Option<&str>]) -> i64 {
    labels
        .iter()
        .filter(|label| **label == Some("wrong"))
        .count() as i64
}

fn count(item: &Value, seen: &List, judged: &[Option<&str>]) -> Count {
    let mut found = Count::default();
    let answered = item["answers"].items().len() > 0;
    found.set("requests", 1);
    found.set("with_answer", answered);
    let Some(seen) = seen else {
        // Counted with the answers, so that failing never looks like an improvement.
        found.set("errors", 1);
        return found;
    };
    let labels: Vec<Option<&str>> = seen.iter().map(|word| judged[*word]).collect();
    let page = &labels[..labels.len().min(PAGE)];
    found.set("empty", seen.is_empty());
    found.set("short", !seen.is_empty() && seen.len() < PAGE);
    if answered {
        // The word itself, not just any right one: this is what the input asks for.
        let hit = rank(item, seen);
        for (name, last) in [("top1", 1), ("recall8", PAGE), ("recall100", DEEP)] {
            found.set(name, hit.is_some_and(|hit| hit <= last));
        }
    }
    let first = labels.first().copied().flatten();
    found.set("first", !labels.is_empty());
    found.set("first_judged", first.is_some());
    found.set("first_wrong", first == Some("wrong"));
    found.set("slots8", page.len() as i64);
    found.set("judged8", known(page));
    found.set("wrong8", wrong(page));
    found.set("inputs_wrong8", wrong(page) > 0);
    let deep = &labels[..labels.len().min(DEEP)];
    found.set("slots100", deep.len() as i64);
    found.set("judged100", known(deep));
    found.set("wrong100", wrong(deep));
    found.set("inputs_wrong100", wrong(deep) > 0);
    found
}

fn rates(count: &Count) -> Value {
    let of = |name: &str| count.get(name);
    let answered = of("requests") - of("errors");
    let with_unknown = |part: &str, judged: &str, all: &str| {
        let mut value = rate(of(part), of(judged));
        value.set("unknown", of(all) - of(judged));
        value
    };
    let mut found = object! {
        "requests": of("requests"),
        "errors": rate(of("errors"), of("requests")),
        "empty": rate(of("empty"), answered),
        "short": rate(of("short"), answered),
        "top1": rate(of("top1"), of("with_answer")),
        "recall@8": rate(of("recall8"), of("with_answer")),
        "recall@100": rate(of("recall100"), of("with_answer")),
        "invalid@1": with_unknown("first_wrong", "first_judged", "first"),
        "invalid@8": with_unknown("wrong8", "judged8", "slots8"),
        "invalid_hit@8": rate(of("inputs_wrong8"), answered - of("empty")),
        "coverage@8": rate(of("judged8"), of("slots8")),
        // Deeper than the panel: what the search keeps, which other parts may bring up.
        "invalid@100": with_unknown("wrong100", "judged100", "slots100"),
        "invalid_hit@100": rate(of("inputs_wrong100"), answered - of("empty")),
        "coverage@100": rate(of("judged100"), of("slots100")),
    };
    if of("offered_right") != 0 || of("taken_right") != 0 {
        found.set(
            "false_rejection",
            rate(of("taken_right"), of("offered_right")),
        );
    }
    found
}

/// The smallest value that so many are not above, of values in order.
pub fn percentile(sorted: &[&Value], part: f64) -> Value {
    let at = (part * sorted.len() as f64).ceil() as usize;
    sorted.get(at.saturating_sub(1)).copied().into()
}

pub fn held_out(item: &Value) -> bool {
    item["split"].as_str() == Some("holdout")
}

pub const SIDES: [&str; 2] = ["open", "holdout"];

pub fn metrics(value: &Value, judge: &Judge) -> Value {
    let mut counts: [BTreeMap<(String, String, String), Count>; 2] = Default::default();
    for item in value["inputs"].items() {
        let judged: Vec<_> = item["words"]
            .items()
            .map(|word| judge.of(item, word))
            .collect();
        let mut places: Vec<(&str, &str, List)> = Vec::new();
        for (place, seen) in item["lists"].pairs() {
            let (mode, stage) = place.split_once('/').unwrap_or((place, ""));
            places.push((mode, stage, list(seen)));
        }
        for mode in SEEN_BY_PEOPLE {
            if let Some(seen) = shown(item, mode) {
                places.push((mode, SHOWN, seen));
            }
        }
        for (mode, stage, seen) in places {
            let mut found = count(item, &seen, &judged);
            let ranked = list(&item["lists"][format!("{mode}/ranked").as_str()]);
            if let (SHOWN, Some(seen), Some(ranked)) = (stage, &seen, ranked) {
                let right = ranked.iter().filter(|word| judged[**word] == Some("right"));
                let offered: HashSet<&usize> = right.collect();
                found.set("offered_right", offered.len() as i64);
                let taken = offered.iter().filter(|word| !seen.contains(word)).count();
                found.set("taken_right", taken as i64);
            }
            let beginning = item["beginning"].as_bool() == Some(true);
            let groups = ["all", text(&item["category"]), "beginnings"];
            for group in &groups[..if beginning { 3 } else { 2 }] {
                let key = (mode.to_owned(), stage.to_owned(), (*group).to_owned());
                counts[usize::from(held_out(item))]
                    .entry(key)
                    .or_default()
                    .add(&found);
            }
        }
    }
    let mut result = Value::map();
    for (side, counts) in SIDES.iter().zip(&counts) {
        let own = |item: &&Value| held_out(item) == (*side == "holdout");
        let items: Vec<&Value> = value["inputs"].items().filter(own).collect();
        let mut places = Value::map();
        for ((mode, stage, group), count) in counts {
            let place = format!("{mode}/{stage}");
            let mut groups = places[place.as_str()].clone();
            groups.set(group, rates(count));
            places.set(&place, groups);
        }
        let spent = items
            .iter()
            .map(|item| &item["milliseconds"])
            .filter(|time| !time.is_null());
        let mut spent: Vec<&Value> = spent.collect();
        // The value itself, as it was written: a whole number stays one.
        let time = |value: &&Value| value.as_f64().unwrap_or_default();
        spent.sort_by(|one, other| time(one).total_cmp(&time(other)));
        let failed = items
            .iter()
            .filter(|item| item["failed"].as_bool() == Some(true));
        result.set(side, object! {
            "inputs": items.len(),
            "failed": failed.count(),
            "places": places,
            // The engine is loaded, and each reading is asked for the first time.
            "milliseconds": object! {"requests": spent.len(), "p50": percentile(&spent, 0.5), "p95": percentile(&spent, 0.95), "max": percentile(&spent, 1.0)},
        });
    }
    result
}

// Comparing --------------------------------------------------------------

/// What was changed on purpose, what makes a comparison impossible, and what only
/// makes the times say nothing.
pub fn conditions(old: &Value, new: &Value) -> Value {
    let mut must = Vec::new();
    if old["dataset"] != new["dataset"] {
        must.push("dataset");
    }
    if old["run"]["options"] != new["run"]["options"] {
        must.push("options");
    }
    let ids = |value: &Value| -> Vec<Value> {
        value["inputs"]
            .items()
            .map(|item| item["id"].clone())
            .collect()
    };
    if ids(old) != ids(new) {
        must.push("inputs");
    }
    let around = ["environment", "jobs"].into_iter().filter(|name| {
        let (one, other) = (&old["run"][*name], &new["run"][*name]);
        one != other || one.is_null()
    });
    let changed = FINGERPRINTS.into_iter().filter(|name| {
        !["input", "config"].contains(name)
            && old["fingerprints"][*name] != new["fingerprints"][*name]
    });
    object! {
        "changed": changed.collect::<Value>(),
        "impossible": must,
        "times_differ_by": around.collect::<Value>(),
        "labels_changed": old["labels"] != new["labels"],
    }
}

/// Where the answer stands, from 1.
pub fn rank(item: &Value, seen: &[usize]) -> Option<usize> {
    let words = item["words"].as_list().unwrap_or_default();
    let at = seen
        .iter()
        .position(|word| is_answer(item, surface(&words[*word])))?;
    Some(at + 1)
}

pub const DIFFERENCES: [&str; 8] = [
    "wrong_again",
    "wrong_gone",
    "right_lost",
    "right_lower",
    "right_higher",
    "unknown_new",
    "moved_up",
    "no_candidates",
];

/// A word as it is told apart from others: with the reading of a correction.
type Word<'a> = (Option<&'a str>, &'a str);

/// The best rank of every word, and the words from the last to the first.
struct Ranks<'a> {
    order: Vec<(Word<'a>, &'a Value)>,
    best: HashMap<Word<'a>, usize>,
}

impl<'a> Ranks<'a> {
    fn new(item: &'a Value, seen: &List) -> Self {
        let words = item["words"].as_list().unwrap_or_default();
        let mut found = Self {
            order: Vec::new(),
            best: HashMap::new(),
        };
        let seen = seen.as_deref().unwrap_or_default();
        for (at, word) in seen.iter().enumerate().rev() {
            let value = &words[*word];
            let own = matches!(value, Value::List(_)).then(|| part(value, 0));
            let key = (own, surface(value));
            if found.best.insert(key, at + 1).is_none() {
                found.order.push((key, value));
            }
        }
        found
    }

    fn of(&self, word: &Word) -> Option<usize> {
        self.best.get(word).copied()
    }
}

fn differences(old: &Value, new: &Value, judge: &Judge) -> BTreeMap<&'static str, Vec<Value>> {
    let mut found: BTreeMap<&'static str, Vec<Value>> =
        DIFFERENCES.iter().map(|name| (*name, Vec::new())).collect();
    let pairs = old["inputs"].items().zip(new["inputs"].items());
    for (before, after) in pairs {
        for mode in SEEN_BY_PEOPLE {
            let (was, has) = (shown(before, mode), shown(after, mode));
            if was.is_none() && has.is_none() {
                continue;
            }
            let (one, other) = (was.flatten(), has.flatten());
            let mut add = |name: &'static str, surface: Option<&str>, from: Value, to: Value| {
                let mut row = Value::map();
                for field in ["id", "reading", "category", "split"] {
                    row.set(field, &after[field]);
                }
                row.set("mode", mode);
                if let Some(surface) = surface {
                    row.set("surface", surface);
                }
                row.set("before", from);
                row.set("after", to);
                found.entry(name).or_default().push(row);
            };
            let some = |list: &List| list.as_ref().map_or(0, Vec::len);
            if some(&one) > 0 && some(&other) == 0 {
                add("no_candidates", None, some(&one).into(), 0usize.into());
            }
            let ranks = [Ranks::new(before, &one), Ranks::new(after, &other)];
            let page = |rank: Option<usize>| rank.is_some_and(|rank| rank <= PAGE);
            let mut gone = false;
            for (word, value) in &ranks[0].order {
                let (from, to) = (ranks[0].of(word), ranks[1].of(word));
                if page(from) && !page(to) && judge.of(after, value) == Some("wrong") {
                    gone = true;
                    add("wrong_gone", Some(word.1), from.into(), to.into());
                }
            }
            for (word, value) in &ranks[1].order {
                let (earlier, now) = (ranks[0].of(word), ranks[1].of(word));
                if !page(now) || page(earlier) {
                    continue;
                }
                match judge.of(after, value) {
                    Some("wrong") => {
                        add("wrong_again", Some(word.1), earlier.into(), now.into());
                    }
                    None if earlier.is_none() => {
                        add("unknown_new", Some(word.1), Value::Null, now.into());
                    }
                    _ => {}
                }
                if gone && earlier.is_some() {
                    add("moved_up", Some(word.1), earlier.into(), now.into());
                }
            }
            for (word, value) in &ranks[0].order {
                if ranks[1].of(word).is_none() && judge.of(after, value) == Some("right") {
                    add(
                        "right_lost",
                        Some(word.1),
                        ranks[0].of(word).into(),
                        Value::Null,
                    );
                }
            }
            let last = other
                .as_deref()
                .and_then(|seen| Some((rank(after, seen)?, seen)));
            let first = one.as_deref().and_then(|seen| rank(before, seen));
            if let (Some(first), Some((last, seen))) = (first, last) {
                let words = after["words"].as_list().unwrap_or_default();
                let name = if last < first {
                    "right_higher"
                } else {
                    "right_lower"
                };
                if first != last {
                    let word = surface(&words[seen[last - 1]]);
                    add(name, Some(word), first.into(), last.into());
                }
            }
        }
    }
    found
}

/// Both judged by the same labels: those of the newer one, unless told otherwise.
pub fn compare(old: &Value, new: &Value, labels: Option<&Value>) -> Result<Value> {
    let under = conditions(old, new);
    let impossible: Vec<&str> = under["impossible"].items().map(text).collect();
    if !impossible.is_empty() {
        let names = impossible.join(", ");
        return refused(format!("not comparable: another {names}"));
    }
    let judge = Judge::new(labels.unwrap_or(&new["labels"]));
    let measured = [metrics(old, &judge), metrics(new, &judge)];
    let found = differences(old, new, &judge);
    let mut reasons = Vec::new();
    for (name, why) in [
        (
            "wrong_again",
            "candidates known to be wrong came to the first page",
        ),
        ("no_candidates", "inputs have no candidates any more"),
    ] {
        if !found[name].is_empty() {
            reasons.push(format!("{} {why}", found[name].len()));
        }
    }
    let page = |value: &Value| value.as_int().is_some_and(|rank| rank <= PAGE as i64);
    // The app asks for some thirty. What was at the end of them may well be just after
    // it now.
    let gone = found["right_lost"]
        .iter()
        .filter(|row| page(&row["before"]))
        .count();
    if gone > 0 {
        reasons.push(format!(
            "{gone} right candidates of the first page are gone"
        ));
    }
    let left = found["right_lower"].iter();
    let left = left
        .filter(|row| page(&row["before"]) && !page(&row["after"]))
        .count();
    if left > 0 {
        reasons.push(format!("{left} answers left the first page"));
    }
    for side in SIDES {
        for mode in SEEN_BY_PEOPLE {
            let place = format!("{mode}/{SHOWN}");
            let of = |at: usize, name: &str| {
                measured[at][side]["places"][place.as_str()]["all"][name]["part"].as_int()
            };
            if let (Some(before), Some(after)) = (of(0, "top1"), of(1, "top1")) {
                if after < before {
                    reasons.push(format!(
                        "{side}, {mode}: {after} instead of {before} answers come first"
                    ));
                }
            }
            if let (Some(before), Some(after)) = (of(0, "errors"), of(1, "errors")) {
                if after > before {
                    reasons.push(format!(
                        "{side}, {mode}: {after} errors instead of {before}"
                    ));
                }
            }
        }
        let [before, after] = [0, 1].map(|at| measured[at][side]["failed"].as_int().unwrap_or(0));
        if after > before {
            reasons.push(format!("{side}: {after} inputs failed instead of {before}"));
        }
    }
    let (mut shown, mut hidden) = (Value::map(), Value::map());
    for name in DIFFERENCES {
        // What is held out is only counted: whoever saw the words could choose by them.
        let open = found[name].iter().filter(|row| !held_out(row));
        let open: Vec<&Value> = open.collect();
        hidden.set(name, found[name].len() - open.len());
        shown.set(name, open.into_iter().collect::<Value>());
    }
    let [before, after] = measured;
    Ok(object! {
        "baseline": object! {"id": &old["id"], "run": &old["run"], "metrics": before},
        "measured": object! {"id": &new["id"], "run": &new["run"], "metrics": after},
        "conditions": under,
        "differences": shown,
        "held_out": hidden,
        "regressions": reasons.clone(),
        "passed": reasons.is_empty(),
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::{report, store::tests::prints};

    fn labels() -> Value {
        let text = r#"{"right": [["はし", "箸"], ["はし", "端"]], "wrong": [["はし", "葉し"]], "contains": [["だめ", "駄〆"]],
                       "other": [["はし", "ハシ", "context_dependent"]]}"#;
        Value::parse(text.as_bytes()).unwrap()
    }

    /// What is shown when converting はし, wanted as 橋; None is an error.
    fn item(id: &str, words: Option<&[&str]>) -> Value {
        let list: Option<Value> = words.map(|words| (0..words.len()).collect());
        object! {
            "id": id, "reading": "はし", "category": "general", "split": "train", "beginning": false,
            "answers": vec!["橋"], "failed": words.is_none(),
            "words": words.unwrap_or_default().iter().copied().collect::<Value>(),
            "lists": object! {"conversion/presented": list}, "milliseconds": 1.0,
        }
    }

    fn with(mut item: Value, name: &str, value: impl Into<Value>) -> Value {
        item.set(name, value);
        item
    }

    pub fn measurement(items: &[Value]) -> Value {
        sealed(object! {
            "version": VERSION, "dataset": object! {"name": "small", "inputs_sha256": "0"}, "fingerprints": prints(),
            "labels": labels(), "inputs": items.iter().collect::<Value>(),
            "run": object! {"id": "run-1", "status": "finished", "created": "now", "options": object! {"limit": 100usize},
                            "jobs": 1usize, "environment": object! {"system": "made up"}},
        })
    }

    fn measured(value: &Value) -> Value {
        metrics(value, &Judge::new(&value["labels"]))
    }

    fn all(value: &Value) -> Value {
        measured(value)["open"]["places"]["conversion/shown"]["all"].clone()
    }

    fn parts(rates: &Value, name: &str) -> (i64, i64, Option<i64>) {
        let of = |field: &str| rates[name][field].as_int();
        (of("part").unwrap(), of("of").unwrap(), of("unknown"))
    }

    #[test]
    fn every_rate_says_what_it_is_a_part_of() {
        let many = ["x0", "x1", "x2", "x3", "x4", "x5"];
        let one = [&["橋", "葉し"], &many[..]].concat();
        let three = [&many[..], &["a", "b", "橋"]].concat();
        let four = with(item("4", Some(&["ハシ"])), "answers", Vec::<&str>::new());
        let items = [
            item("1", Some(&one)),
            item("2", Some(&["葉し", "箸", "橋"])),
            item("3", Some(&three)),
            four,
        ];
        let rates = all(&measurement(&items));
        for (name, wanted) in [
            ("top1", (1, 3, None)),
            ("recall@8", (2, 3, None)),
            ("recall@100", (3, 3, None)),
            // 1: right. 2: wrong. 3: not known. 4: known to depend on the context.
            ("invalid@1", (1, 3, Some(1))),
            ("invalid@8", (2, 6, Some(14))),
            ("invalid_hit@8", (2, 4, None)),
            ("coverage@8", (6, 20, None)),
            // Beyond the panel, the right one at 9 is known as well.
            ("invalid@100", (2, 7, Some(14))),
            ("invalid_hit@100", (2, 4, None)),
            ("coverage@100", (7, 21, None)),
            ("short", (2, 4, None)),
        ] {
            assert_eq!(parts(&rates, name), wanted, "{name}");
        }
    }

    #[test]
    fn of_nothing_there_is_no_rate_and_errors_hide_no_miss() {
        let rates = all(&measurement(&[with(
            item("1", Some(&[])),
            "answers",
            Vec::<&str>::new(),
        )]));
        for name in [
            "top1",
            "recall@8",
            "invalid@1",
            "invalid@8",
            "invalid_hit@8",
            "coverage@100",
        ] {
            assert_eq!(rates[name]["of"].as_int(), Some(0));
            assert!(rates[name]["rate"].is_null());
        }
        assert_eq!(parts(&rates, "empty"), (1, 1, None));
        assert!(rates.get("false_rejection").is_none());
        let held = &measured(&measurement(&[with(
            item("1", None),
            "milliseconds",
            Value::Null,
        )]))["holdout"];
        let none = r#"{"inputs": 0, "failed": 0, "places": {}, "milliseconds": {"requests": 0, "p50": null, "p95": null, "max": null}}"#;
        assert_eq!(held.line(), none);
        let rates = all(&measurement(&[
            item("1", Some(&["橋"])),
            item("2", Some(&[])),
            item("3", None),
        ]));
        assert_eq!(parts(&rates, "top1"), (1, 3, None));
        assert_eq!(parts(&rates, "errors"), (1, 3, None));
        assert_eq!(parts(&rates, "empty"), (1, 2, None));
    }

    #[test]
    fn corrections_and_what_the_app_takes_away() {
        let mut one = item("1", Some(&["x", "橋"]));
        let ranked = vec![vec!["はしい", "橋"]];
        let mut words = one["words"].as_list().unwrap().to_vec();
        words.extend(ranked.into_iter().map(Value::from));
        one.set("words", words);
        let mut lists = one["lists"].clone();
        lists.set("conversion/corrected", vec![2usize, 0]);
        one.set("lists", lists);
        let places = &measured(&measurement(&[one]))["open"]["places"];
        let first = ["presented", "corrected", "shown"].map(|stage| {
            parts(
                &places[format!("conversion/{stage}").as_str()]["all"],
                "top1",
            )
            .0
        });
        assert_eq!(first, [0, 1, 1]);
        let mut one = item("1", Some(&["橋", "箸", "葉し", "x"]));
        one.set("lists", object! {"conversion/ranked": vec![0usize, 1, 2, 3], "conversion/presented": vec![0usize, 3]});
        assert_eq!(
            parts(&all(&measurement(&[one])), "false_rejection"),
            (1, 2, None)
        );
        let judge = Judge::new(&labels());
        let word = Value::from("駄〆");
        assert_eq!(
            judge.of(&with(item("1", None), "reading", "だめ"), &word),
            Some("wrong")
        );
        assert_eq!(judge.of(&item("1", None), &word), None);
    }

    #[test]
    fn percentiles() {
        let values: Vec<Value> = (1..21).map(Value::Int).collect();
        let values: Vec<&Value> = values.iter().collect();
        let found = [0.5, 0.95, 1.0].map(|part| percentile(&values, part).as_int());
        assert_eq!(found, [Some(10), Some(19), Some(20)]);
        assert!(percentile(&[], 0.5).is_null());
        assert_eq!(percentile(&values[2..3], 0.5).as_int(), Some(3));
    }

    fn compared(before: &[&str], after: Option<&[&str]>) -> Value {
        let (old, new) = (item("1", Some(before)), item("1", after));
        compare(&measurement(&[old]), &measurement(&[new]), None).unwrap()
    }

    #[test]
    fn an_improvement_is_one_and_a_regression_too() {
        let better = compared(&["葉し", "x", "橋"], Some(&["橋", "x", "new"]));
        assert_eq!(better["passed"].as_bool(), Some(true));
        let of = |name: &str| {
            let rows = better["differences"][name].items();
            rows.map(|row| {
                ["surface", "before", "after"]
                    .map(|f| row[f].line())
                    .join(" ")
            })
            .collect::<Vec<_>>()
        };
        assert_eq!(of("wrong_gone"), ["\"葉し\" 1 null"]);
        assert_eq!(of("right_higher"), ["\"橋\" 3 1"]);
        assert_eq!(of("unknown_new"), ["\"new\" null 3"]);
        let many = ["x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7"];
        let last = [&many[..], &["橋"]].concat();
        for (before, after, reason) in [
            (&["橋"][..], Some(&["橋", "葉し"][..]), "known to be wrong"),
            (&["橋", "箸"], Some(&["橋"]), "are gone"),
            (&["橋", "x"], Some(&["x", "橋"]), "come first"),
            (&["x", "橋"], Some(&last), "left the first page"),
            (&["x"], Some(&[]), "no candidates any more"),
            (&["x"], None, "errors"),
        ] {
            let result = compared(before, after);
            assert_eq!(result["passed"].as_bool(), Some(false));
            assert!(
                result["regressions"].line().contains(reason),
                "{}",
                result["regressions"].line()
            );
        }
        let front = [&["葉し"], &many[..7], &["橋"]].concat();
        let moved = compared(&front, Some(&last[1..]));
        let moved = moved["differences"]["moved_up"].line();
        assert!(
            moved.contains(r#""surface": "橋", "before": 9, "after": 8"#),
            "{moved}"
        );
    }

    #[test]
    fn other_conditions_are_said_or_refused() {
        let one = measurement(&[item("1", Some(&["橋"]))]);
        let change = |part: &str, name: &str, value: Value| {
            with(one.clone(), part, with(one[part].clone(), name, value))
        };
        for other in [
            change("run", "options", Value::map()),
            change("dataset", "name", "other".into()),
            measurement(&[item("2", Some(&["橋"]))]),
        ] {
            assert!(compare(&one, &other, None).is_err());
        }
        let other = change("run", "jobs", 2usize.into());
        let wanted = r#"{"changed": [], "impossible": [], "times_differ_by": ["jobs"], "labels_changed": false}"#;
        assert_eq!(conditions(&one, &other).line(), wanted);
        let unknown = change("run", "environment", Value::Null);
        assert_eq!(
            conditions(&unknown, &unknown)["times_differ_by"].line(),
            r#"["environment"]"#
        );
        // Both are judged by the labels of now.
        let mut labels = labels();
        labels.set("wrong", vec![vec!["はし", "橋"]]);
        let result = compare(&one, &with(one.clone(), "labels", labels), None).unwrap();
        assert_eq!(result["passed"].as_bool(), Some(true));
        assert_eq!(result["conditions"]["labels_changed"].as_bool(), Some(true));
        assert_eq!(result["baseline"]["metrics"], result["measured"]["metrics"]);
    }

    #[test]
    fn held_out_words_are_counted_and_not_shown() {
        let held =
            |words: &[&str]| measurement(&[with(item("1", Some(words)), "split", "holdout")]);
        let result = compare(&held(&["橋"]), &held(&["秘密", "橋"]), None).unwrap();
        assert_eq!(result["passed"].as_bool(), Some(false));
        assert_eq!(result["held_out"]["right_lower"].as_int(), Some(1));
        assert!(!result.line().contains("秘密"));
        assert!(!report::comparison(&result, 10).join("").contains("秘密"));
    }

    #[test]
    fn a_page_does_not_run_what_is_in_it() {
        let mut value = measurement(&[item("1", Some(&["<script>alert(1)</script>"]))]);
        let environment = object! {"system": "<b>"};
        value.set(
            "run",
            with(value["run"].clone(), "environment", environment),
        );
        let old = measurement(&[item("1", Some(&["橋"]))]);
        let result = compare(&old, &value, None).unwrap();
        let page = report::page(&value, &measured(&value), Some(&result));
        assert!(!page.contains("<script") && !page.contains("<b>"));
        assert!(page.contains("&lt;script&gt;"));
    }

    #[test]
    fn a_file_is_read_as_it_was_written_or_not_at_all() {
        let root = std::env::temp_dir().join(format!("ime-quality-files-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Data/quality")).unwrap();
        std::fs::write(root.join(paths::LEDGER), r#"{"sets": {}}"#).unwrap();
        let value = measurement(&[item("1", Some(&["橋"]))]);
        let place = baseline(&root, "previous").unwrap();
        save(&root, &value, &place).unwrap();
        assert_eq!(load(&root, &place).unwrap(), value);
        assert!(matches!(save(&root, &value, &place), Err(Error::Unsafe(_))));
        let other = root.join("build/other.json.gz");
        save(&root, &with(value, "inputs", Value::Null), &other).unwrap();
        assert!(load(&root, &other)
            .unwrap_err()
            .to_string()
            .contains("changed since"));
        std::fs::write(&other, &std::fs::read(&place).unwrap()[..40]).unwrap();
        assert!(load(&root, &other).is_err());
        for bad in ["../out", "", "-a", "A", &"a".repeat(62)] {
            assert!(baseline(&root, bad).is_err(), "{bad}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
