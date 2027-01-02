//! CorpusIME v1 and v2 side by side (#85): the same dictionary, data, settings and
//! inputs, and nothing personal. The two differ in one setting only, the "engine" of the
//! profile, which is also the way back to v1. Both run under the worker that is
//! configured, the one in Rust.
//!
//! - `fixed`: a small comparison for every change, without engine data.
//! - `run`: the large comparison, by hand, with the configured engine: benchmark-v1
//!   through the app, the sentence sets, the stage-by-stage diagnosis of the development
//!   sentences, the benchmark of EngineContractTests, and the contract tests.
//! - `judged` goes on with it once the candidates it drew are labelled, and a person has
//!   audited the labels.
//!
//! All judge by Data/quality/v2-adoption.json (`conditions`). What was not measured, or
//! failed, never passes. The small one allows nothing to get worse; the large one knows
//! that a count of many sentences has an error of measurement. What is held out is
//! counted, never listed, and nothing here is for tuning. A set that decides is only
//! opened if the file names it by its hash.
mod behaviour;
mod conditions;
mod count;
mod engines;
mod fixed;
mod judged;
mod purpose;
mod words;

pub use behaviour::{Plan, Side};
pub use conditions::{adoption, ADOPTION};
pub use engines::Real;
pub use fixed::fixed;
pub use judged::judged;
pub use words::{describe, describe_behaviour, describe_fixed};

use crate::{
    dataset::ledger::Ledger,
    diagnose,
    error::{about, refused, Error, Result},
    evaluate::{self, DEEP, PAGE, SHOWN},
    hash, object, paths,
    runtime::Runtime,
    sample,
    sentences::{self, Item, Variant, VARIANTS},
    value::{Map, Value},
};
use conditions::{condition, decide, guard, hard, judge, no_worse, shares, Ask, Rules};
use conditions::{ENGINES, METRICS};
use count::{changed, Compared};
use engines::Engines;
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

const PAGES_FORMAT: &str = "oreoreime-ab-pages-1";
const EXTERNAL: &str = "external-holdout.json";
const BY: &str = "ime-quality-rs ab";
const FULL: &str = "same candidates, in another order at most";

/// Tells whoever waits what is being done.
pub type Say<'a> = &'a dyn Fn(&str);

/// No path of this computer in what is written.
fn name_of(root: &Path, path: &Path) -> String {
    let whole = |path: &Path| path.canonicalize().unwrap_or(path.to_path_buf());
    let (root, path) = (whole(root), whole(path));
    let own = path.strip_prefix(&root).ok();
    let name = own.or(path.file_name().map(Path::new));
    name.unwrap_or(&path).display().to_string()
}

fn file(path: &Path) -> Result<String> {
    hash::file(path).map_err(about(path))
}

fn new(root: &Path, place: &Path, text: &str) -> Result<()> {
    paths::put(&paths::new(root, place)?, text.as_bytes())
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// What is compared, and with what.
pub struct Settings<'a> {
    pub root: &'a Path,
    /// A new one, for all that is written.
    pub folder: PathBuf,
    /// A configuration of v1.
    pub runtime: PathBuf,
    pub rules: PathBuf,
    /// Where development.json, regression.json and the holdouts are.
    pub sentences: PathBuf,
    /// How many development sentences are diagnosed.
    pub diagnose: usize,
    pub engine_benchmark: bool,
    pub contracts: bool,
    pub labels: Option<PathBuf>,
    pub jobs: usize,
    /// What v2 changes; without it nothing passes.
    pub change: Option<String>,
    /// The release holdout is spent by one look, so it stays closed unless asked for.
    pub release: bool,
    /// The external holdout is only for information, and is opened only when asked for.
    pub external: bool,
    /// How the workers behave while used, on the development sentences; None to leave out.
    pub behaviour: Option<Plan>,
}

// Before -----------------------------------------------------------------------

/// A configuration for each engine, alike but for "engine". The configured profile must
/// not choose v2 already: then it would be compared with itself.
fn prepare(runtime: &Path, folder: &Path) -> Result<[PathBuf; 2]> {
    let name = runtime.display();
    let given = Runtime::read(runtime)
        .map_err(|e| Error::Refused(format!("{name}: not an engine configuration ({e})")))?;
    if given.engine() != Some("v1") {
        let chosen = given.profile["engine"].line();
        return refused(format!(
            "{name}: its profile chooses {chosen}; configure v1 and let this choose"
        ));
    }
    let make = |engine: &str| given.choosing(engine, &folder.join(format!("engine-{engine}")));
    Ok([make("v1")?, make("v2")?])
}

/// What differs between the two besides the engine setting; nothing may.
fn differing(details: &[Value; 2]) -> Vec<&'static str> {
    let [one, other] = details.each_ref();
    let mut found: Vec<&'static str> = ["engine", "model", "dictionary"]
        .into_iter()
        .filter(|part| one[*part] != other[*part])
        .collect();
    let profile = |details: &Value| details["profile"].without(&["engine"]);
    if profile(one) != profile(other) {
        found.push("profile");
    }
    found
}

