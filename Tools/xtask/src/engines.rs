//! Two workers asked the same, and their answers judged by a rule that was
//! written down before (docs/rust-worker.md). By hand: it needs the real data.
//!
//! What it writes down holds text of the sets, so it belongs into build/. Sets
//! that are kept aside for the last check are refused, not only left out.
use crate::failure::{Failure, Result};
use crate::options::Options;
use crate::{files, json};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const RULE: &str = "Data/quality/rust-worker-acceptance.json";
const KEPT_ASIDE: [&str; 5] = ["holdout", "fresh", "release", "reserve", "external"];
/// A difference among the last of a full list: what was cut off there.
const EDGE: usize = 5;

struct Item {
    reading: String,
    /// Any of these is right. Empty: nobody knows.
    right: Vec<String>,
}

struct Worker {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Worker {
    fn start(configuration: &Path) -> Result<Self> {
        let config = json::read(configuration)?;
        let arguments = json::list(&config, "arguments")?.iter();
        let mut child = Command::new(json::text(&config, "executable")?)
            .args(arguments.filter_map(Value::as_str))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let (input, output) = (child.stdin.take(), child.stdout.take());
        Ok(Self {
            input: input.ok_or("No input of the worker")?,
            output: BufReader::new(output.ok_or("No output of the worker")?),
            child,
        })
    }

