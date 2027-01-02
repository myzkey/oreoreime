//! The large comparison with made-up engines, sets and a ledger, in a made-up repository.
use super::conditions::tests::{changed as with, root as here};
use super::*;
use crate::{
    diagnose::Stages,
    error::unusable,
    runtime::tests::{folder, written},
};
use count::Lists;
use std::{cell::RefCell, collections::BTreeSet};

type Answers<'a> = &'a dyn Fn(&str, &str) -> Vec<String>;

struct Made<'a> {
    answers: Answers<'a>,
    /// Fails so many checks of the engines after the first two.
    broken: bool,
    asked: RefCell<Vec<String>>,
}

impl<'a> Made<'a> {
    fn of(answers: Answers<'a>) -> Self {
        Self {
            answers,
            broken: false,
            asked: RefCell::default(),
        }
    }
}

impl Engines for Made<'_> {
    fn fingerprints(&self, runtime: &Path) -> Result<(Value, Value)> {
        let profile = Runtime::read(runtime)?.profile;
        let prints =
            object! {"engine": "e", "model": "m", "dictionary": "d", "profile": profile.digest()};
        let nothing = Value::map();
        let details = object! {"engine": &nothing, "model": &nothing, "dictionary": &nothing, "profile": profile};
        Ok((prints, details))
    }

    fn commit(&self) -> Result<String> {
        Ok(format!("{}+changed", "0".repeat(40)))
    }

    fn check(&self, _: &Path) -> Result<()> {
        let mut asked = self.asked.borrow_mut();
        asked.push("check".into());
        if self.broken && asked.iter().filter(|name| *name == "check").count() > 2 {
            return unusable("it does not answer");
        }
        Ok(())
    }

    fn benchmark(&self, _: &Path, _: &Path, _: &str, _: usize) -> Result<Value> {
        unusable("no engine")
    }

    fn sentences(&self, runtime: &Path, readings: &[&str], name: &str) -> Result<Vec<Lists>> {
        self.asked.borrow_mut().push(name.into());
        let engine = Runtime::read(runtime)?.engine().unwrap().to_owned();
        let lists = |reading: &&str| {
            let seen = Some((self.answers)(&engine, reading));
            Lists {
                conversion: seen.clone(),
                automatic: seen.clone(),
                kept: seen,
                milliseconds: Some(5.0),
            }
        };
        Ok(readings.iter().map(lists).collect())
    }

    fn session(&self, _: &Path) -> Result<Box<dyn Stages>> {
        unusable("no engine")
    }

    fn times(&self, _: &Path, _: &Path, _: &str, _: &str) -> Result<Value> {
        unusable("no engine")
    }

    fn contract(&self, _: &Path, _: &str, _: &Path) -> bool {
        false
    }

    fn behaviour(
        &self,
        sides: &[Side],
        _: &[Item],
        _: &[Variant],
        _: &Plan,
        _: &Rules,
    ) -> Result<Value> {
        self.asked
            .borrow_mut()
            .push(format!("behaviour of {}", sides.len()));
        unusable("no engine")
    }
}

/// A repository with these conditions and sets; the hashes of the sets go into the
/// conditions, and the holdouts into the ledger.
fn repository(name: &str, rules: &Value, sets: &[(&str, Value)]) -> PathBuf {
    let root = folder(name);
    for name in [
        "Data/engine-profile.json",
        VARIANTS,
        "Data/candidate-validity.json",
        evaluate::DATASETS,
        "Tests/Fixtures/performance-budgets.json",
        "Tests/Fixtures/v2-ab-fixed.json",
    ] {
        let place = root.join(name);
        std::fs::create_dir_all(place.parent().unwrap()).unwrap();
        std::fs::copy(here().join(name), place).unwrap();
    }
    std::fs::create_dir_all(root.join("Data/quality")).unwrap();
    std::fs::create_dir_all(root.join("build/sets")).unwrap();
    let (mut rules, mut known) = (rules.clone(), Value::map());
    for (name, rows) in sets {
        let place = root.join("build/sets").join(name);
        std::fs::write(&place, rows.line()).unwrap();
        let sha256 = file(&place).unwrap();
        for part in ["regression", "release"] {
            let mut own = rules[part].clone();
            if own["file"].as_str() == Some(name) {
                own.set("sha256", &sha256);
                rules.set(part, own);
            }
        }
        let role = match *name {
            "release-holdout.json" => "release",
            EXTERNAL => "external",
            _ => continue,
        };
        known.set(
            &sha256,
            object! {"name": *name, "role": role, "inputs": 1usize, "made": "2026-12-31", "moved": Value::Null},
        );
    }
    std::fs::write(root.join(ADOPTION), rules.line()).unwrap();
    let ledger =
        object! {"version": 1usize, "about": "", "sets": known, "uses": Vec::<Value>::new()};
    std::fs::write(root.join(paths::LEDGER), ledger.line()).unwrap();
    root
}