/// Why this set may not be opened. One that decides is named by its hash in the
/// conditions, so that no set that was used before is judged again.
fn registered(path: &Path, wanted: Option<&String>) -> Result<Option<String>> {
    let name = path.file_name().unwrap_or_default().display();
    let Some(wanted) = wanted else {
        return Ok(Some(format!(
            "{name} is not made yet: the conditions name no hash for it (#136)"
        )));
    };
    if !path.is_file() {
        return Ok(Some(format!("{name} is not there")));
    }
    let same = file(path)? == *wanted;
    Ok((!same).then(|| format!("{name} is another one than the conditions name")))
}

/// A use of a set that is kept closed, as Data/quality/dataset-uses.json has it.
struct Use<'a> {
    root: &'a Path,
    role: &'static str,
    sha256: String,
    commit: &'a str,
    purpose: &'a str,
}

impl Use<'_> {
    /// Why the set must stay closed, or None. A release holdout decides once; only a run
    /// that stopped may be done again, for the same at the same commit. With `write` that
    /// it is opened now is noted.
    fn closed(&self, write: bool) -> Result<Option<String>> {
        let mut ledger = Ledger::read(self.root)?;
        let known = ledger.sets.get(&self.sha256);
        if known.is_none_or(|set| set.role != self.role) {
            let role = self.role;
            return Ok(Some(format!(
                "dataset-uses.json does not have it as a holdout for {role}; see docs/quality-datasets.md"
            )));
        }
        let commit = self.commit.split('+').next().unwrap_or_default();
        match ledger.open(&self.sha256, commit, self.purpose, BY) {
            Ok(()) => {}
            Err(Error::Refused(why)) => return Ok(Some(why)),
            Err(other) => return Err(other),
        }
        if write {
            ledger.write(self.root)?;
        }
        Ok(None)
    }

    /// Every use that was started is over: they were for the same.
    fn finish(&self) -> Result<()> {
        let mut ledger = Ledger::read(self.root)?;
        while ledger.finish(&self.sha256).is_ok() {}
        ledger.write(self.root)
    }
}

// The benchmark ------------------------------------------------------------------

/// What a person was shown, input by input and mode by mode, as text.
fn shown_lists(value: &Value) -> Vec<(&Value, &'static str, sentences::Seen)> {
    let mut found = Vec::new();
    for item in value["inputs"].items() {
        let words = item["words"].as_list().unwrap_or_default();
        // A correction has a reading of its own.
        let word = |at: usize| match &words[at] {
            Value::List(both) => both.iter().map(text).collect::<Vec<_>>().join("/"),
            word => text(word).to_owned(),
        };
        for mode in evaluate::SEEN_BY_PEOPLE {
            if let Some(seen) = evaluate::shown(item, mode) {
                found.push((
                    item,
                    mode,
                    seen.map(|seen| seen.into_iter().map(word).collect()),
                ));
            }
        }
    }
    found
}

/// The four counts of the open part of the made-up inputs: looked at, and tuned with, so
/// for information.
fn benchmark_pairs(measured: &[Value; 2], records: &[Value], rules: &Rules) -> Value {
    let families: HashMap<&str, Option<&str>> = records
        .iter()
        .map(|record| (text(&record["id"]), record["family"].as_str()))
        .collect();
    let mut found = Value::map();
    for mode in &rules.hard.benchmark.modes {
        let mut flags: [[Vec<bool>; 2]; 3] = Default::default();
        let mut group = Vec::new();
        for (one, other) in measured[0]["inputs"]
            .items()
            .zip(measured[1]["inputs"].items())
        {
            let shown = [one, other].map(|item| evaluate::shown(item, mode));
            let asked = shown.iter().any(Option::is_some);
            if evaluate::held_out(one) || one["answers"].items().len() == 0 || !asked {
                continue;
            }
            group.push(families.get(text(&one["id"])).copied().flatten());
            for (side, (item, seen)) in [one, other].into_iter().zip(shown).enumerate() {
                let rank = evaluate::rank(item, &seen.flatten().unwrap_or_default());
                for (flags, last) in flags.iter_mut().zip([1, PAGE, DEEP]) {
                    flags[side].push(rank.is_some_and(|rank| rank <= last));
                }
            }
        }
        let pairs = METRICS
            .iter()
            .zip(&flags)
            .map(|(metric, [v1, v2])| ((*metric).to_owned(), shares(v1, v2, &group, rules)));
        found.set(mode, pairs.collect::<Map>());
    }
    found
}

