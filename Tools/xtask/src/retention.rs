//! Whether `"retention": "reserved"` may be the default: the two workers asked
//! the same, and judged by a rule that was committed before anything was
//! measured (Data/quality/retention-default-check.json, docs/rust-arrange.md).
//! By hand: it needs the real data. Measured once.
use crate::engines::{drawn, words, Item, Worker};
use crate::failure::{Failure, Result};
use crate::options::Options;
use crate::{files, json};
use serde_json::{json, Map, Value};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const RULE: &str = "Data/quality/retention-default-check.json";
/// Asked first, until the worker ranks: in no set, so none of them is cached.
const WARM: &str = "ゐゑゐゑ";

/// Until the character model and the judge are open, a worker answers from the
/// dictionary alone. That is not what is compared.
fn ready(worker: &mut Worker) -> Result<()> {
    for _ in 0..600 {
        let answer = worker.send(&json!({"reading": WARM, "limit": 1, "trace": true}))?;
        if answer.get("ranking").is_none() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Err("A worker did not begin to rank".into())
}

/// The reading in katakana, as the engine makes it (`python::katakana`).
fn katakana(reading: &str) -> String {
    let shifted = |c: char| char::from_u32(u32::from(c) + 0x60).unwrap_or(c);
    let each = reading.chars().map(|c| match c {
        'ぁ'..='ゖ' => shifted(c),
        _ => c,
    });
    each.collect()
}

/// What the app sees of a list that it asks for SEEN candidates: those
/// candidates with their phrases, and which of them are left out while typing.
fn seen(answer: &Value, most: usize) -> Value {
    let first = |field: &str| -> Value {
        let list = answer[field].as_array().into_iter().flatten();
        list.take(most).cloned().collect()
    };
    let doubted = answer["doubted"].as_array().map(|places| {
        let places = places
            .iter()
            .filter(|at| at.as_u64().is_some_and(|at| at < most as u64));
        places.cloned().collect::<Vec<_>>()
    });
    json!({"surfaces": first("surfaces"), "phrases": first("phrases"), "doubted": doubted})
}

fn listed(answer: &Value, right: &[String]) -> bool {
    words(answer)
        .iter()
        .any(|word| right.iter().any(|right| right == word))
}

fn milliseconds(answer: &Value) -> Result<f64> {
    let time = answer["timings"]["rank"].as_f64();
    time.ok_or_else(|| Failure::from("An answer has no time of ranking"))
}

/// The time below which this share of them are: the same place as in
/// `oreoreime-corpus arrange --bench`.
fn quantile(times: &mut [f64], share: f64) -> f64 {
    times.sort_by(f64::total_cmp);
    let place = ((times.len() as f64 * share).ceil() as usize).saturating_sub(1);
    times.get(place).copied().unwrap_or(0.0)
}

#[derive(Default)]
struct Outcome {
    lists: usize,
    /// Of the reference and the candidate.
    listed: [usize; 2],
    without_katakana: [usize; 2],
    times: [Vec<f64>; 2],
    different: Vec<Value>,
    lost: Vec<Value>,
}

fn asked(configurations: [&Path; 2], items: &[Item], rule: &Value, jobs: usize) -> Result<Outcome> {
    let limit = rule["limit"].as_u64().ok_or("The rule has no limit")?;
    let most = rule["seen"].as_u64().ok_or("The rule has no seen")? as usize;
    let (next, outcome) = (AtomicUsize::new(0), Mutex::new(Outcome::default()));
    let job = || -> Result<()> {
        let mut workers = configurations.map(Worker::start);
        let [Ok(reference), Ok(candidate)] = &mut workers else {
            return Err("A worker did not start".into());
        };
        ready(reference)?;
        ready(candidate)?;
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(at) else {
                return Ok(());
            };
            let request = json!({"reading": item.reading, "limit": limit, "timed": true});
            let answers = [reference.send(&request)?, candidate.send(&request)?];
            let times = [milliseconds(&answers[0])?, milliseconds(&answers[1])?];
            let kana = katakana(&item.reading);
            let mut outcome = outcome.lock().map_err(|_| "A comparison failed")?;
            outcome.lists += 1;
            for (side, answer) in answers.iter().enumerate() {
                outcome.times[side].push(times[side]);
                if !words(answer).contains(&kana.as_str()) {
                    outcome.without_katakana[side] += 1;
                }
                if !item.right.is_empty() && listed(answer, &item.right) {
                    outcome.listed[side] += 1;
                }
            }
            let [one, other] = &answers;
            if seen(one, most) != seen(other, most) {
                let shown = [seen(one, most), seen(other, most)];
                outcome.different.push(
                    json!({"reading": item.reading, "reference": shown[0], "candidate": shown[1]}),
                );
            }
            if !item.right.is_empty() && listed(one, &item.right) && !listed(other, &item.right) {
                outcome
                    .lost
                    .push(json!({"reading": item.reading, "right": item.right}));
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

/// What of the rule is not met, and the numbers that were judged.
fn judged(rule: &Value, sets: &mut [(String, Outcome)]) -> (Vec<String>, Value) {
    let mut problems = Vec::new();
    let different: usize = sets.iter().map(|(_, o)| o.different.len()).sum();
    if different > 0 {
        problems.push(format!("{different} lists differ in what the app sees"));
    }
    for (name, outcome) in sets.iter() {
        let [reference, candidate] = outcome.listed;
        if candidate < reference {
            problems.push(format!(
                "{name}: {candidate} right answers listed, the reference {reference}"
            ));
        }
    }
    let without: usize = sets.iter().map(|(_, o)| o.without_katakana[1]).sum();
    if without > 0 {
        problems.push(format!(
            "{without} lists of the candidate without the katakana"
        ));
    }
    let share = rule["time"]["quantile"].as_f64().unwrap_or(0.95);
    let ratio = rule["time"]["at most"].as_f64().unwrap_or(1.0);
    let p95 = [0, 1].map(|side| {
        let mut all: Vec<f64> = sets
            .iter()
            .flat_map(|(_, o)| o.times[side].clone())
            .collect();
        quantile(&mut all, share)
    });
    if p95[1] > ratio * p95[0] {
        problems.push(format!(
            "ranking p95 {:.3} ms, at most {ratio} times {:.3} ms",
            p95[1], p95[0]
        ));
    }
    let numbers = json!({"different": different, "without katakana": without, "p95 ms": p95});
    (problems, numbers)
}

pub fn run(root: &Path, arguments: &[String]) -> Result<()> {
    let options = Options::parse(arguments, &["--jobs", "--output"], &[], 2)?;
    let configurations = [0, 1].map(|at| Path::new(&options.rest[at]));
    let jobs = match options.value("--jobs") {
        None => 1,
        Some(value) => value
            .parse()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| Failure::usage("--jobs needs a number"))?,
    };
    let rule = json::read(&root.join(RULE))?;
    let mut sets = Vec::new();
    for (name, set) in json::object(&rule["sets"])? {
        let items = drawn(root, set)?;
        if items.iter().any(|item| item.reading == WARM) {
            return Err(format!("{name} has {WARM}").into());
        }
        let outcome = asked(configurations, &items, &rule, jobs)?;
        println!(
            "{name}: {} lists, {} differ in what the app sees, listed {:?}, without katakana {:?}",
            outcome.lists,
            outcome.different.len(),
            outcome.listed,
            outcome.without_katakana
        );
        sets.push((name.clone(), outcome));
    }
    let (problems, numbers) = judged(&rule, &mut sets);
    println!("{numbers}");
    if let Some(output) = options.value("--output") {
        let mut report = Map::new();
        for (name, o) in &sets {
            report.insert(name.clone(), json!({"lists": o.lists, "listed": o.listed, "without katakana": o.without_katakana, "different": o.different, "lost": o.lost}));
        }
        let report =
            json!({"rule": rule, "sets": report, "numbers": numbers, "problems": problems});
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
    use crate::testing::{repository, Folder};

    fn answer(words: &[&str], doubted: &[usize], rank: f64) -> Value {
        let phrases: Vec<Value> = words.iter().map(|word| json!([[1, word]])).collect();
        json!({"surfaces": words, "phrases": phrases, "doubted": doubted, "timings": {"rank": rank}})
    }

    #[test]
    fn only_what_the_app_sees_counts() {
        let one = answer(&["a", "b", "c", "d"], &[1, 3], 1.0);
        assert_eq!(
            seen(&one, 2),
            seen(&answer(&["a", "b", "x", "y"], &[1], 2.0), 2)
        );
        assert_ne!(
            seen(&one, 2),
            seen(&answer(&["b", "a", "c", "d"], &[1, 3], 1.0), 2)
        );
        assert_ne!(
            seen(&one, 2),
            seen(&answer(&["a", "b", "c", "d"], &[0, 3], 1.0), 2)
        );
        let mut phrases = one.clone();
        phrases["phrases"][1] = json!([[2, "b"]]);
        assert_ne!(seen(&one, 2), seen(&phrases, 2));
        assert_eq!(seen(&one, 1), seen(&phrases, 1));
        assert_eq!(katakana("かゔゖーa"), "カヴヶーa");
    }

    #[test]
    fn the_rule_that_was_committed_is_applied() {
        let rule = json::read(&repository().join(RULE)).unwrap();
        assert_eq!(
            (rule["limit"].as_u64(), rule["seen"].as_u64()),
            (Some(100), Some(30))
        );
        let outcome = |listed, without, times: [f64; 2]| Outcome {
            lists: 20,
            listed,
            without_katakana: [3, without],
            times: times.map(|time| vec![time; 20]),
            ..Default::default()
        };
        let problems = |mut outcome: Outcome, different: usize| {
            outcome.different = vec![Value::Null; different];
            judged(&rule, &mut [("a".into(), outcome)]).0.len()
        };
        assert_eq!(problems(outcome([5, 5], 0, [1.0, 1.1]), 0), 0);
        assert_eq!(problems(outcome([5, 6], 0, [1.0, 0.5]), 0), 0);
        assert_eq!(problems(outcome([5, 5], 0, [1.0, 1.0]), 1), 1);
        assert_eq!(problems(outcome([5, 4], 0, [1.0, 1.0]), 0), 1);
        assert_eq!(problems(outcome([5, 5], 1, [1.0, 1.0]), 0), 1);
        assert_eq!(problems(outcome([5, 5], 0, [1.0, 1.11]), 0), 1);
        let mut times = [1.0; 20].to_vec();
        times[19] = 9.0;
        assert_eq!(quantile(&mut times, 0.95), 1.0);
        times[18] = 9.0;
        assert_eq!(quantile(&mut times, 0.95), 9.0);
    }

    #[cfg(unix)]
    #[test]
    fn both_are_asked_the_same_and_the_set_is_the_one_that_was_drawn() {
        let folder = Folder::new();
        let program = |name: &str, answer: &Value| {
            let script = format!("while read line; do echo 'OREOREIME:{answer}'; done");
            let config = json!({"executable": "/bin/sh", "arguments": ["-c", script]});
            folder.write(name, config.to_string());
            folder.path(name)
        };
        let one = program("one", &answer(&["あ", "ア", "b"], &[2], 1.0));
        let other = program("other", &answer(&["あ", "ア", "c"], &[], 1.0));
        let rows = json!([["あ", "b"], ["あ", null]]).to_string();
        folder.write("build/drawn.json", &rows);
        let items = drawn(folder.root(), &json!({"file": "build/drawn.json", "sha256": files::sha256(&folder.path("build/drawn.json")).unwrap()})).unwrap();
        let rule = json!({"limit": 100, "seen": 2});
        let outcome = asked([&one, &other], &items, &rule, 2).unwrap();
        assert_eq!(
            (outcome.lists, outcome.listed, outcome.without_katakana),
            (2, [1, 0], [0, 0])
        );
        assert_eq!((outcome.different.len(), outcome.lost.len()), (0, 1));
        let rule = json!({"limit": 100, "seen": 3});
        assert_eq!(
            asked([&one, &other], &items, &rule, 1)
                .unwrap()
                .different
                .len(),
            2
        );
        let other = json!({"file": "build/drawn.json", "sha256": "0".repeat(64)});
        assert!(drawn(folder.root(), &other).is_err());
    }
}
