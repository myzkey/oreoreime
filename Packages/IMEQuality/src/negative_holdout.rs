//! The fixed holdout comparison of the negative dataset (#70), as declared in
//! docs/negative-dataset.md before anything was measured.
//!
//! The holdout: the inputs of v2 (`negative-v2` in Data/quality/datasets.json) on the
//! holdout side, less those whose reading benchmark-v1 has, whose holdout part was
//! spent before. A is what the app does now, so the lists of the run are A. B is A
//! with the invalid labels of v2.1 taken out as exact exclusions: they are dropped
//! from the list and the rest move up. `draw` notes the holdout in the ledger, opens
//! it and writes a table to judge; `compare` reads the judged table once and notes
//! the use as finished.
use crate::{
    candidate::normalized_reading,
    dataset::ledger::{Ledger, Set},
    error::{refused, Error, Result},
    evaluate::{self, Judge, PAGE, SEEN_BY_PEOPLE},
    object, paths,
    random::Random,
    sample::{self, Key, Labels, Row},
    stats, today,
    value::Value,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::Path,
};

pub const DATASET: &str = "negative-v2";
pub const SPENT: &str = "benchmark-v1";
pub const FOLDER: &str = "build/quality/negative-v2/holdout";
pub const NAME: &str = "negative-v2/holdout.json";
pub const NEW: &str = "Data/quality/negative-dataset-v2.1";
pub const RESULT: &str = "Data/quality/negative-dataset-holdout.json";
/// The sample of the declaration: drawn from the first page of `conversion`.
pub const MODE: &str = "conversion";
const PURPOSE: &str = "#70: negative dataset v2.1 against the shipped exclusions and judge (A), declared in docs/negative-dataset.md before measuring";
const RESAMPLES: usize = 1999;

/// The ids of the holdout, in order, and how many were left out as spent.
pub fn holdout(records: &[Value], spent: &[Value]) -> (Vec<String>, usize) {
    let seen: HashSet<String> = spent
        .iter()
        .filter_map(|record| record["reading"].as_str())
        .map(normalized_reading)
        .collect();
    let mut left_out = 0;
    let mut ids = Vec::new();
    for record in records.iter().filter(|r| evaluate::held_out(r)) {
        let reading = normalized_reading(record["reading"].as_str().unwrap_or_default());
        if seen.contains(&reading) {
            left_out += 1;
        } else if let Some(id) = record["id"].as_str() {
            ids.push(id.to_owned());
        }
    }
    ids.sort_unstable();
    (ids, left_out)
}

/// The file of the holdout, the same for the same inputs.
pub fn holdout_text(ids: &[String], left_out: usize, inputs_sha256: &Value, run: &str) -> String {
    let value = object! {
        "about": "The fixed holdout of the negative dataset (#70, docs/negative-dataset.md): the inputs of negative-v2 on the holdout side, less those whose reading benchmark-v1 has. A release holdout in Data/quality/dataset-uses.json, for one comparison.",
        "dataset": DATASET,
        "inputs_sha256": inputs_sha256,
        "run": run,
        "left_out_as_in_benchmark_v1": left_out,
        "inputs": ids.to_vec(),
    };
    value.pretty(1) + "\n"
}

/// The (reading, spelling) of each line of some labels files that has this label.
pub fn keys_of(root: &Path, folder: &str, label: Option<&str>) -> Result<HashSet<Key>> {
    let mut found = HashSet::new();
    let files: &[&str] = if label.is_some() {
        &[
            "labels.train.jsonl",
            "labels.development.jsonl",
            "labels.holdout.jsonl",
        ]
    } else {
        &["protected.jsonl"]
    };
    for file in files {
        let path = root.join(folder).join(file);
        let text = String::from_utf8(paths::limited(root, &path, paths::LARGEST)?)
            .map_err(|_| Error::Refused(format!("{}: not UTF-8", path.display())))?;
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let row = Value::parse(line.as_bytes())
                .map_err(|e| Error::Refused(format!("{}: {e}", path.display())))?;
            if label.is_none_or(|label| row["label"].as_str() == Some(label)) {
                let of = |name: &str| row[name].as_str().unwrap_or_default().to_owned();
                found.insert((of("reading"), of("surface")));
            }
        }
    }
    Ok(found)
}