/// benchmark-v1 through the app. It is made up and was looked at, so it decides nothing
/// about shares.
fn benchmark(
    engines: &dyn Engines,
    settings: &Settings,
    runtimes: &[PathBuf; 2],
    rules: &Rules,
    say: Say,
) -> Result<(Value, Vec<Value>)> {
    let bench = &rules.hard.benchmark;
    let mut result = Value::map();
    let mut measured = Vec::new();
    for (engine, runtime) in ENGINES.into_iter().zip(runtimes) {
        say(&format!("{} with {engine}", bench.dataset));
        let store = settings.folder.join(format!("benchmark-{engine}.sqlite3"));
        let place = settings.folder.join(format!("benchmark-{engine}.json.gz"));
        let value = engines.benchmark(runtime, &store, &bench.dataset, settings.jobs);
        let value = value.and_then(|value| {
            evaluate::save(settings.root, &value, &place)?;
            Ok(value)
        });
        match value {
            Ok(value) => measured.push(value),
            // Noted, and the conditions say it was not measured.
            Err(error) => {
                say(&format!("  {engine}: {error}"));
                result.set(&format!("{engine}Error"), error.to_string());
            }
        }
    }
    let name = format!("{}: no input failed", bench.dataset);
    let Ok(measured) = <[Value; 2]>::try_from(measured) else {
        let mut conditions = no_worse(&bench.dataset, None, &[], &bench.no_more);
        conditions.push(hard(&name, None, "not measured"));
        return Ok((result, conditions));
    };
    let compared = evaluate::compare(&measured[0], &measured[1], None)?;
    let metrics = [
        &compared["baseline"]["metrics"],
        &compared["measured"]["metrics"],
    ];
    let (records, _) = evaluate::dataset(settings.root, &bench.dataset)?;
    let differences = compared["differences"]
        .pairs()
        .map(|(name, rows)| (name.clone(), rows.items().len()));
    result.set("metrics", object! {"v1": metrics[0], "v2": metrics[1]});
    result.set("regressions", &compared["regressions"]);
    result.set("differences", differences.collect::<Map>());
    result.set("heldOutDifferences", &compared["held_out"]);
    result.set("openPairs", benchmark_pairs(&measured, &records, rules));
    if let Some(labels) = &settings.labels {
        let labels = read_labels(settings.root, labels)?;
        let mut estimates = Value::map();
        for (engine, value) in ENGINES.iter().zip(&measured) {
            let found = sample::estimate(value, "conversion", &labels)?;
            estimates.set(engine, &found["invalid@8"]);
        }
        result.set("invalid@8Estimate", estimates);
    }
    let lists = measured.each_ref().map(shown_lists);
    let categories: Vec<String> = lists[0]
        .iter()
        .map(|(item, mode, _)| format!("{}/{mode}", text(&item["category"])))
        .collect();
    let items: Vec<Compared> = lists[0]
        .iter()
        .zip(&categories)
        .map(|((item, ..), category)| Compared {
            reading: text(&item["reading"]),
            category: Some(category),
            held: evaluate::held_out(item),
        })
        .collect();
    let [v1, v2] = lists.each_ref().map(|lists| {
        lists
            .iter()
            .map(|(.., words)| words.clone())
            .collect::<Vec<_>>()
    });
    result.set("changed", changed(&items, &v1, &v2));
    let mut conditions = Vec::new();
    for mode in &bench.modes {
        let place = format!("{mode}/{SHOWN}");
        let counts = metrics.map(|metrics| {
            let sides = evaluate::SIDES
                .map(|side| &metrics[side]["places"][place.as_str()]["all"])
                .map(|part| part.as_map().is_some().then_some(part));
            let mut counts = Value::map();
            for name in &bench.no_more {
                let part = |side: &Option<&Value>| side.as_ref()?[name.as_str()]["part"].as_int();
                let sum: Option<i64> = sides.iter().map(part).sum();
                counts.set(name, sum);
            }
            counts
        });
        let name = format!("{} {mode}", bench.dataset);
        let both = Some([&counts[0], &counts[1]]);
        conditions.extend(no_worse(&name, both, &[], &bench.no_more));
    }
    let failed = measured.each_ref().map(|value| {
        let failed = |item: &&Value| item["failed"].as_bool() != Some(false);
        value["inputs"].items().filter(failed).count()
    });
    let detail = format!("v1 {}, v2 {}", failed[0], failed[1]);
    conditions.push(hard(&name, Some(failed == [0, 0]), detail));
    Ok((result, conditions))
}

fn read_labels(root: &Path, path: &Path) -> Result<sample::Labels> {
    let name = path.display().to_string();
    sample::read(paths::limited(root, path, paths::MAX_FILE)?, &name)
}

// The sentences --------------------------------------------------------------------

/// Not one of them may be lost, whatever else is gained.
fn regression(found: Option<&Value>, rules: &Rules, reason: &str) -> Vec<Value> {
    let judge = |metric: &String| {
        let name = format!("regression: {metric}");
        let Some(found) = found else {
            return hard(&name, None, reason);
        };
        let failed = found["scores"]["v2"]["failed"].as_int();
        let one = &found["pairs"][rules.release.way.as_str()][metric.as_str()];
        let (lost, inputs) = (one["onlyV1"].as_int(), one["inputs"].as_int());
        let (Some(failed), Some(lost), Some(inputs)) = (failed, lost, inputs) else {
            return hard(&name, None, "not measured");
        };
        let detail = format!("{lost} of {inputs} right with v1 only, {failed} failed");
        hard(&name, Some(lost == 0 && failed == 0), detail)
    };
    rules.hard.regression.iter().map(judge).collect()
}