    fn ask(&mut self, reading: &str, limit: usize) -> Result<Value> {
        let request = json!({"reading": reading, "limit": limit, "trace": true});
        writeln!(self.input, "{request}")?;
        let mut line = String::new();
        self.output.read_line(&mut line)?;
        let answer = line
            .strip_prefix("OREOREIME:")
            .ok_or("A worker ended before it answered")?;
        serde_json::from_str(answer).map_err(|_| Failure::from("An answer is not JSON"))
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn words(answer: &Value) -> Vec<&str> {
    let words = answer["surfaces"].as_array();
    words
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// Whether each candidate that both have is the same in all but its place.
fn same_details(one: &Value, other: &Value) -> bool {
    let place: BTreeMap<&str, usize> = words(other).into_iter().zip(0..).collect();
    ["phrases", "origins", "doubts"].iter().all(|field| {
        let (Some(one_list), Some(other_list)) = (one[field].as_array(), other[field].as_array())
        else {
            return one.get(field) == other.get(field);
        };
        words(one).iter().zip(one_list).all(|(word, detail)| {
            // The first has no doubt whatever it is.
            place.get(word).is_none_or(|at| {
                let same = &other_list[*at];
                detail == same || *field == "doubts" && (detail.is_null() || same.is_null())
            })
        })
    })
}

/// The kind of difference by the table in docs/rust-worker.md. None: the same.
fn difference(one: &Value, other: &Value, limit: usize) -> Option<&'static str> {
    if one == other {
        return None;
    }
    let plain = |answer: &Value| answer.get("ranking").is_some();
    if plain(one) || plain(other) || one["decoder"] != other["decoder"] || !same_details(one, other)
    {
        return Some("other");
    }
    let (a, b) = (words(one), words(other));
    if a == b {
        // Only what stands beside the list differs.
        return Some("other");
    }
    let (in_a, in_b): (BTreeSet<_>, BTreeSet<_>) = (a.iter().collect(), b.iter().collect());
    if in_a == in_b && a.len() == b.len() {
        if a[0] != b[0] {
            return Some("first");
        }
        let mut at = 0;
        while at < a.len() {
            if a[at] == b[at] {
                at += 1;
            } else if a[at..].len() > 1 && a[at] == b[at + 1] && a[at + 1] == b[at] {
                at += 2;
            } else {
                return Some("moved");
            }
        }
        return Some("swapped");
    }
    let only = |list: &[&str], other: &BTreeSet<&&str>| -> Vec<usize> {
        let missing = |at: &usize| !other.contains(&list[*at]);
        (0..list.len()).filter(missing).collect()
    };
    let (gone, new) = (only(&a, &in_b), only(&b, &in_a));
    let last = |places: &[usize], length: usize| {
        places.len() <= 2 && places.iter().all(|at| at + EDGE >= length)
    };
    let common = |list: &[&str], left_out: &[usize]| -> Vec<String> {
        let kept = (0..list.len()).filter(|at| !left_out.contains(at));
        kept.map(|at| list[at].to_owned()).collect()
    };
    let cut = a.len() == limit && b.len() == limit;
    if cut && last(&gone, a.len()) && last(&new, b.len()) && common(&a, &gone) == common(&b, &new) {
        return Some("edge");
    }
    Some("other")
}

/// 0: first, 1: within 8, 2: anywhere.
fn hits(answer: &Value, right: &[String]) -> [usize; 3] {
    let place = words(answer)
        .iter()
        .position(|word| right.iter().any(|right| right == word));
    [1, 8, usize::MAX].map(|most| place.is_some_and(|place| place < most) as usize)
}

fn shuffled<T>(mut items: Vec<T>, seed: u64) -> Vec<T> {
    let mut state = seed;
    for last in (1..items.len()).rev() {
        // SplitMix64.
        state = state.wrapping_add(0x9e3779b97f4a7c15);
        let mut next = (state ^ (state >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        next = (next ^ (next >> 27)).wrapping_mul(0x94d049bb133111eb);
        items.swap(last, ((next ^ (next >> 31)) % (last as u64 + 1)) as usize);
    }
    items
}

fn allowed(path: &Path) -> Result<()> {
    let name = files::path_text(path)?.to_lowercase();
    // The folders of this computer may be called anything.
    let name = name.rsplit("build/").next().unwrap_or(&name);
    match KEPT_ASIDE.iter().find(|word| name.contains(*word)) {
        Some(word) => Err(format!("A set of {word} is not for comparisons").into()),
        None => Ok(()),
    }
}

fn pairs(path: &Path) -> Result<Vec<Item>> {
    allowed(path)?;
    let rows = json::read(path)?;
    let rows = rows.as_array().ok_or("A set is a list")?.iter();
    rows.map(|row| match (&row[0], &row[1]) {
        (Value::String(reading), Value::String(sentence)) => Ok(Item {
            reading: reading.clone(),
            right: vec![sentence.clone()],
        }),
        _ => Err("A set holds a reading and a sentence in each row".into()),
    })
    .collect()
}

fn set(root: &Path, name: &str, benchmark: Option<&str>, seed: u64) -> Result<Vec<Item>> {
    let training = "build/data/local-costs/training.json";
    Ok(match name {
        "sentences" => pairs(&root.join("build/quality/sentences/development.json"))?,
        "datasets" => {
            let path = root.join("build/quality/datasets/development.json");
            allowed(&path)?;
            let rows = json::read(&path)?;
            let rows = rows.as_array().ok_or("A set is a list")?.iter();
            rows.map(|row| {
                Ok(Item {
                    reading: json::text(row, "reading")?.into(),
                    right: vec![json::text(row, "surface")?.into()],
                })
            })
            .collect::<Result<_>>()?
        }
        "benchmark-v1" => {
            let path = Path::new(benchmark.ok_or("--benchmark FILE needed")?);
            allowed(path)?;
            let mut items = Vec::new();
            for line in files::read(path)?.lines() {
                let row: Value =
                    serde_json::from_str(line).map_err(|_| "A row of the set is not JSON")?;
                if !["train", "development"].contains(&json::text(&row, "split")?) {
                    continue;
                }
                let right = json::list(&row, "accepted")?.iter();
                items.push(Item {
                    reading: json::text(&row, "reading")?.into(),
                    right: right.filter_map(Value::as_str).map(str::to_owned).collect(),
                });
            }
            items
        }
        "training" => {
            let mut items = shuffled(pairs(&root.join(training))?, seed);
            items.truncate(20_000);
            items
        }
        "typing" => {
            let mut items = shuffled(pairs(&root.join(training))?, seed + 1);
            items.truncate(5_000);
            let mut seen = HashSet::new();
            let beginnings = items.iter().flat_map(|item| {
                let letters: Vec<char> = item.reading.chars().take(12).collect();
                (1..=letters.len()).map(move |n| letters[..n].iter().collect::<String>())
            });
            beginnings
                .filter(|reading| seen.insert(reading.clone()))
                .map(|reading| Item {
                    reading,
                    right: Vec::new(),
                })
                .collect()
        }
        _ => return Err(format!("Unknown set: {name}").into()),
    })
}

#[derive(Default)]
struct Outcome {
    lists: usize,
    kinds: BTreeMap<&'static str, usize>,
    /// Of the reference and the candidate.
    hits: [[usize; 3]; 2],
    differences: Vec<Value>,
}

fn compared(
    configurations: [&Path; 2],
    items: &[Item],
    limit: usize,
    jobs: usize,
) -> Result<Outcome> {
    let (next, outcome) = (AtomicUsize::new(0), Mutex::new(Outcome::default()));
    let job = || -> Result<()> {
        let [mut reference, mut candidate] = {
            let [one, other] = configurations;
            [Worker::start(one)?, Worker::start(other)?]
        };
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(at) else {
                return Ok(());
            };
            let one = reference.ask(&item.reading, limit)?;
            let other = candidate.ask(&item.reading, limit)?;
            let kind = difference(&one, &other, limit);
            let mut outcome = outcome.lock().map_err(|_| "A comparison failed")?;
            outcome.lists += 1;
            if !item.right.is_empty() {
                for (sum, answer) in outcome.hits.iter_mut().zip([&one, &other]) {
                    for (sum, hit) in sum.iter_mut().zip(hits(answer, &item.right)) {
                        *sum += hit;
                    }
                }
            }
            if let Some(kind) = kind {
                *outcome.kinds.entry(kind).or_default() += 1;
                let right = item.right.first();
                outcome.differences.push(json!({"kind": kind, "reading": item.reading, "right": right, "reference": one, "candidate": other}));
            }
        }
    };
    std::thread::scope(|scope| {
        let running: Vec<_> = (0..jobs).map(|_| scope.spawn(job)).collect();
        running.into_iter().try_for_each(|job| {
            job.join()
                .unwrap_or_else(|_| Err("A comparison failed".into()))
        })
    })?;
    outcome
        .into_inner()
        .map_err(|_| Failure::from("A comparison failed"))
}

/// What of the rule is not met.
fn judged(rule: &Value, sets: &[(String, Outcome)]) -> Vec<String> {
    let mut problems = Vec::new();
    let lists: usize = sets.iter().map(|(_, outcome)| outcome.lists).sum();
    let count = |kind: &str| -> usize {
        let of_kind = |(_, outcome): &(String, Outcome)| match kind {
            "different" => outcome.differences.len(),
            _ => outcome.kinds.get(kind).copied().unwrap_or(0),
        };
        sets.iter().map(of_kind).sum()
    };
    for (kind, most) in rule["most"].as_object().into_iter().flatten() {
        let (found, most) = (count(kind), most.as_f64().unwrap_or(0.0));
        if found as f64 > most * lists as f64 {
            problems.push(format!(
                "{kind}: {found} of {lists}, at most {most} of them"
            ));
        }
    }
    for (name, outcome) in sets {
        let [reference, candidate] = outcome.hits;
        for (place, (one, other)) in ["first", "within 8", "listed"]
            .iter()
            .zip(reference.iter().zip(candidate))
        {
            if other < *one {
                problems.push(format!("{name}: {place} {other}, the reference {one}"));
            }
        }
    }
    problems
}

pub fn run(root: &Path, arguments: &[String]) -> Result<()> {
    let valued = ["--benchmark", "--sets", "--jobs", "--output", "--most"];
    let options = Options::parse(arguments, &valued, &[], 2)?;
    let configurations = [0, 1].map(|at| Path::new(&options.rest[at]));
    let number = |name: &str, otherwise: usize| match options.value(name) {
        None => Ok(otherwise),
        Some(value) => value
            .parse()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| Failure::usage(format!("{name} needs a number"))),
    };
    let (jobs, most) = (number("--jobs", 1)?, number("--most", usize::MAX)?);
    let rule = json::read(&root.join(RULE))?;
    let whole = |field: &str| rule[field].as_u64().ok_or(format!("{RULE}: no {field}"));
    let (limit, seed) = (whole("limit")? as usize, whole("seed")?);
    let known = json::object(&rule["sets"])?.keys().map(String::as_str);
    let names: Vec<&str> = match options.value("--sets") {
        Some(names) => names.split(',').collect(),
        None => known.collect(),
    };
    let mut sets = Vec::new();
    for name in names {
        let mut items = set(root, name, options.value("--benchmark"), seed)?;
        items.truncate(most);
        let outcome = compared(configurations, &items, limit, jobs)?;
        println!(
            "{name}: {} lists, different {} {:?}, first/within 8/listed {:?} and {:?}",
            outcome.lists,
            outcome.differences.len(),
            outcome.kinds,
            outcome.hits[0],
            outcome.hits[1]
        );
        sets.push((name.to_owned(), outcome));
    }
    let problems = judged(&rule, &sets);
    if let Some(output) = options.value("--output") {
        let mut report = Map::new();
        for (name, outcome) in &sets {
            report.insert(
                name.clone(),
                json!({"lists": outcome.lists, "kinds": outcome.kinds, "reference": outcome.hits[0], "candidate": outcome.hits[1], "differences": outcome.differences}),
            );
        }
        let report = json!({"rule": rule, "sets": report, "problems": problems});
        files::write(Path::new(output), json::one_line(&report))?;
    }
    if problems.is_empty() {
        println!("The rule is met");
        return Ok(());
    }
    Err(problems.join("\n").into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{arguments, repository, Folder};

    fn answer(words: &[&str]) -> Value {
        let phrases: Vec<Value> = words.iter().map(|word| json!([[1, word]])).collect();
        let origins = vec!["search"; words.len()];
        let mut doubts = vec![json!(0.5); words.len()];
        doubts[0] = Value::Null;
        json!({"surfaces": words, "phrases": phrases, "origins": origins, "doubts": doubts, "doubted": [], "decoder": ["x"]})
    }

    #[test]
    fn differences_have_a_kind() {
        let kind = |b: &[&str]| difference(&answer(&["a", "b", "c", "d", "e", "f"]), &answer(b), 6);
        assert_eq!(kind(&["a", "b", "c", "d", "e", "f"]), None);
        assert_eq!(kind(&["a", "c", "b", "d", "f", "e"]), Some("swapped"));
        assert_eq!(kind(&["a", "c", "d", "b", "e", "f"]), Some("moved"));
        assert_eq!(kind(&["b", "a", "c", "d", "e", "f"]), Some("first"));
        assert_eq!(kind(&["a", "b", "c", "d", "e", "g"]), Some("edge"));
        assert_eq!(kind(&["a", "b", "c", "d", "g", "h"]), Some("edge"));
        assert_eq!(kind(&["g", "a", "b", "c", "d", "e"]), Some("other"));
        assert_eq!(kind(&["a", "b", "c", "g", "h", "i"]), Some("other"));
        assert_eq!(kind(&["a", "b", "c", "d", "e"]), Some("other"));
        // Short lists were not cut.
        let short = difference(&answer(&["a", "b"]), &answer(&["a", "c"]), 6);
        assert_eq!(short, Some("other"));
        let whole = answer(&["a", "b"]);
        for (field, value) in [
            ("decoder", json!(["y"])),
            ("phrases", json!([[[1, "a"]], [[2, "b"]]])),
            ("origins", json!(["search", "number"])),
            ("doubts", json!([null, 0.6])),
            ("doubted", json!([1])),
            ("ranking", json!("opening")),
        ] {
            let mut other = whole.clone();
            other[field] = value;
            assert_eq!(difference(&whole, &other, 6), Some("other"), "{field}");
        }
    }

    #[test]
    fn the_rule_that_was_written_down_is_applied() {
        let rule = json::read(&repository().join(RULE)).unwrap();
        let outcome = |kind: &'static str, count: usize, hits: [[usize; 3]; 2]| {
            let outcome = Outcome {
                lists: 1000,
                kinds: [(kind, count)].into(),
                differences: vec![Value::Null; count],
                hits,
            };
            judged(&rule, &[("a".into(), outcome)]).len()
        };
        let same = [[5, 6, 7]; 2];
        assert_eq!(outcome("swapped", 5, same), 0);
        // Of all kinds, and of its own.
        assert_eq!(outcome("swapped", 6, same), 2);
        assert_eq!(outcome("edge", 1, same), 0);
        assert_eq!(outcome("edge", 2, same), 1);
        for kind in ["first", "moved", "other"] {
            assert_eq!(outcome(kind, 1, same), 1, "{kind}");
        }
        assert_eq!(outcome("swapped", 0, [[5, 6, 7], [6, 6, 7]]), 0);
        assert_eq!(outcome("swapped", 0, [[5, 6, 7], [9, 5, 6]]), 2);
    }

    #[test]
    fn sets_kept_aside_are_never_opened() {
        let folder = Folder::new();
        for name in [
            "build/holdout.json",
            "build/Fresh-Holdout-2.json",
            "build/datasets/release.json",
            "build/reserve/a.json",
            "build/external.json",
        ] {
            folder.write(name, "[]");
            assert!(pairs(&folder.path(name)).is_err(), "{name}");
        }
        let row = |split: &str| json!({"split": split, "reading": split, "accepted": ["x"]});
        let rows = ["train", "holdout", "development", "new"].map(|split| row(split).to_string());
        folder.write("build/b.jsonl", rows.join("\n"));
        let benchmark = folder.path("build/b.jsonl");
        let items = set(folder.root(), "benchmark-v1", benchmark.to_str(), 1).unwrap();
        let readings: Vec<_> = items.iter().map(|item| item.reading.as_str()).collect();
        assert_eq!(readings, ["train", "development"]);
    }

    #[cfg(unix)]
    #[test]
    fn both_are_asked_the_same_in_the_same_order() {
        let folder = Folder::new();
        let program = |name: &str, answer: &Value| {
            let script = format!("while read line; do echo 'OREOREIME:{answer}'; done");
            let config = json!({"executable": "/bin/sh", "arguments": ["-c", script]});
            folder.write(name, config.to_string());
            folder.path(name)
        };
        let one = program("one", &answer(&["a", "b", "c"]));
        let other = program("other", &answer(&["a", "c", "b"]));
        let row = |right: &str| json!(["よみ", right]);
        let rows = json!([row("a"), row("b"), row("x")]).to_string();
        folder.write("build/quality/sentences/development.json", rows);
        let items = set(folder.root(), "sentences", None, 1).unwrap();
        let outcome = compared([&one, &other], &items, 3, 2).unwrap();
        assert_eq!((outcome.lists, outcome.kinds["swapped"]), (3, 3));
        assert_eq!(outcome.hits, [[1, 2, 2]; 2]);
        let gone = program("gone", &Value::Null);
        folder.write(
            "gone",
            r#"{"executable": "/usr/bin/true", "arguments": []}"#,
        );
        assert!(compared([&one, &gone], &items, 3, 1).is_err());
        assert!(run(folder.root(), &arguments(&["one"])).is_err());
    }
}
