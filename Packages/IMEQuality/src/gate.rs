//! A check for every change, where there is no engine: answers that the engine once
//! gave go through the parts of the app, and nothing may get worse.
use crate::{
    collect::{collect, Options},
    error::{about, refused, Error, Result},
    evaluate::{self, Judge, SHOWN},
    hash, importers, object, paths,
    probe::{Answers, Probe, Setting},
    store::{Source, Store},
    value::{Map, Value},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
};

const FOLDER: &str = "Tests/Fixtures/quality-gate";
/// The app starts with 30 candidates, and asks for more when few of them can be used.
const KEPT: usize = 60;
const INPUTS: usize = 200;
const MODES: [&str; 2] = ["suggestion", "conversion"];

fn options() -> Options {
    Options {
        limit: KEPT as i64,
        modes: MODES.to_vec(),
        retries: 0,
        timeout: 30.0,
        ..Options::default()
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// The inputs of a dataset and what it is called.
pub type Dataset = (Vec<Value>, Value);

/// The files, and what reads and makes them.
pub struct Gate<'a> {
    root: &'a Path,
    folder: PathBuf,
    dataset: &'a dyn Fn(&str) -> Result<Dataset>,
}

/// An input with what was recorded for it.
struct Recorded {
    about: Value,
    found: HashMap<String, Value>,
}

impl<'a> Gate<'a> {
    pub fn new(root: &'a Path, dataset: &'a dyn Fn(&str) -> Result<Dataset>) -> Self {
        Self {
            root,
            folder: root.join(FOLDER),
            dataset,
        }
    }

    fn answers(&self) -> PathBuf {
        self.folder.join("engine.jsonl")
    }

    fn expected(&self) -> PathBuf {
        self.folder.join("expected.json")
    }

    /// The probe itself, with the recorded answers.
    pub fn probe(&self) -> impl Fn(Arc<AtomicBool>) -> Result<Probe> + Sync + use<> {
        let (root, answers) = (self.root.to_path_buf(), self.answers());
        move |stop| {
            let setting = Setting {
                timeout: options().timeout,
                recorded: Some(&answers),
                engine: None,
                stop,
            };
            Probe::start(&root, setting)
        }
    }

    fn read(&self) -> Result<Recorded> {
        let bytes = paths::limited(self.root, &self.answers(), paths::MAX_FILE)?;
        let damaged = || Error::Refused("engine.jsonl: damaged".into());
        let text = std::str::from_utf8(&bytes).map_err(|_| damaged())?;
        let lines = text.lines().map(|line| Value::parse(line.as_bytes()));
        let mut lines = lines
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| damaged())?;
        if lines.is_empty() {
            return Err(damaged());
        }
        let about = lines.remove(0);
        let count = lines.len();
        let mut found = HashMap::new();
        for line in lines {
            let candidates = line["candidates"].items().len();
            let id = line["id"]
                .as_str()
                .filter(|_| candidates > 0)
                .ok_or_else(damaged)?;
            found.insert(id.to_owned(), line["candidates"].clone());
        }
        if about["version"].as_int() != Some(evaluate::VERSION)
            || count == 0
            || found.len() != count
        {
            return Err(damaged());
        }
        Ok(Recorded { about, found })
    }

    /// What the app makes of the recorded answers now.
    fn replay<P: Answers>(
        &self,
        probe: impl Fn(Arc<AtomicBool>) -> Result<P> + Sync,
    ) -> Result<Value> {
        let recorded = self.read()?;
        let name = text(&recorded.about["dataset"]);
        let whole = (self.dataset)(name)?;
        let ours = |record: &&Value| recorded.found.contains_key(text(&record["id"]));
        let mut records: Vec<Value> = whole.0.iter().filter(ours).cloned().collect();
        if records.len() != recorded.found.len() || records.iter().any(evaluate::held_out) {
            return refused(format!("engine.jsonl: not from {name}, or held out"));
        }
        let answers = self.answers();
        let engine = hash::file(&answers).map_err(about(&answers))?;
        let prints = crate::candidate::FINGERPRINTS.iter().map(|name| {
            let print = if *name == "engine" {
                engine.as_str()
            } else {
                "recorded"
            };
            ((*name).to_owned(), print)
        });
        let store = Store::in_memory()?;
        importers::repository(&store, self.root)?;
        let (source, _) = store.add_source(&Source {
            name: "gate",
            sha256: &engine,
            kind: "synthetic",
            license: "MIT",
            origin: "benchmark",
            publishable: true,
        })?;
        for record in &mut records {
            // What it is the beginning of may not be among them.
            record.set("prefix_of", Value::Null);
        }
        store.add_inputs(source, &records)?;
        let options = options();
        let manifest = object! {"inputs": records.len(), "options": options.shaping()};
        let manifest = store.add_manifest("run", &manifest)?;
        store.start_run("gate", &prints.collect::<Map>().into(), None, &manifest)?;
        collect(&store, "gate", &records, &options, probe, |_, _, _| {})?;
        let only: HashSet<String> = recorded.found.keys().cloned().collect();
        let mut value = evaluate::measure(&store, "gate", &whole, Some(&only))?.without(&["id"]);
        // The same each time, for whoever reads the difference.
        let mut run = value["run"].clone();
        run.set("created", "");
        value.set("run", run);
        Ok(evaluate::sealed(value))
    }

    /// What was measured, and how it compares with what is expected.
    pub fn check<P: Answers>(
        &self,
        probe: impl Fn(Arc<AtomicBool>) -> Result<P> + Sync,
    ) -> Result<(Value, Value)> {
        let old = evaluate::load(self.root, &self.expected())?;
        let new = self.replay(probe)?;
        if new["inputs"].items().any(failed) {
            return refused("the app gave no answer for some inputs, so nothing was checked");
        }
        let result = judge(&old, &new)?;
        Ok((new, result))
    }

    /// By hand only. What is written is reviewed like any other change.
    pub fn record<P: Answers>(
        &self,
        store: &Store,
        run: &str,
        name: &str,
        probe: impl Fn(Arc<AtomicBool>) -> Result<P> + Sync,
        ci: bool,
    ) -> Result<Value> {
        if ci {
            return Err(Error::Unsafe(
                "CI does not record what it checks against".into(),
            ));
        }
        let dataset = (self.dataset)(name)?;
        let value = evaluate::measure(store, run, &dataset, None)?;
        if !evaluate::whole(&value) {
            return refused(format!("{run}: failed or was stopped"));
        }
        let whole = dataset
            .0
            .iter()
            .filter(|item| text(&item["unfinished"]).is_empty());
        let chosen = choose(&value, &whole.map(|item| text(&item["id"])).collect());
        if chosen.is_empty() {
            return refused(format!(
                "{run}: has no answers of the engine alone; collect with all modes"
            ));
        }
        let made_by = ["engine", "model", "dictionary", "profile"]
            .iter()
            .map(|part| ((*part).to_owned(), &value["fingerprints"][*part]));
        let about = object! {"version": evaluate::VERSION, "dataset": name, "made_by": made_by.collect::<Map>()};
        let lines = std::iter::once(&about).chain(&chosen);
        let lines: String = lines.map(|line| line.canonical() + "\n").collect();
        paths::put(&self.answers(), lines.as_bytes())?;
        let expected = self.replay(probe)?;
        if expected["inputs"].items().any(failed) {
            return refused("the app gave no answer for some inputs");
        }
        paths::put(&self.expected(), in_lines(&expected).as_bytes())?;
        let known = Judge::new(&value["labels"]);
        let ids: HashMap<&str, &Value> = chosen
            .iter()
            .map(|item| (text(&item["id"]), &item["candidates"]))
            .collect();
        let wrong = value["inputs"].items().filter(|item| {
            ids.get(text(&item["id"])).is_some_and(|words| {
                words
                    .items()
                    .any(|word| known.of(item, word) == Some("wrong"))
            })
        });
        Ok(object! {"inputs": chosen.len(), "known_wrong": wrong.count()})
    }
}