fn release(found: Option<&Value>, rules: &Rules, change: Option<&str>, reason: &str) -> Vec<Value> {
    let limits = &rules.non_inferiority;
    let least = &rules.release.minimum;
    let way = rules.release.way.as_str();
    let mut result = Vec::new();
    for name in &rules.hard.release {
        let title = format!("release: {name}");
        let counts = found.map(|found| {
            ["v1", "v2"].map(|engine| found["scores"][engine][name.as_str()].as_int())
        });
        result.push(match counts {
            Some([Some(v1), Some(v2)]) => hard(&title, Some(v2 <= v1), format!("v1 {v1}, v2 {v2}")),
            Some(_) => hard(&title, None, "not measured"),
            None => hard(&title, None, reason),
        });
    }
    let ask = |name: &str, one: Option<&Value>, kind: &'static str, margin: Option<f64>| {
        if found.is_none() {
            return condition(name, None, reason, kind);
        }
        let ask = Ask {
            kind,
            margin,
            fewer: false,
            need: least.sentences,
        };
        judge(name, one, ask)
    };
    let pair = |metric: &str| found.map(|found| &found["pairs"][way][metric]);
    result.push(ask(
        "release: top1 better",
        pair("top1"),
        "superiority",
        None,
    ));
    for (metric, margin) in [
        ("recall@8", limits.page.margin),
        ("listed", limits.listed.margin),
        ("recall@100", limits.all.margin),
    ] {
        if metric == "recall@100" && change == Some("ranking") {
            continue;
        }
        let one = pair(metric).filter(|_| metric != "recall@100" || change.is_some());
        let name = format!("release: {metric} not worse");
        result.push(ask(&name, one, "non-inferiority", Some(margin)));
    }
    // Those the conditions name, whether the set has them or not, and any other it has.
    let mut categories: Vec<&str> = rules
        .release
        .categories
        .iter()
        .map(String::as_str)
        .collect();
    for (name, _) in found.iter().flat_map(|found| found["categories"].pairs()) {
        if !categories.contains(&name.as_str()) {
            categories.push(name);
        }
    }
    for category in categories {
        let name = format!("release: {category} top1 guardrail");
        result.push(match found {
            Some(found) => {
                let one = &found["categories"][category][way];
                let margin = rules.guardrail.category.margin;
                guard(&name, Some(one), margin, least.per_category)
            }
            None => condition(&name, None, reason, "guardrail"),
        });
    }
    result.push(ask(
        "purpose: right_removed",
        found.map(|found| &found["rightWhileTyping"]),
        "purpose",
        Some(rules.purpose.right_removed.margin),
    ));
    result.push(ask(
        "safety: full_page",
        found.map(|found| &found["fullPage"]),
        "safety",
        Some(rules.safety.full_page.margin),
    ));
    result
}

/// A change of the ranking only orders: what the search found is all there. That is how
/// it is built (#132), not a matter of how often.
fn same_candidates(sets: &Value, change: Option<&str>) -> Vec<Value> {
    match change {
        None => {
            let why = "say with --change whether v2 changes only the ranking or the search too";
            return vec![hard(FULL, None, why)];
        }
        Some("ranking") => {}
        Some(_) => return Vec::new(),
    }
    let judge = |part: &str| {
        let name = format!("{part}: {FULL}");
        let counts = &sets[part]["candidates"];
        let numbers = counts["another"].as_int().zip(counts["unknown"].as_int());
        let Some((another, unknown)) = numbers else {
            return hard(&name, None, "not measured");
        };
        let inputs = sets[part]["inputs"].line();
        let detail = format!("{another} of {inputs} lists hold others, {unknown} not known");
        hard(&name, Some(another == 0 && unknown == 0), detail)
    };
    ["development", "regression", "release"].map(judge).to_vec()
}

/// Both engines on one set.
fn measure(
    engines: &dyn Engines,
    runtimes: &[PathBuf; 2],
    items: &[Item],
    rows: &[Variant],
    rules: &Rules,
    name: &str,
    say: Say,
) -> Result<(Value, Vec<purpose::Page>)> {
    let readings: Vec<&str> = items.iter().map(|item| item.reading.as_str()).collect();
    let ask = |at: usize| {
        say(&format!("sentences {name} with {}", ENGINES[at]));
        engines.sentences(&runtimes[at], &readings, name)
    };
    let seen = [ask(0)?, ask(1)?];
    Ok(count::both(
        items,
        &seen,
        rows,
        rules,
        name == "development",
    ))
}

// Times ----------------------------------------------------------------------------

fn latency(label: &str, v1: &Value, v2: &Value, rules: &Rules) -> Value {
    let name = format!("latency {label}: v2 not slower than v1");
    if v1.as_map().is_none() || v2.as_map().is_none() {
        return condition(&name, None, "not measured", "safety");
    }
    let relative = &rules.latency.relative;
    let mut slower = Vec::new();
    for (key, (share, amount)) in [("p50", relative.p50), ("p95", relative.p95)] {
        match (v1[key].as_f64(), v2[key].as_f64()) {
            (Some(was), Some(now)) if now > was * share && now > was + amount => {
                slower.push(format!("{key}: {was:.1} -> {now:.1} ms"));
            }
            (Some(_), Some(_)) => {}
            _ => slower.push(format!("{key}: not measured")),
        }
    }
    let fine = slower.is_empty();
    let detail = if fine {
        "within".into()
    } else {
        slower.join("; ")
    };
    condition(&name, Some(fine), detail, "safety")
}

/// Time, time-outs and memory apart: the scenarios for memory are named so.
fn budgets(found: &Value, rules: &Rules) -> [Value; 2] {
    let latency = &rules.latency;
    let place = format!("v2 within {} ({})", latency.budgets, latency.set);
    [("latency and time-outs", false), ("memory", true)].map(|(label, of_memory)| {
        let name = format!("{label}: {place}");
        if found["measured"].as_bool() != Some(true) {
            return condition(&name, None, "not measured", "safety");
        }
        let all: Vec<&str> = found["problems"].items().map(text).collect();
        let own = |line: &&&str| line.starts_with("SLOWER memory-") == of_memory;
        let problems: Vec<&str> = all.iter().filter(own).copied().collect();
        // A check that failed without saying why fails both.
        let within = found["withinBudgets"].as_bool() == Some(true);
        let fine = problems.is_empty() && (within || !all.is_empty());
        let detail = match (problems.is_empty(), fine) {
            (false, _) => problems.join("; "),
            (true, true) => "within".into(),
            (true, false) => "the check failed".into(),
        };
        condition(&name, Some(fine), detail, "safety")
    })
}