fn settings(root: &Path) -> Settings<'_> {
    let engine = root.join("build/engine");
    std::fs::create_dir_all(&engine).unwrap();
    let profile = object! {"base_arguments": Vec::<Value>::new()};
    let runs = std::fs::read_dir(root.join("build")).unwrap().count();
    Settings {
        root,
        folder: root.join(format!("build/out-{runs}")),
        runtime: written(&engine, &profile),
        rules: root.join(ADOPTION),
        sentences: root.join("build/sets"),
        diagnose: 0,
        engine_benchmark: false,
        contracts: false,
        labels: None,
        jobs: 1,
        change: Some("ranking".into()),
        release: true,
        external: false,
        behaviour: None,
    }
}

fn compared(engines: &Made, settings: &Settings) -> (Value, BTreeMap<String, String>) {
    let result = run(engines, settings, &|_| {}).unwrap();
    let statuses = result["conditions"].items().map(|one| {
        let [name, status] = ["name", "status"].map(|part| text(&one[part]).to_owned());
        (name, status)
    });
    let statuses = statuses.collect();
    (result, statuses)
}

fn plain() -> Value {
    with("version", Some(2i64.into()))
}

fn pairs(rows: &[[&str; 2]]) -> Value {
    rows.iter().map(|row| row.to_vec()).collect()
}

fn one_release() -> Value {
    vec![object! {"reading": "ほし", "surface": "星", "family": "f", "category": "word"}].into()
}

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

fn star(_: &str, _: &str) -> Vec<String> {
    words(&["星"])
}

fn uses(root: &Path) -> Value {
    let ledger = std::fs::read(root.join(paths::LEDGER)).unwrap();
    Value::parse(&ledger).unwrap()["uses"].clone()
}