fn failed(item: &Value) -> bool {
    item["failed"].as_bool() == Some(true)
}

/// First what exclusions are about, then something of every category. Nothing that is
/// held out: these answers are there for everybody to see. `whole` are the inputs
/// without letters left over, which would be converted by another reading.
fn choose(value: &Value, whole: &HashSet<&str>) -> Vec<Value> {
    let judge = Judge::new(&value["labels"]);
    let mut items: Vec<&Value> = value["inputs"].items().collect();
    items.sort_by_cached_key(|item| item["id"].digest());
    let mut wrong = Vec::new();
    let mut groups: BTreeMap<&str, std::collections::VecDeque<Value>> = BTreeMap::new();
    for item in items {
        let seen = item["lists"]["diagnostic/ranked"].items();
        if evaluate::held_out(item) || !whole.contains(text(&item["id"])) || seen.len() == 0 {
            continue;
        }
        let words = item["words"].as_list().unwrap_or_default();
        let candidates: Vec<&Value> = seen
            .take(KEPT)
            .filter_map(|at| words.get(at.as_int()? as usize))
            .collect();
        let has_wrong = candidates
            .iter()
            .any(|word| judge.of(item, word) == Some("wrong"));
        let chosen = object! {"id": &item["id"], "reading": &item["reading"], "candidates": candidates.into_iter().collect::<Value>()};
        if has_wrong {
            wrong.push(chosen);
        } else {
            groups
                .entry(text(&item["category"]))
                .or_default()
                .push_back(chosen);
        }
    }
    wrong.truncate(INPUTS / 2);
    while wrong.len() < INPUTS && groups.values().any(|group| !group.is_empty()) {
        for group in groups.values_mut() {
            if wrong.len() < INPUTS {
                wrong.extend(group.pop_front());
            }
        }
    }
    wrong
}