// All of it ------------------------------------------------------------------------

/// Where the wanted spelling is lost, step by step: development only.
fn diagnosis(
    engines: &dyn Engines,
    runtimes: &[PathBuf; 2],
    items: &[Item],
    rows: &[Variant],
    say: Say,
) -> Result<Value> {
    let items: Vec<(String, String)> = items
        .iter()
        .map(|item| (item.reading.clone(), item.surface.clone()))
        .collect();
    let mut found = Vec::new();
    for (engine, runtime) in ENGINES.into_iter().zip(runtimes) {
        let count = items.len();
        say(&format!(
            "diagnosis of {count} development sentences with {engine}"
        ));
        let mut session = engines.session(runtime)?;
        let budget = diagnose::BUDGET;
        let quiet = |_, _| {};
        found.push(diagnose::batch(&mut *session, &items, budget, rows, quiet)?);
    }
    let mut result = object! {"set": "development", "count": items.len()};
    for (engine, found) in ENGINES.iter().zip(&found) {
        let mut part = Value::map();
        for name in ["failed", "stages", "causes", "notReproduced"] {
            part.set(name, &found[name]);
        }
        result.set(engine, part);
    }
    let pairs = found[0]["results"].items().zip(found[1]["results"].items());
    let moved = pairs
        .filter(|(one, other)| one["stage"] != other["stage"])
        .map(|(one, other)| object! {"reading": &one["reading"], "v1": &one["stage"], "v2": &other["stage"]});
    result.set("stageChanged", moved.collect::<Value>());
    Ok(result)
}