/// One place of the first page of A that B drops.
#[derive(Clone, Debug, PartialEq)]
pub struct Dropped {
    pub mode: String,
    pub input: String,
    pub key: Key,
    pub harm: bool,
}

/// Of one mode: the places of the first page, those that B drops, those that come up
/// into the first page of B, and (family, dropped, places) of each input.
#[derive(Debug, Default, PartialEq)]
pub struct Side {
    pub places: usize,
    pub dropped: Vec<Dropped>,
    pub entered: Vec<Key>,
    pub rows: Vec<(String, i64, i64)>,
}

fn key_of(item: &Value, word: &Value) -> Key {
    (
        evaluate::reading_of(item, word).to_owned(),
        evaluate::surface(word).to_owned(),
    )
}

/// What B does to the first page of one mode.
pub fn side(
    value: &Value,
    mode: &str,
    new: &HashSet<Key>,
    kept: &HashSet<Key>,
    families: &HashMap<String, String>,
) -> Side {
    let judge = Judge::new(&value["labels"]);
    let mut found = Side::default();
    for item in value["inputs"].items() {
        let id = item["id"].as_str().unwrap_or_default();
        let seen = evaluate::shown(item, mode).flatten().unwrap_or_default();
        let words = item["words"].as_list().unwrap_or_default();
        let a: Vec<&Value> = seen.iter().take(PAGE).map(|at| &words[*at]).collect();
        let b: Vec<&Value> = seen
            .iter()
            .map(|at| &words[*at])
            .filter(|word| !new.contains(&key_of(item, word)))
            .take(PAGE)
            .collect();
        let mut dropped = 0;
        for word in &a {
            let key = key_of(item, word);
            if new.contains(&key) {
                dropped += 1;
                let harm = judge.of(item, word) == Some("right") || kept.contains(&key);
                found.dropped.push(Dropped {
                    mode: mode.into(),
                    input: id.into(),
                    key,
                    harm,
                });
            }
        }
        for word in b.iter().filter(|word| !a.contains(word)) {
            found.entered.push(key_of(item, word));
        }
        found.places += a.len();
        let family = families.get(id).cloned().unwrap_or_else(|| id.to_owned());
        found.rows.push((family, dropped, a.len() as i64));
    }
    found
}

/// The table to judge: the sample of the declaration and what B drops, in an order
/// that says nothing of which is which.
pub fn table(value: &Value, dropped: &[Dropped], count: usize, seed: u64) -> Result<Vec<Row>> {
    let mut rows = sample::draw(value, MODE, count, seed)?;
    let mut seen: HashSet<Key> = rows.iter().map(|row| row.key.clone()).collect();
    for one in dropped {
        if seen.insert(one.key.clone()) {
            rows.push(Row::open(one.key.clone()));
        }
    }
    Random::of_number(seed).shuffle(&mut rows);
    Ok(rows)
}

/// The declared verdict.
pub fn verdict(dropped: &[Dropped], labels: &Labels) -> &'static str {
    let label = |one: &Dropped| labels.get(&one.key).map(String::as_str);
    let harm = dropped.iter().any(|one| one.harm);
    let valid = dropped.iter().any(|one| label(one) == Some("valid"));
    let gain = dropped.iter().any(|one| label(one) == Some("invalid"));
    if harm || valid {
        "B is worse"
    } else if gain {
        "B is better"
    } else {
        "no difference"
    }
}

fn counted(dropped: &[&Dropped], labels: &Labels) -> Value {
    let distinct: BTreeSet<&Key> = dropped.iter().map(|one| &one.key).collect();
    let mut by_label: BTreeMap<String, usize> = BTreeMap::new();
    for one in dropped {
        let label = labels
            .get(&one.key)
            .cloned()
            .unwrap_or_else(|| "not judged".into());
        *by_label.entry(label).or_default() += 1;
    }
    let by_label: crate::value::Map = by_label.into_iter().collect();
    object! {
        "places": dropped.len(),
        "candidates": distinct.len(),
        "harm": dropped.iter().filter(|one| one.harm).count(),
        "by_label": by_label,
    }
}