/// A candidate known to be wrong stays so when its exclusion is deleted, and a right
/// one when its entry is. Where both are said, it is not taken away.
fn together(old: &Value, new: &Value) -> Value {
    let pairs = |name: &str| -> BTreeSet<Vec<&str>> {
        let rows = old[name].items().chain(new[name].items());
        rows.map(|row| row.items().map(text).collect()).collect()
    };
    let (right, contains) = (pairs("right"), pairs("contains"));
    let wrong: BTreeSet<Vec<&str>> = pairs("wrong").difference(&right).cloned().collect();
    let mut other = pairs("other");
    other.retain(|row| {
        let key = row[..2].to_vec();
        !right.contains(&key) && !wrong.contains(&key)
    });
    let rows = |rows: BTreeSet<Vec<&str>>| rows.into_iter().collect::<Value>();
    object! {"right": rows(right), "wrong": rows(wrong), "contains": rows(contains), "other": rows(other)}
}

/// Stricter than comparing two runs: nothing here happens by chance.
fn judge(old: &Value, new: &Value) -> Result<Value> {
    let labels = together(&old["labels"], &new["labels"]);
    let mut result = evaluate::compare(old, new, Some(&labels))?;
    let mut reasons: Vec<Value> = result["regressions"].items().cloned().collect();
    for (name, words) in [
        ("right", "accepted"),
        ("wrong", "excluded"),
        ("contains", "excluded"),
    ] {
        let has = |name: &str, row: &Value| new["labels"][name].items().any(|other| other == row);
        // What was excluded may turn out to be right, and then says so.
        let gone: Vec<&Value> = old["labels"][name]
            .items()
            .filter(|row| !has(name, row) && (name == "right" || !has("right", row)))
            .collect();
        if !gone.is_empty() {
            let pair = |row: &&Value| row.items().map(text).collect::<Vec<_>>().join(" → ");
            let first: Vec<String> = gone.iter().take(5).map(pair).collect();
            let count = gone.len();
            let first = first.join(", ");
            reasons.push(format!("{count} candidates are no longer {words}: {first}").into());
        }
    }
    for mode in MODES {
        let place = format!("{mode}/{SHOWN}");
        for (name, more) in [
            ("recall@8", true),
            ("recall@100", true),
            ("empty", false),
            ("short", false),
            ("false_rejection", false),
        ] {
            let [before, after] = ["baseline", "measured"].map(|side| {
                let all = &result[side]["metrics"]["open"]["places"][place.as_str()]["all"];
                all[name]["part"].as_int().unwrap_or(0)
            });
            if after != before && (after > before) != more {
                reasons.push(format!("{mode}: {name} is {after} instead of {before}").into());
            }
        }
    }
    result.set("passed", reasons.is_empty());
    result.set("regressions", reasons);
    Ok(result)
}