/// Everything of the large comparison, in the folder; the result is also report.json
/// there.
pub fn run(engines: &dyn Engines, settings: &Settings, say: Say) -> Result<Value> {
    let (root, folder) = (settings.root, &settings.folder);
    let change = settings.change.as_deref();
    conditions::change(change)?;
    let rules = adoption(root, &settings.rules)?;
    let place = |name: &str| settings.sentences.join(name);
    let external = place(EXTERNAL);
    if settings.external && !external.is_file() {
        return refused(format!("{}: not there", external.display()));
    }
    if folder.exists() {
        return refused(format!("{}: exists already", folder.display()));
    }
    std::fs::create_dir_all(folder).map_err(about(folder))?;
    let runtimes = prepare(&settings.runtime, folder)?;
    let (one, other) = (
        engines.fingerprints(&runtimes[0])?,
        engines.fingerprints(&runtimes[1])?,
    );
    let (prints, details) = ([one.0, other.0], [one.1, other.1]);
    let unlike = differing(&details);
    if !unlike.is_empty() {
        let unlike = unlike.join(", ");
        return refused(format!(
            "v1 and v2 would differ in {unlike}, not only in the engine setting"
        ));
    }
    // Before anything is opened that can be opened once.
    let check = || -> Result<()> {
        for (engine, runtime) in ENGINES.into_iter().zip(&runtimes) {
            let named = |e: Error| Error::Unusable(format!("{engine}: {e}"));
            engines.check(runtime).map_err(named)?;
        }
        Ok(())
    };
    check()?;
    let commit = engines.commit()?;
    let short = |engine: &Value| text(&engine["engine"]).chars().take(12).collect::<String>();
    let purpose = format!(
        "v1 against v2 (change: {}; engines {} {})",
        change.unwrap_or("not said"),
        short(&prints[0]),
        short(&prints[1])
    );
    let use_of = |role: &'static str, sha256: String| Use {
        root,
        role,
        sha256,
        commit: &commit,
        purpose: &purpose,
    };
    let paths = [
        ("development", place(&rules.development.file)),
        ("regression", place(&rules.regression.file)),
        ("release", place(&rules.release.file)),
    ];
    let [development, regressions, releases] = [0, 1, 2].map(|at: usize| &paths[at].1);
    let mut closed: BTreeMap<&str, String> = BTreeMap::new();
    if !development.is_file() {
        let why = "development.json is not there; make it with \"ime-quality-rs sentence-sets\"";
        closed.insert("development", why.into());
    } else {
        // It is listed and looked at: a holdout that got this name is refused.
        paths::readable(root, development)?;
    }
    if let Some(why) = registered(regressions, rules.regression.sha256.as_ref())? {
        closed.insert("regression", why);
    }
    let mut why = registered(releases, rules.release.sha256.as_ref())?;
    if why.is_none() && !settings.release {
        let name = &rules.release.file;
        why = Some(format!(
            "{name} was not asked for: it can be opened once, with --release"
        ));
    }
    let deciding = use_of("release", rules.release.sha256.clone().unwrap_or_default());
    if why.is_none() {
        why = deciding.closed(false)?;
    }
    if let Some(why) = why {
        closed.insert("release", why);
    }
    let informing = settings
        .external
        .then(|| Ok::<_, Error>(use_of("external", file(&external)?)))
        .transpose()?;
    if let Some(informing) = &informing {
        if let Some(why) = informing.closed(false)? {
            return refused(format!("{EXTERNAL}: {why}"));
        }
    }
    let mut data = Value::map();
    let known = [
        "Data/engine-profile.json",
        VARIANTS,
        "Data/candidate-validity.json",
        evaluate::DATASETS,
    ];
    let known = known.map(|name| root.join(name));
    for path in known.iter().chain([&settings.rules]) {
        data.set(&name_of(root, path), file(path)?);
    }
    let file_name = |path: &Path| path.file_name().unwrap_or_default().display().to_string();
    for (name, path) in &paths {
        if !closed.contains_key(name) {
            data.set(&format!("sentences/{}", file_name(path)), file(path)?);
        }
    }
    if let Some(informing) = &informing {
        data.set(&format!("sentences/{EXTERNAL}"), &informing.sha256);
    }
    if let Some(labels) = &settings.labels {
        data.set(&format!("labels/{}", file_name(labels)), file(labels)?);
    }
    // The worker in Python is gone; what it was started with is refused here.
    Runtime::read(&settings.runtime)?;
    let worker = "rust";
    let own = file(&settings.rules)?;
    let manifest = object! {
        "commit": &commit,
        "engines": object! {"v1": &prints[0], "v2": &prints[1]},
        "sameButEngine": true,
        "worker": worker,
        "data": data,
        "environment": evaluate::environment(),
        "change": change,
        "rules": object! {"file": name_of(root, &settings.rules), "sha256": &own},
        "settings": object! {
            "profile": details[0]["profile"].without(&["engine"]),
            "engine": object! {"v1": "v1", "v2": "v2"},
            "personalised": false,
            "benchmarkJobs": settings.jobs,
            "diagnosed": settings.diagnose,
        },
    };
    let write =
        |name: &str, value: &Value| new(root, &folder.join(name), &(value.pretty(1) + "\n"));
    write("manifest.json", &manifest)?;
    let those = file(&root.join(ADOPTION))? == own;
    let mut conditions = vec![hard(
        "judged by the conditions of the repository",
        Some(those),
        name_of(root, &settings.rules),
    )];

    let (bench, more) = benchmark(engines, settings, &runtimes, &rules, say)?;
    conditions.extend(more);

    // Those of development are listed where they changed, the others counted.
    let rows = sentences::variants(root, &root.join(VARIANTS))?;
    let mut sets = Value::map();
    let mut pages = None;
    let mut looked_at = Vec::new();
    for (name, path) in &paths {
        if let Some(why) = closed.get(name) {
            say(&format!("sentences {name}: {why}"));
            continue;
        }
        let items = sentences::read_items(path)?;
        if *name == "release" {
            let whole = |item: &Item| item.family.is_some() && item.category.is_some();
            if !items.iter().all(whole) {
                let path = file_name(path);
                closed.insert(
                    name,
                    format!("{path} does not say the family and category of every sentence"),
                );
                continue;
            }
            check()?;
            if let Some(why) = deciding.closed(true)? {
                closed.insert(name, why);
                continue;
            }
        }
        let (found, seen) = measure(engines, &runtimes, &items, &rows, &rules, name, say)?;
        sets.set(name, found);
        match *name {
            "release" => pages = Some(seen),
            "development" => looked_at = items,
            _ => {}
        }
    }
    let reason = |name: &str| closed.get(name).map_or("not measured", String::as_str);
    let set = |name: &str| sets.get(name);
    conditions.extend(regression(set("regression"), &rules, reason("regression")));
    conditions.extend(same_candidates(&sets, change));
    conditions.extend(release(set("release"), &rules, change, reason("release")));
    let mut result = object! {
        "manifest": manifest, "benchmark": bench, "sentences": &sets, "diagnosis": Value::map(),
        "latency": Value::map(), "contracts": Value::map(),
    };
    let mut waiting = reason("release");
    if let Some(pages) = &pages {
        // Kept in the folder, under build/: the candidates have to be seen to be judged.
        let all: Value = pages.iter().map(purpose::Page::value).collect();
        write(
            "release-pages.json",
            &object! {"format": PAGES_FORMAT, "pages": all},
        )?;
        result.set("releasePages", file(&folder.join("release-pages.json"))?);
        let (_, drawn) = purpose::draw(pages, &rules);
        new(
            root,
            &folder.join("invalid-sample.tsv"),
            &sample::text(&drawn),
        )?;
        waiting = "invalid-sample.tsv is to be judged: ime-quality-rs ab --judged FOLDER --labels FILE --labelled-by WHO";
    }
    conditions.extend(purpose::purpose(None, &rules, waiting, None));

    let count = settings.diagnose.min(looked_at.len());
    if count > 0 {
        let found = diagnosis(engines, &runtimes, &looked_at[..count], &rows, say);
        // It decides nothing, and what was measured before must not be lost with it.
        result.set(
            "diagnosis",
            found.unwrap_or_else(|error| object! {"error": error.to_string()}),
        );
    }

    // Times: through the app here, and the benchmark of the engine against the budgets.
    let bench = &result["benchmark"]["metrics"];
    let of = |engine: &str| &bench[engine]["open"]["milliseconds"];
    conditions.push(latency("benchmark", of("v1"), of("v2"), &rules));
    for name in ["development", "release"] {
        let times = &sets[name]["milliseconds"];
        let label = format!("sentences {name}");
        conditions.push(latency(&label, &times["v1"], &times["v2"], &rules));
    }
    let mut spent = Value::map();
    if settings.engine_benchmark {
        for (engine, runtime) in ENGINES.into_iter().zip(&runtimes) {
            say(&format!("engine benchmark with {engine}"));
            let output = folder.join(format!("engine-{engine}/benchmark.json"));
            let wanted = &rules.latency;
            let found = engines.times(runtime, &output, &wanted.budgets, &wanted.set)?;
            spent.set(engine, found);
        }
    }
    conditions.extend(budgets(&spent["v2"], &rules));
    result.set("latency", spent);

    // The contracts: protected input, the engine setting, v2 against v1, fixed conversions.
    let mut contracts = Value::map();
    for name in &rules.hard.contracts {
        let done = settings.contracts.then(|| {
            say(&format!("contract tests: {name}"));
            let output = folder.join(format!("contract-{name}.json"));
            engines.contract(&runtimes[1], name, &output)
        });
        let detail = match done {
            None => "not run",
            Some(true) => "passed",
            Some(false) => "failed",
        };
        conditions.push(hard(&format!("contract tests: {name}"), done, detail));
        if let Some(done) = done {
            contracts.set(name, done);
        }
    }
    result.set("contracts", contracts);

    // How the workers behave while used: development sentences only, for information.
    if let Some(plan) = settings
        .behaviour
        .as_ref()
        .filter(|_| !looked_at.is_empty())
    {
        let sides = ENGINES.map(|name| Side {
            name: name.into(),
            runtime: runtimes[if name == "v1" { 0 } else { 1 }].clone(),
            ranked: true,
        });
        let found = engines.behaviour(&sides, &looked_at, &rows, plan, &rules);
        result.set(
            "behaviour",
            found.unwrap_or_else(|error| object! {"error": error.to_string()}),
        );
    }
    // Measured on the development sentences at most, which were tuned with. Which set
    // decides them the conditions do not say yet (#135), so they never pass here.
    let seen = &result["behaviour"]["measured"];
    let said = |of: &dyn Fn(&Value) -> String| -> String {
        match seen.as_map() {
            Some(_) => {
                let each = ENGINES.map(|engine| format!("{engine} {}", of(&seen[engine])));
                format!(
                    "development only, for information: {}; no set that decides is named for it (#135, #136)",
                    each.join(", ")
                )
            }
            None => "not measured on a set that decides; `ab --behaviour` measures it on development (#85)".into(),
        }
    };
    let changed = |side: &Value| {
        let typing = &side["typing"];
        format!(
            "{}/{} key presses",
            typing["changed"].line(),
            typing["presses"].line()
        )
    };
    let fallbacks = |side: &Value| {
        let answers = &side["answers"];
        let said = answers["searchedSaid"].line();
        format!("{} of {said} said", answers["fallbacks"].line())
    };
    for (name, of) in [
        ("prefix_stability", &changed as &dyn Fn(&Value) -> String),
        ("fallbacks", &fallbacks),
    ] {
        let name = format!("safety: {name}");
        conditions.push(condition(&name, None, said(of), "safety"));
    }
    result.merge(&decide(conditions, &rules));

    // After all was decided, so that it cannot decide anything.
    if let Some(informing) = &informing {
        let look = || -> Result<Value> {
            check()?;
            let items = sentences::read_items(&external)?;
            if let Some(why) = informing.closed(true)? {
                return refused(why);
            }
            let found = measure(engines, &runtimes, &items, &rows, &rules, "external", say)?;
            informing.finish()?;
            Ok(found.0)
        };
        let found = look().unwrap_or_else(|error| object! {"error": error.to_string()});
        result.set("external", found);
    }
    write("report.json", &result)?;
    new(
        root,
        &folder.join("report.txt"),
        &(describe(&result) + "\n"),
    )?;
    if pages.is_some() {
        deciding.finish()?;
    }
    Ok(result)
}