/// Everything that the declaration asks for.
pub fn compare(
    value: &Value,
    new: &HashSet<Key>,
    kept: &HashSet<Key>,
    families: &HashMap<String, String>,
    labels: &Labels,
    seed: u64,
) -> Result<Value> {
    let mut modes = crate::value::Map::default();
    let mut all = Vec::new();
    for mode in SEEN_BY_PEOPLE {
        let found = side(value, mode, new, kept, families);
        let rows: Vec<(&str, i64, i64)> = found
            .rows
            .iter()
            .map(|(family, part, whole)| (family.as_str(), *part, *whole))
            .collect();
        let interval = stats::bootstrap(&rows, seed, RESAMPLES, 0.95);
        let dropped: Vec<&Dropped> = found.dropped.iter().collect();
        let families_count: BTreeSet<&str> = rows.iter().map(|row| row.0).collect();
        modes.set(
            mode,
            object! {
                "places": found.places,
                "families": families_count.len(),
                "dropped": counted(&dropped, labels),
                "dropped_per_place": evaluate::rate(dropped.len() as i64, found.places as i64),
                "bootstrap_95": sample::ends(interval),
                "entered": found.entered.len(),
            },
        );
        all.extend(found.dropped);
    }
    let estimate = sample::estimate(value, MODE, labels)?;
    let invalid: Vec<&Key> = labels
        .iter()
        .filter(|(_, label)| *label == "invalid")
        .map(|(key, _)| key)
        .collect();
    let caught = invalid.iter().filter(|key| new.contains(**key)).count();
    let dropped: Vec<&Dropped> = all.iter().collect();
    Ok(object! {
        "verdict": verdict(&all, labels),
        "modes": modes,
        "all_modes": counted(&dropped, labels),
        "sample": object! {
            "mode": MODE,
            "estimate_of_a": estimate,
            "invalid_candidates": invalid.len(),
            "caught_by_b": evaluate::rate(caught as i64, invalid.len() as i64),
            "caught_by_b_wilson_95": sample::ends(stats::wilson(caught, invalid.len())),
            "caught_by_a": "0 by construction: the lists of the run are A's",
        },
        "dropped": all.iter().map(|one| object! {
            "mode": &one.mode, "input": &one.input, "reading": &one.key.0,
            "surface": &one.key.1, "harm": one.harm,
            "label": labels.get(&one.key).cloned(),
        }).collect::<Value>(),
    })
}

/// Notes the holdout in the ledger as a release holdout and opens it for this
/// comparison; refused if it was used before.
pub fn open(root: &Path, text: &str, inputs: usize) -> Result<String> {
    let sha256 = oreoreime_core::sha256::hex(text.as_bytes());
    let mut ledger = Ledger::read(root)?;
    if ledger.uses.iter().any(|one| one.sha256 == sha256) {
        return refused(format!("{NAME}: opened already"));
    }
    ledger.replace_unused(NAME);
    ledger.add(
        sha256.clone(),
        Set {
            name: NAME.into(),
            role: "release".into(),
            inputs,
            made: today::date(),
            moved: None,
        },
    )?;
    let by = "ime-quality-rs negative-holdout";
    ledger.open(&sha256, &today::commit(root)?, PURPOSE, by)?;
    ledger.write(root)?;
    Ok(sha256)
}

/// Notes that the result is known.
pub fn finish(root: &Path, sha256: &str) -> Result<()> {
    let mut ledger = Ledger::read(root)?;
    ledger.finish(sha256)?;
    ledger.write(root)
}