#[test]
fn what_was_skipped_keeps_v1() {
    let sentences = pairs(&[["きょうはあめ", "今日は雨"], ["ほし", "星"]]);
    // A holdout of before is there, and is not opened.
    let sets = [
        ("development.json", sentences.clone()),
        ("holdout.json", sentences),
    ];
    let root = repository("ab-skipped", &plain(), &sets);
    let rain = |_: &str, _: &str| words(&["今日は雨"]);
    let settings = settings(&root);
    let (result, statuses) = compared(&Made::of(&rain), &settings);
    let there = |name: &str| settings.folder.join(name).is_file();
    assert!(there("report.json") && there("manifest.json") && there("report.txt"));
    let names =
        |value: &Value| -> Vec<String> { value.pairs().map(|(name, _)| name.clone()).collect() };
    let data = names(&result["manifest"]["data"]);
    assert!(!data.iter().any(|name| name.contains("holdout")));
    assert_eq!(names(&result["sentences"]), ["development"]);
    let passed: Vec<&str> = statuses
        .iter()
        .filter(|(_, status)| *status == "passed")
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(
        passed,
        [
            "development: same candidates, in another order at most",
            "judged by the conditions of the repository",
            "latency sentences development: v2 not slower than v1",
        ]
    );
    assert!(statuses.values().all(|status| status != "failed"));
    for name in [
        "release: top1 better",
        "release: word top1 guardrail",
        "purpose: invalid@8",
        "purpose: right_removed",
        "safety: prefix_stability",
        "safety: fallbacks",
        "regression: top1",
        "contract tests: security",
        "benchmark-v1: errors",
    ] {
        assert_eq!(statuses[name], "not-run", "{name}");
    }
    assert_eq!(result["passed"].as_bool(), Some(false));
    assert_eq!(text(&result["decision"]), "keep v1 as default");
    let top1 = &result["sentences"]["development"]["pairs"]["approved"]["top1"];
    let counts = ["both", "onlyV1", "onlyV2", "neither"].map(|name| top1[name].as_int().unwrap());
    assert_eq!(counts, [1, 0, 0, 1]);
    assert!(top1["bootstrap"].is_null());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_ranking_that_loses_a_candidate_fails() {
    let sets = [("development.json", pairs(&[["あ", "亜"], ["い", "胃"]]))];
    let root = repository("ab-loses", &plain(), &sets);
    let answers = |engine: &str, _: &str| {
        if engine == "v1" {
            words(&["亜", "胃"])
        } else {
            words(&["胃"])
        }
    };
    let mut settings = settings(&root);
    let (_, statuses) = compared(&Made::of(&answers), &settings);
    let name = format!("development: {FULL}");
    assert_eq!(statuses[&name], "failed");
    // Without a word of what is changed, nothing is judged.
    settings.change = None;
    settings.folder = root.join("build/again");
    let (_, statuses) = compared(&Made::of(&answers), &settings);
    assert_eq!(statuses[FULL], "not-run");
    assert!(!statuses.contains_key(&name));
    settings.change = Some("all".into());
    settings.folder = root.join("build/third");
    assert!(run(&Made::of(&answers), &settings, &|_| {}).is_err());
    std::fs::remove_dir_all(&root).unwrap();
}

/// Conditions for a small set, with margins as in the repository.
fn small() -> Value {
    let mut rules = plain();
    let mut release = rules["release"].clone();
    release.set(
        "minimum",
        object! {"sentences": 1760usize, "per_category": 220usize},
    );
    rules.set("release", release);
    let mut purpose = rules["purpose"].clone();
    purpose.set("inputs", 200usize);
    rules.set("purpose", purpose);
    let mut plan = rules["planning"].clone();
    plan.merge(&object! {
        "power": 0.8, "design_effect": 1.0,
        "smallest_gain": object! {"top1": 0.01, "invalid@8": 0.04},
        "discordance": object! {
            "top1": 0.013, "category:top1": 0.0502, "recall@8": 0.002, "listed": 0.0004, "recall@100": 0.0004,
            "invalid@1": 0.002, "invalid_hit@8": 0.01, "right_removed": 0.002,
        },
    });
    rules.set("planning", plan);
    rules
}

fn table(path: &Path) -> Vec<Vec<String>> {
    let text = std::fs::read_to_string(path).unwrap();
    text.lines()
        .map(|line| line.split('\t').map(str::to_owned).collect())
        .collect()
}

/// Fills in what is empty.
fn fill(path: &Path, rows: &[Vec<String>], says: impl Fn(&str) -> &'static str) {
    let line = |(at, row): (usize, &Vec<String>)| {
        let mut row = row.clone();
        if at > 0 && row[2].is_empty() {
            row[2] = says(&row[1]).into();
        }
        row.join("\t") + "\n"
    };
    let text: String = rows.iter().enumerate().map(line).collect();
    std::fs::write(path, text).unwrap();
}

#[test]
fn from_the_sets_to_the_judged_sample() {
    let rules = small();
    let categories = &rules["release"]["categories"].as_list().unwrap().to_vec();
    let row = |at: usize| {
        object! {
            "reading": format!("よみ{at}"), "surface": "正", "family": format!("f{at}"),
            "category": &categories[at % categories.len()],
        }
    };
    let rows: Vec<Value> = (0..1760).map(row).collect();
    let sets = [
        ("release-holdout.json", Value::from(rows.clone())),
        ("regression.json", rows[..5].to_vec().into()),
    ];
    let root = repository("ab-judged", &rules, &sets);
    let mut settings = settings(&root);
    settings.change = Some("search".into());
    // v2 puts one in ten right, and a good candidate where v1 has a wrong one.
    let answers = |engine: &str, reading: &str| {
        let late = reading.ends_with('0') && engine == "v1";
        let first = if late { ["他", "正"] } else { ["正", "他"] };
        let last = if engine == "v1" { "誤" } else { "可" };
        words(&[first[0], first[1], "一", "二", "三", "四", "五", last])
    };
    let (result, statuses) = compared(&Made::of(&answers), &settings);
    for name in [
        "release: top1 better",
        "release: long top1 guardrail",
        "purpose: right_removed",
        "safety: full_page",
        "regression: top1",
        "release: failed",
    ] {
        assert_eq!(statuses[name], "passed", "{name}");
    }
    // 1760 alike leave 0.2 points open: too many for this margin.
    assert_eq!(statuses["release: recall@100 not worse"], "failed");
    assert_eq!(statuses["release: listed not worse"], "failed");
    assert_eq!(statuses["purpose: invalid@8"], "not-run");
    let release = &result["sentences"]["release"];
    assert_eq!(release["changed"]["listed"].items().len(), 0);
    let folder = settings.folder.clone();
    let read = |name: &str| std::fs::read_to_string(folder.join(name)).unwrap();
    assert!(!read("report.json").contains("よみ"));
    assert!(read("report.txt").contains("only v1 0  only v2 176"));

    let says = |surface: &str| if surface == "誤" { "invalid" } else { "valid" };
    let sample = table(&folder.join("invalid-sample.tsv"));
    assert!(sample[1..]
        .iter()
        .all(|row| ["", "valid"].contains(&row[2].as_str())));
    let labels = root.join("build/labels.tsv");
    fill(&labels, &sample, says);
    let judge = |labels: &Path, by: &str, answers: Option<&Path>| {
        judged(&root, &folder, labels, by, answers)
    };
    let of = |report: &Value, name: &str| -> String {
        let name = format!("purpose: {name}");
        let mut all = report["conditions"].items();
        let own = all.find(|one| text(&one["name"]) == name).unwrap();
        text(&own["status"]).into()
    };
    let parts = [
        "audit by a person",
        "judged share",
        "invalid@8",
        "invalid_shown@8",
        "invalid@1",
        "invalid_hit@8",
    ];
    let all = |report: &Value| -> BTreeSet<String> {
        parts.iter().map(|name| of(report, name)).collect()
    };
    assert!(judge(&labels, " ", None).is_err());
    // Not drawn yet.
    assert!(judge(&labels, "a model", Some(&labels)).is_err());
    let first = judge(&labels, "a model", None).unwrap();
    assert_eq!(all(&first), BTreeSet::from(["not-run".into()]));
    // Whoever audits must not know how it stands.
    assert!(first.get("invalid").is_none());
    assert!(judge(&labels, "a model", None).is_err());
    let mut names = std::fs::read_dir(&folder).unwrap();
    let made = names.find_map(|entry| {
        let path = entry.unwrap().path();
        let name = path.file_name()?.to_str()?;
        (name.starts_with("audit-") && name.ends_with(".tsv")).then_some(path)
    });
    let made = made.unwrap();
    assert!(!std::fs::read_to_string(&made).unwrap().contains("valid"));
    let drawn = table(&made);
    assert_eq!(drawn.len(), 301);
    let open = judge(&labels, "a model", Some(&made)).unwrap();
    assert_eq!(of(&open, "audit by a person"), "not-run");
    let audit = root.join("build/audited.tsv");
    fill(&audit, &drawn, |_| "valid");
    let failed = judge(&labels, "a model", Some(&audit)).unwrap();
    assert_eq!(of(&failed, "audit by a person"), "failed");
    assert_eq!(of(&failed, "invalid@8"), "not-run");
    assert!(failed.get("invalid").is_none());
    fill(&audit, &drawn, says);
    let last = judge(&labels, "a model", Some(&audit)).unwrap();
    assert_eq!(all(&last), BTreeSet::from(["passed".into()]));
    // Still not adopted: stability, fallbacks, times and contracts are open.
    assert_eq!(last["passed"].as_bool(), Some(false));
    let said = describe(&last);
    assert!(said.contains("invalid@8 of what was judged") && said.contains("labels by a model"));
    // Another model than the audit was drawn for, and labels changed after the audit.
    assert!(judge(&labels, "another model", Some(&audit)).is_err());
    let changed = root.join("build/changed.tsv");
    let other = std::fs::read_to_string(&labels).unwrap();
    std::fs::write(&changed, other.replacen("\tinvalid\t", "\tvalid\t", 1)).unwrap();
    assert!(judge(&changed, "a model", Some(&audit)).is_err());
    std::fs::write(folder.join("release-pages.json"), "{}").unwrap();
    assert!(judge(&labels, "a model", Some(&audit)).is_err());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_set_that_decides_says_its_families() {
    let sets = [("release-holdout.json", pairs(&[["ほし", "星"]]))];
    let root = repository("ab-families", &plain(), &sets);
    let (result, statuses) = compared(&Made::of(&star), &settings(&root));
    assert_eq!(statuses["release: top1 better"], "not-run");
    assert!(result["sentences"].get("release").is_none());
    assert_eq!(uses(&root).items().len(), 0);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_release_holdout_is_opened_only_when_asked_for() {
    let sets = [("release-holdout.json", one_release())];
    let root = repository("ab-asked", &plain(), &sets);
    let mut settings = settings(&root);
    settings.release = false;
    let engines = Made::of(&star);
    let (result, statuses) = compared(&engines, &settings);
    assert_eq!(statuses["release: top1 better"], "not-run");
    assert!(!result["manifest"]["data"].line().contains("release"));
    assert!(!engines.asked.borrow().contains(&"release".to_owned()));
    assert_eq!(uses(&root).items().len(), 0);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_release_holdout_is_opened_once_and_that_is_written_down() {
    let sets = [("release-holdout.json", one_release())];
    let root = repository("ab-once", &plain(), &sets);
    let (result, _) = compared(&Made::of(&star), &settings(&root));
    assert!(result["sentences"].get("release").is_some());
    let ledger = root.join(paths::LEDGER);
    let after = std::fs::read(&ledger).unwrap();
    let found = uses(&root);
    let [one] = found.as_list().unwrap() else {
        panic!("one use")
    };
    assert_eq!(text(&one["status"]), "finished");
    assert_eq!(text(&one["commit"]), "0".repeat(40));
    assert_eq!(text(&one["by"]), BY);
    // Spent: it stays closed, and the ledger as it is.
    let engines = Made::of(&star);
    let (result, statuses) = compared(&engines, &settings(&root));
    assert!(result["sentences"].get("release").is_none());
    assert_eq!(statuses["release: top1 better"], "not-run");
    assert!(!engines.asked.borrow().contains(&"release".to_owned()));
    assert_eq!(std::fs::read(&ledger).unwrap(), after);
    // One that the ledger does not know is not opened either.
    let empty =
        object! {"version": 1usize, "about": "", "sets": Value::map(), "uses": Vec::<Value>::new()};
    std::fs::write(&ledger, empty.line()).unwrap();
    let (result, _) = compared(&Made::of(&star), &settings(&root));
    assert!(result["sentences"].get("release").is_none());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn an_engine_that_does_not_answer_spends_nothing() {
    let sets = [("release-holdout.json", one_release())];
    let root = repository("ab-broken", &plain(), &sets);
    let mut engines = Made::of(&star);
    engines.broken = true;
    assert!(run(&engines, &settings(&root), &|_| {}).is_err());
    assert_eq!(uses(&root).items().len(), 0);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn other_conditions_than_those_of_the_repository_decide_nothing() {
    let sets = [("development.json", pairs(&[["ほし", "星"]]))];
    let root = repository("ab-other", &plain(), &sets);
    let mut settings = settings(&root);
    settings.rules = root.join("build/other.json");
    std::fs::write(&settings.rules, plain().pretty(3)).unwrap();
    let (_, statuses) = compared(&Made::of(&star), &settings);
    let name = "judged by the conditions of the repository";
    assert_eq!(statuses[name], "failed");
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_holdout_is_not_looked_at_as_development() {
    let sets = [("release-holdout.json", one_release())];
    let root = repository("ab-renamed", &plain(), &sets);
    let place = |name: &str| root.join("build/sets").join(name);
    std::fs::copy(place("release-holdout.json"), place("development.json")).unwrap();
    let engines = Made::of(&star);
    assert!(run(&engines, &settings(&root), &|_| {}).is_err());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_external_holdout_is_for_information_only() {
    let external = pairs(&[["ほし", "星"], ["あ", "亜"]]);
    let sets = [
        ("development.json", pairs(&[["ほし", "星"]])),
        (EXTERNAL, external),
    ];
    let root = repository("ab-external", &plain(), &sets);
    // v2 loses everything of the external set.
    let answers = |engine: &str, reading: &str| {
        if engine == "v2" && reading == "あ" {
            words(&["阿"])
        } else {
            words(&["星", "亜"])
        }
    };
    let engines = Made::of(&answers);
    let (without, _) = compared(&engines, &settings(&root));
    assert!(without.get("external").is_none());
    assert!(!engines.asked.borrow().contains(&"external".to_owned()));
    assert_eq!(uses(&root).items().len(), 0);

    let mut asked = settings(&root);
    asked.external = true;
    let (with, _) = compared(&engines, &asked);
    for part in ["conditions", "passed", "decision", "reasons", "sentences"] {
        assert_eq!(with[part], without[part], "{part}");
    }
    let found = &with["external"];
    assert_eq!(
        found["pairs"]["exact"]["recall@8"]["onlyV1"].as_int(),
        Some(1)
    );
    assert_eq!(found["changed"]["listed"].items().len(), 0);
    assert!(!with.line().contains("亜"));
    assert!(describe(&with).contains("for information: it decides nothing"));
    let used = uses(&root);
    let [one] = used.as_list().unwrap() else {
        panic!("one use")
    };
    assert_eq!((text(&one["status"]), text(&one["by"])), ("finished", BY));

    // Refused at the start when the ledger does not have it as one, or it is not there.
    let place = root.join("build/sets").join(EXTERNAL);
    asked.folder = root.join("build/unknown");
    std::fs::write(&place, r#"[["い", "胃"]]"#).unwrap();
    assert!(run(&engines, &asked, &|_| {}).is_err());
    std::fs::remove_file(&place).unwrap();
    asked.folder = root.join("build/missing");
    assert!(run(&engines, &asked, &|_| {}).is_err());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_two_run_under_the_same_worker() {
    let root = folder("ab-prepare");
    let profile = object! {"base_arguments": vec!["--dictionary", "d"], "model": "m"};
    let given = written(&root, &profile);
    let place = root.join("out");
    std::fs::create_dir(&place).unwrap();
    let made = prepare(&given, &place).unwrap();
    let made = made.map(|runtime| Runtime::read(&runtime).unwrap());
    assert_eq!(made[0].executable, made[1].executable);
    let details = made.each_ref().map(|one| {
        let same = Value::Null;
        object! {"engine": &same, "model": &same, "dictionary": &same, "profile": &one.profile}
    });
    assert!(differing(&details).is_empty());
    let engines = made.each_ref().map(Runtime::engine);
    assert_eq!(engines, [Some("v1"), Some("v2")]);
    let mut other = details[1].clone();
    other.set("engine", "another worker");
    assert_eq!(differing(&[details[0].clone(), other]), ["engine"]);
    let mut chosen = profile.clone();
    chosen.set("engine", "v2");
    let given = written(&root, &chosen);
    assert!(prepare(&given, &root.join("again")).is_err());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn time_and_memory_are_apart() {
    let rules = conditions::tests::rules();
    let status = |found: Value| budgets(&found, &rules).map(|one| text(&one["status"]).to_owned());
    let slow = ["SLOWER memory-typed/search: peak 181 MB is over 130 MB"].to_vec();
    let of = |problems: Vec<&str>| object! {"measured": true, "withinBudgets": false, "problems": problems};
    assert_eq!(status(of(slow)), ["passed", "failed"]);
    assert_eq!(status(of(vec![])), ["failed", "failed"]);
    assert_eq!(status(Value::Null), ["not-run", "not-run"]);
    let missing = object! {"measured": false};
    assert_eq!(status(missing), ["not-run", "not-run"]);
}

#[test]
fn slower_is_over_both_limits() {
    let rules = conditions::tests::rules();
    let times = |p50: f64, p95: f64| object! {"p50": p50, "p95": p95};
    let status =
        |v2: Value| text(&latency("x", &times(4.0, 100.0), &v2, &rules)["status"]).to_owned();
    // More than a quarter slower, but not by two milliseconds.
    assert_eq!(status(times(5.5, 100.0)), "passed");
    assert_eq!(status(times(4.0, 136.0)), "failed");
    assert_eq!(status(object! {"p50": 4.0}), "failed");
    assert_eq!(status(Value::Null), "not-run");
}