// How the workers behave, alone ---------------------------------------------------------

/// `ab --behaviour`: only how the workers behave while used, on the development sentences.
pub struct Behaving<'a> {
    pub root: &'a Path,
    /// A new one, for all that is written.
    pub folder: PathBuf,
    /// A configuration of v1.
    pub runtime: PathBuf,
    pub rules: PathBuf,
    pub sentences: PathBuf,
    pub plan: Plan,
    /// v2 with one stage changed at a time, beside v1 and v2.
    pub ablation: bool,
    /// The program built without Accelerate, for the backend.
    pub cpu: Option<PathBuf>,
}

/// One stage of v2 changed at a time (`--ablation`): what each changes, and how.
fn ablations(runtime: &Path, folder: &Path, cpu: Option<&Path>) -> Result<Vec<(Side, String)>> {
    let given = Runtime::read(runtime)?;
    if given.engine() != Some("v1") {
        return refused(format!(
            "{}: its profile chooses v2 already; configure v1",
            runtime.display()
        ));
    }
    let base = given.profile.clone();
    let v2 = |more: &[&str]| {
        let mut profile = base.clone();
        profile.set("engine", "v2");
        let mut words = profile["base_arguments"]
            .items()
            .cloned()
            .collect::<Vec<_>>();
        words.extend(more.iter().map(|word| Value::from(*word)));
        profile.set("base_arguments", words);
        profile
    };
    let mut unranked = v2(&[]);
    unranked.set("model", folder.join("no-model").display().to_string());
    type Wanted<'a> = (&'a str, &'a str, Value, Option<&'a Path>, bool);
    let mut wanted: Vec<Wanted> = vec![
        ("v1", "as configured: v1", base.clone(), None, true),
        (
            "v2",
            "as configured: v2 (its lattice; loanwords for the analysis only; no corrections)",
            v2(&[]),
            None,
            true,
        ),
        (
            "v2-decoder-v1",
            "decoder: v1's search over v1's own edges, not over v2's lattice",
            v2(&["--v2-decoder", "v1"]),
            None,
            true,
        ),
        (
            "v2-loanwords",
            "generator: the loanwords the analysis suspects are offered to the search",
            v2(&["--v2-loanwords", "always"]),
            None,
            true,
        ),
        (
            "v2-corrections",
            "generator: words one typing slip away (off by default, #199)",
            v2(&["--v2-corrections", "on"]),
            None,
            true,
        ),
        (
            "v2-no-validity",
            "validator: no validity judge (nor preference, which needs it)",
            v2(&[]).without(&["validity", "preference"]),
            None,
            true,
        ),
        (
            "v2-no-consensus",
            "ranker: no consensus of spellings",
            v2(&[]).without(&["consensus"]),
            None,
            true,
        ),
        (
            "v2-no-ranking",
            "ranker: none; the dictionary answers alone, in the search's order",
            unranked,
            None,
            false,
        ),
    ];
    if let Some(cpu) = cpu {
        let about =
            "backend: the character model on the CPU kernel in Rust (a build without Accelerate)";
        wanted.push(("v2-cpu", about, v2(&[]), Some(cpu), true));
    }
    let mut sides = Vec::new();
    for (name, about, profile, program, ranked) in wanted {
        let runtime = given.changed(&folder.join(format!("engine-{name}")), profile, program)?;
        let side = Side {
            name: name.into(),
            runtime,
            ranked,
        };
        sides.push((side, about.to_owned()));
    }
    Ok(sides)
}