pub fn describe(found: &Value) -> String {
    let mut lines = vec![format!(
        "verdict (as declared): {}",
        found["verdict"].as_str().unwrap_or_default()
    )];
    for (mode, side) in found["modes"].pairs() {
        let dropped = &side["dropped"];
        lines.push(format!(
            "{mode}: {} places in the first {PAGE}; B drops {} ({} candidates, {} harm), bootstrap 95% {}; {} come up",
            side["places"].line(),
            dropped["places"].line(),
            dropped["candidates"].line(),
            dropped["harm"].line(),
            side["bootstrap_95"].line(),
            side["entered"].line(),
        ));
    }
    let sample = &found["sample"];
    lines.push(sample::describe(&sample["estimate_of_a"]));
    lines.push(format!(
        "invalid in the sample caught by B: {} of {} (Wilson 95% {})",
        sample["caught_by_b"]["part"].line(),
        sample["invalid_candidates"].line(),
        sample["caught_by_b_wilson_95"].line(),
    ));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: &str, reading: &str, split: &str, family: &str) -> Value {
        object! {"id": id, "reading": reading, "split": split, "family": family}
    }

    #[test]
    fn the_holdout_leaves_out_other_sides_and_what_was_spent() {
        let records = [
            record("a", "でーた", "holdout", "f1"),
            record("b", "データ", "holdout", "f1"),
            record("c", "さーばー", "train", "f2"),
            record("d", "あめ", "holdout", "f3"),
        ];
        let spent = [record("x", "でーた", "holdout", "f1")];
        // データ is でーた once normalized, as CandidateKey does.
        assert_eq!(holdout(&records, &spent), (vec!["d".to_owned()], 2));
    }

    fn measurement() -> Value {
        let item = object! {
            "id": "a", "reading": "でーた", "split": "holdout", "answers": vec!["データ"],
            "words": vec!["データ", "デー多", "でーた", "出ー他", "デ", "1", "2", "3", "4", "5"],
            "lists": object! {"conversion/presented": vec![0i64, 1, 2, 3, 4, 5, 6, 7, 8, 9]},
        };
        object! {"labels": object! {"right": Vec::<Value>::new(), "wrong": Vec::<Value>::new(),
        "contains": Vec::<Value>::new(), "other": Vec::<Value>::new()}, "inputs": vec![item]}
    }

    fn key(surface: &str) -> Key {
        ("でーた".into(), surface.into())
    }

    #[test]
    fn b_drops_what_is_listed_and_the_rest_move_up() {
        let value = measurement();
        let new: HashSet<Key> = [key("デー多"), key("データ"), key("9")].into();
        let kept = HashSet::new();
        let families = HashMap::from([("a".to_owned(), "f".to_owned())]);
        let found = side(&value, "conversion", &new, &kept, &families);
        assert_eq!(found.places, 8);
        let keys: Vec<(&Key, bool)> = found.dropped.iter().map(|d| (&d.key, d.harm)).collect();
        // The answer is harm; 9 is not on the first page.
        assert_eq!(keys, vec![(&key("データ"), true), (&key("デー多"), false)]);
        assert_eq!(found.entered, vec![key("4"), key("5")]);
        assert_eq!(found.rows, vec![("f".to_owned(), 2, 8)]);
        assert_eq!(side(&value, "suggestion", &new, &kept, &families).places, 0);
    }

    #[test]
    fn the_verdict_is_the_declared_one() {
        let one = |surface: &str, harm: bool| Dropped {
            mode: "conversion".into(),
            input: "a".into(),
            key: key(surface),
            harm,
        };
        let labels: Labels = [
            (key("デー多"), "invalid".into()),
            (key("出ー他"), "unsure".into()),
            (key("でーた"), "valid".into()),
        ]
        .into();
        assert_eq!(verdict(&[], &labels), "no difference");
        assert_eq!(verdict(&[one("出ー他", false)], &labels), "no difference");
        assert_eq!(verdict(&[one("デー多", false)], &labels), "B is better");
        let worse = [one("デー多", false), one("でーた", false)];
        assert_eq!(verdict(&worse, &labels), "B is worse");
        assert_eq!(verdict(&[one("デー多", true)], &labels), "B is worse");
    }

    #[test]
    fn the_table_holds_the_sample_and_what_b_drops_once() {
        let value = measurement();
        let dropped = [Dropped {
            mode: "conversion".into(),
            input: "a".into(),
            key: key("デー多"),
            harm: false,
        }];
        let rows = table(&value, &dropped, 3, 70).unwrap();
        let keys: HashSet<&Key> = rows.iter().map(|row| &row.key).collect();
        assert_eq!(keys.len(), rows.len());
        assert!(keys.contains(&key("デー多")));
        assert!(rows.len() == 3 || rows.len() == 4);
        assert!(rows.iter().all(|row| row.label.is_empty()));
        assert_eq!(rows, table(&value, &dropped, 3, 70).unwrap());
    }
}