/// One line for each input and each label, so that a difference can be read.
fn in_lines(value: &Value) -> String {
    fn block(item: &Value, depth: usize) -> String {
        match item {
            Value::List(list) if !list.is_empty() => {
                let lines: Vec<String> = list.iter().map(Value::canonical).collect();
                format!("[\n{}\n]", lines.join(",\n"))
            }
            Value::Map(map) if !map.0.is_empty() && depth > 0 => {
                let mut pairs: Vec<_> = map.0.iter().collect();
                pairs.sort_by(|one, other| one.0.cmp(&other.0));
                let lines: Vec<String> = pairs
                    .iter()
                    .map(|(name, part)| {
                        format!(
                            "{}: {}",
                            Value::from(name).canonical(),
                            block(part, depth - 1)
                        )
                    })
                    .collect();
                format!("{{\n{}\n}}", lines.join(",\n"))
            }
            other => other.canonical(),
        }
    }
    block(value, 2) + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::Typed;
    use std::{fs, sync::OnceLock};

    /// Made and compared once, instead of a second for every test.
    fn dataset(name: &str) -> Result<Dataset> {
        static MADE: OnceLock<Dataset> = OnceLock::new();
        assert_eq!(name, "benchmark-v1");
        let made = || evaluate::dataset(&paths::root().unwrap(), name).unwrap();
        Ok(MADE.get_or_init(made).clone())
    }

    type Change<'a> = &'a (dyn Fn(&str, Vec<String>) -> Option<Vec<String>> + Sync);

    /// Shows what the committed file expects, unless `change` says otherwise.
    struct App<'a>(&'a Value, Change<'a>);

    impl Answers for App<'_> {
        fn ask(&mut self, id: &str, _: Typed, _: &[&str], _: i64) -> Result<Value> {
            let item = self.0["inputs"]
                .items()
                .find(|item| text(&item["id"]) == id)
                .unwrap();
            let words = item["words"].as_list().unwrap();
            let seen = item["lists"].pairs().map(|(place, seen)| {
                let (mode, stage) = place.split_once('/').unwrap();
                let seen = seen.items().map(|at| text(&words[at.as_int().unwrap() as usize]).to_owned());
                let seen: Vec<String> = seen.collect();
                let seen = if stage == "presented" { (self.1)(id, seen) } else { Some(seen) };
                let mut one = object! {"stage": stage, "mode": mode, "limit": 60usize};
                one.set("error", if seen.is_none() { Value::from("no answer") } else { Value::Null });
                let candidate = |word| object! {"reading": &item["reading"], "surface": word, "origin": "made-up"};
                one.set("candidates", seen.unwrap_or_default().into_iter().map(candidate).collect::<Value>());
                one
            });
            Ok(
                object! {"id": id, "reading": &item["reading"], "unfinished": "", "observations": seen.collect::<Value>()},
            )
        }
    }

    fn expected() -> Value {
        let root = paths::root().unwrap();
        evaluate::load(&root, &root.join(FOLDER).join("expected.json")).unwrap()
    }

    fn check(change: Change) -> Result<Value> {
        let (root, expected) = (paths::root().unwrap(), expected());
        let gate = Gate::new(&root, &dataset);
        gate.check(|_| Ok(App(&expected, change)))
            .map(|(_, result)| result)
    }

    fn passed(result: &Value) -> bool {
        result["passed"].as_bool().unwrap()
    }

    fn some(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn as_expected() {
        let result = check(&|_, words| Some(words)).unwrap();
        assert!(passed(&result), "{}", result["regressions"].line());
        assert_eq!(result["conditions"]["changed"].line(), "[]");
    }

    /// Changes only what is shown for one input.
    fn changed(item: &Value, change: impl Fn(Vec<String>) -> Vec<String> + Sync) -> Value {
        let id = text(&item["id"]);
        check(&|other, words| Some(if other == id { change(words) } else { words })).unwrap()
    }

    #[test]
    fn what_gets_worse_is_noticed() {
        let expected = expected();
        let inputs = || expected["inputs"].items();
        let shown = |item: &Value| item["lists"]["conversion/presented"].items().len();
        // A wrong one that comes back.
        let reading = |row: &Value| text(row.items().next().unwrap()).to_owned();
        let (row, item) = expected["labels"]["wrong"]
            .items()
            .find_map(|row| {
                Some((
                    row,
                    inputs().find(|item| text(&item["reading"]) == reading(row))?,
                ))
            })
            .unwrap();
        let surface = text(row.items().nth(1).unwrap());
        let result = changed(item, |words| {
            [&words[..1], &some(&[surface]), &words[1..]].concat()
        });
        assert!(!passed(&result));
        assert!(result["differences"]["wrong_again"]
            .line()
            .contains(surface));
        // A right one that is gone, or lower.
        let first = |item: &&Value| {
            let at = item["lists"]["conversion/presented"].items().next();
            let word = at.and_then(|at| item["words"].as_list()?.get(at.as_int()? as usize));
            word.is_some_and(|word| item["answers"].items().any(|answer| answer == word))
        };
        let item = inputs().find(first).unwrap();
        let gone = changed(item, |words| words[1..].to_vec());
        let lower = changed(item, |mut words| {
            let to = words.len().min(9);
            words[..to].rotate_left(1);
            words
        });
        for (result, name) in [(gone, "right_lost"), (lower, "right_lower")] {
            assert!(!passed(&result));
            let rows = result["differences"][name].items();
            assert!(
                rows.len() > 0 && rows.clone().all(|row| row["id"] == item["id"]),
                "{name}"
            );
        }
        // Fewer or no candidates.
        let judge = Judge::new(&expected["labels"]);
        let plain = |item: &&Value| {
            let right = |word: &Value| judge.of(item, word) == Some("right");
            item["answers"].items().len() == 0
                && shown(item) > 8
                && !item["words"].items().any(right)
        };
        let item = inputs().find(plain).unwrap();
        for (count, name) in [(3, "short"), (0, "empty")] {
            let result = changed(item, |words| words[..count].to_vec());
            assert!(result["regressions"].line().contains(name));
        }
        // No answer is no success.
        let id = text(&item["id"]);
        let failed = check(&|other, words| (other != id).then_some(words)).unwrap_err();
        assert!(failed.to_string().contains("nothing was checked"));
        let root = paths::root().unwrap();
        let missing = |_| -> Result<App> { crate::error::unusable("not built") };
        assert!(Gate::new(&root, &dataset).check(missing).is_err());
    }

    #[test]
    fn labels_cannot_just_be_deleted() {
        let old = expected();
        let with = |name: &str, change: &dyn Fn(&mut Vec<Value>)| {
            let mut labels = old["labels"].clone();
            let mut rows = labels[name].as_list().unwrap().to_vec();
            change(&mut rows);
            labels.set(name, rows);
            let mut new = old.clone();
            new.set("labels", labels);
            new
        };
        let gone = old["labels"]["wrong"]
            .as_list()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        let mut new = with("wrong", &|rows| _ = rows.pop());
        let result = judge(&old, &new).unwrap();
        assert!(!passed(&result));
        assert!(result["regressions"]
            .line()
            .contains(text(gone.items().nth(1).unwrap())));
        // What turns out to be right says so.
        let mut labels = new["labels"].clone();
        labels.set(
            "right",
            with("right", &|rows| rows.push(gone.clone()))["labels"]["right"].clone(),
        );
        new.set("labels", labels);
        assert!(passed(&judge(&old, &new).unwrap()));
        assert!(!passed(
            &judge(&old, &with("right", &|rows| _ = rows.pop())).unwrap()
        ));
    }

    #[test]
    fn nothing_held_out_and_only_generated_input() {
        let root = paths::root().unwrap();
        let expected = expected();
        let recorded = Gate::new(&root, &dataset).read().unwrap();
        let (records, _) = dataset(text(&recorded.about["dataset"])).unwrap();
        assert_eq!(recorded.found.len(), INPUTS);
        let ours: Vec<&Value> = records
            .iter()
            .filter(|r| recorded.found.contains_key(text(&r["id"])))
            .collect();
        assert_eq!(ours.len(), INPUTS);
        assert!(ours
            .iter()
            .all(|r| !evaluate::held_out(r) && text(&r["unfinished"]).is_empty()));
        let known = Judge::new(&expected["labels"]);
        let wrong = ours.iter().filter(|record| {
            let item = object! {"reading": &record["reading"]};
            let words = recorded.found[text(&record["id"])].items();
            words
                .clone()
                .any(|word| known.of(&item, word) == Some("wrong"))
        });
        assert!(wrong.count() > 50);
    }

    #[test]
    fn files_that_are_missing_or_changed() {
        let root = paths::root().unwrap();
        let folder = std::env::temp_dir().join(format!("ime-quality-gate-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        for name in ["engine.jsonl", "expected.json"] {
            fs::copy(root.join(FOLDER).join(name), folder.join(name)).unwrap();
        }
        let mut gate = Gate::new(&root, &dataset);
        gate.folder = folder.clone();
        let expected = expected();
        let run = || {
            let failed = gate.check(|_| Ok(App(&expected, &|_, words| Some(words))));
            failed.map(|_| ()).unwrap_err().to_string()
        };
        let whole = fs::read_to_string(gate.answers()).unwrap();
        let lines: Vec<&str> = whole.lines().collect();
        let (records, _) = dataset("benchmark-v1").unwrap();
        let held = records
            .iter()
            .find(|record| evaluate::held_out(record))
            .unwrap();
        let line = |id: &str| object! {"id": id, "reading": "x", "candidates": vec!["x"]}.line();
        for more in ["{", lines[1], &line(text(&held["id"])), &line("typed")] {
            fs::write(gate.answers(), format!("{whole}{more}")).unwrap();
            assert!(run().starts_with("engine.jsonl: "), "{more}");
        }
        for less in ["", lines[0]] {
            fs::write(gate.answers(), less).unwrap();
            assert_eq!(run(), "engine.jsonl: damaged");
        }
        // One less is another question.
        fs::write(gate.answers(), lines[..lines.len() - 1].join("\n")).unwrap();
        assert!(run().starts_with("not comparable"));
        fs::write(gate.answers(), &whole).unwrap();
        let text = fs::read_to_string(gate.expected()).unwrap();
        fs::write(
            gate.expected(),
            text.replacen("\"answers\":[", "\"answers\":[\"x\",", 1),
        )
        .unwrap();
        assert!(run().contains("changed since"));
        fs::remove_file(gate.expected()).unwrap();
        assert!(run().contains("no such file"));
        // CI does not record what it checks against.
        let store = Store::in_memory().unwrap();
        let probe = |_| Ok(App(&expected, &|_, words| Some(words)));
        let recorded = gate.record(&store, "run", "benchmark-v1", probe, true);
        assert!(matches!(recorded, Err(Error::Unsafe(_))));
        fs::remove_dir_all(&folder).unwrap();
    }
}