pub fn behave(engines: &dyn Engines, settings: &Behaving, say: Say) -> Result<Value> {
    let (root, folder) = (settings.root, &settings.folder);
    let rules = adoption(root, &settings.rules)?;
    if folder.exists() {
        return refused(format!("{}: exists already", folder.display()));
    }
    let development = settings.sentences.join(&rules.development.file);
    if !development.is_file() {
        return refused(format!("{}: not there", development.display()));
    }
    // Only development: a holdout that got this name is refused.
    paths::readable(root, &development)?;
    let items = sentences::read_items(&development)?;
    let rows = sentences::variants(root, &root.join(VARIANTS))?;
    std::fs::create_dir_all(folder).map_err(about(folder))?;
    let sides = if settings.ablation {
        ablations(&settings.runtime, folder, settings.cpu.as_deref())?
    } else {
        let runtimes = prepare(&settings.runtime, folder)?;
        let details = runtimes
            .each_ref()
            .map(|r| engines.fingerprints(r).map(|f| f.1));
        let [one, other] = details;
        let unlike = differing(&[one?, other?]);
        if !unlike.is_empty() {
            let unlike = unlike.join(", ");
            return refused(format!("v1 and v2 would differ in {unlike}"));
        }
        let [v1, v2] = runtimes;
        let side = |name: &str, runtime| Side {
            name: name.into(),
            runtime,
            ranked: true,
        };
        vec![
            (side("v1", v1), "as configured: v1".to_owned()),
            (side("v2", v2), "as configured: v2".to_owned()),
        ]
    };
    for (side, _) in sides
        .iter()
        .filter(|(side, _)| side.name == "v1" || side.name == "v2")
    {
        let named = |e: Error| Error::Unusable(format!("{}: {e}", side.name));
        engines.check(&side.runtime).map_err(named)?;
    }
    let mut prints = Map::default();
    for (side, about) in &sides {
        let print = engines.fingerprints(&side.runtime);
        let print = print.map_or_else(|e| Value::from(e.to_string()), |p| p.0);
        prints.set(
            &side.name,
            object! {"about": about.as_str(), "fingerprints": print},
        );
    }
    let mut data = Value::map();
    for path in [
        development.clone(),
        root.join(VARIANTS),
        settings.rules.clone(),
    ] {
        data.set(&name_of(root, &path), file(&path)?);
    }
    let plan = &settings.plan;
    let manifest = object! {
        "commit": engines.commit()?,
        "sides": prints,
        "data": data,
        "environment": evaluate::environment(),
        "plan": object! {"rounds": plan.rounds, "every": plan.every, "cancels": plan.cancels},
        "personalised": false,
        "loadBefore": behaviour::load(),
    };
    let write =
        |name: &str, value: &Value| new(root, &folder.join(name), &(value.pretty(1) + "\n"));
    write("manifest.json", &manifest)?;
    let only: Vec<Side> = sides.into_iter().map(|(side, _)| side).collect();
    let _ = say;
    let found = engines.behaviour(&only, &items, &rows, plan, &rules)?;
    let mut manifest = manifest;
    manifest.set("loadAfter", behaviour::load());
    let result = object! {"manifest": manifest, "behaviour": found};
    write("report.json", &result)?;
    new(
        root,
        &folder.join("report.txt"),
        &(describe_behaviour(&result) + "\n"),
    )?;
    Ok(result)
}

#[cfg(test)]
mod tests;
