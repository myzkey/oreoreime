//! The small comparison of every change, without engine data: a made-up dictionary and
//! the readings of Tests/Fixtures/v2-ab-fixed.json go through the search program as v1
//! and as v2. Seconds, and the same each time.
use super::{
    conditions::{self, hard, no_worse, Rules, ENGINES},
    count::{changed, tally, Compared, Expected},
    file, name_of,
};
use crate::{
    child::Lines,
    error::{refused, unusable, Error, Result},
    evaluate::DEEP,
    object, paths,
    sentences::Seen,
    value::{Map, Value},
};
use std::{
    collections::BTreeMap,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::Instant,
};

const WHO: [&str; 3] = ["engine", "adapter", "fallback"];
/// The rules of the profile, as the worker of the app has them.
const ARGUMENTS: &str = "import json, sys; sys.path.insert(0, sys.argv[1]); from contracts import engine_arguments; print(json.dumps([engine_arguments(profile) for profile in json.load(sys.stdin)]))";

/// The answer as it was written, and how long it took; None when there was none.
type Answer = (Option<Vec<u8>>, Option<f64>);

/// The search program, asked one reading at a time, so that each is timed.
fn answers(
    program: &Path,
    arguments: &[String],
    readings: &[&str],
    timeout: f64,
) -> Result<Vec<Answer>> {
    let started = Lines::start(Command::new(program).args(arguments));
    let mut search = started.map_err(|e| Error::Unusable(format!("{}: {e}", program.display())))?;
    let mut gone = false;
    let ask = |reading: &&str| {
        if gone {
            return (None, None);
        }
        let started = Instant::now();
        search.send(&object! {"reading": *reading, "limit": DEEP});
        match search.answer(timeout) {
            Ok(answer) => (Some(answer), Some(started.elapsed().as_secs_f64() * 1000.0)),
            Err(_) => {
                search.close();
                gone = true;
                (None, None)
            }
        }
    };
    Ok(readings.iter().map(ask).collect())
}

fn parsed(answer: &Answer) -> Option<Value> {
    Value::parse(answer.0.as_ref()?).ok()
}

/// The candidates; who answered is in the answer too: v2 says so, and why v1 stood in.
fn surfaces(answer: Option<&Value>) -> Seen {
    let answer = answer.filter(|answer| crate::store::fault(answer).is_none())?;
    let words = answer["surfaces"].as_list()?.iter();
    words.map(|word| word.as_str().map(str::to_owned)).collect()
}

/// What the program is started with for each of the profiles, by the engine's own code.
fn engine_arguments(root: &Path, profiles: Vec<Value>) -> Result<Vec<Vec<String>>> {
    let run = || -> std::io::Result<_> {
        let mut child = Command::new("python3")
            .args(["-B", "-c", ARGUMENTS])
            .arg(root.join("Packages/CorpusIME/Python"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        if let Some(mut input) = child.stdin.take() {
            input.write_all(Value::from(profiles).line().as_bytes())?;
        }
        child.wait_with_output()
    };
    let done = run().map_err(|e| Error::Unusable(format!("python3: {e}")))?;
    let found = Value::parse(&done.stdout).ok().and_then(|value| {
        let words = |list: &Value| -> Option<Vec<String>> {
            let words = list.as_list()?.iter();
            words.map(|word| word.as_str().map(str::to_owned)).collect()
        };
        value.as_list()?.iter().map(words).collect()
    });
    match found {
        Some(found) if done.status.success() => Ok(found),
        _ => unusable("contracts.py did not say how the search is started"),
    }
}

pub fn fixed(root: &Path, program: &Path, rules: &Rules) -> Result<Value> {
    let folder = std::env::temp_dir().join(format!("ime-quality-ab-{}", std::process::id()));
    let made = Command::new("cargo")
        .args(["run", "--quiet", "--locked", "--manifest-path"])
        .arg(root.join("Tools/xtask/Cargo.toml"))
        .args(["--", "make-test-dictionary"])
        .arg(&folder)
        .status();
    let result = match made {
        Ok(status) if status.success() => compare(root, program, &folder, rules),
        _ => unusable("the made-up dictionary was not made"),
    };
    let _ = std::fs::remove_dir_all(&folder);
    result
}

/// Passes only when every reading was answered by both, v2 answered for itself, nothing
/// is worse, and v1 again is what it was.
fn compare(root: &Path, program: &Path, dictionary: &Path, rules: &Rules) -> Result<Value> {
    let ci = &rules.ci;
    let fixture = root.join(&ci.fixture);
    let given = paths::limited(root, &fixture, paths::MAX_FILE)?;
    let given = Value::parse(&given).unwrap_or(Value::Null);
    let given = given["readings"].as_list().unwrap_or_default();
    let mut items: Vec<(&str, Expected)> = Vec::new();
    for item in given {
        let Some(reading) = item["reading"].as_str() else {
            return refused(format!("{}: an item has no reading", ci.fixture));
        };
        let category = item["category"].as_str().unwrap_or("all");
        items.push((reading, (item["expect"].as_str(), category)));
    }
    if items.is_empty() {
        return refused(format!("{}: no readings", ci.fixture));
    }
    let readings: Vec<&str> = items.iter().map(|item| item.0).collect();
    let place = |name: &str| dictionary.join(name).display().to_string();
    let base: Vec<String> = vec![
        "--dictionary".into(),
        dictionary.display().to_string(),
        "--context-model".into(),
        place("context.bin"),
        "--word-model".into(),
        place("words.bin"),
        "--weights".into(),
        "[1,1,0.5,0.5,0.5,0,0,0,0]".into(),
    ];
    // The one setting, both ways and left out, as the app reads it.
    let profile = object! {"base_arguments": base.clone()};
    let choosing = |engine: &str| {
        let mut profile = profile.clone();
        profile.set("engine", engine);
        profile
    };
    let profiles = vec![choosing("v1"), choosing("v2"), profile.clone()];
    let chosen = engine_arguments(root, profiles)?;
    let with = |engine: &str| {
        let more = ["--engine".to_owned(), engine.to_owned()];
        [&base[..], &more].concat()
    };
    let [by_v1, by_v2, by_none] = &chosen[..] else {
        return unusable("contracts.py answered for other profiles");
    };
    let ask = |arguments: &[String]| answers(program, arguments, &readings, ci.timeout_seconds);
    let raw = [ask(by_v1)?, ask(by_v2)?];
    let (unnamed, named) = (ask(by_none)?, ask(&with("v1"))?);

    let told = raw
        .each_ref()
        .map(|answers| answers.iter().map(parsed).collect::<Vec<Option<Value>>>());
    let lists = told.each_ref().map(|answers| {
        let seen = answers.iter().map(|answer| surfaces(answer.as_ref()));
        seen.collect::<Vec<Seen>>()
    });
    let expected: Vec<Expected> = items.iter().map(|item| item.1).collect();
    let mut metrics = Value::map();
    for (at, engine) in ENGINES.into_iter().enumerate() {
        let spent: Vec<Option<f64>> = raw[at].iter().map(|answer| answer.1).collect();
        let mut found = tally(&expected, &lists[at], &spent);
        let instead = |answer: &&Option<Value>| {
            let why = answer.as_ref().map(|answer| &answer["fallback"]);
            why.is_some_and(|why| why.as_str().is_some_and(|why| !why.is_empty()))
        };
        let mut groups = found["groups"].clone();
        let mut all = groups["all"].clone();
        all.set("fallbacks", told[at].iter().filter(instead).count());
        groups.set("all", all);
        found.set("groups", groups);
        metrics.set(engine, found);
    }
    let mut answered: BTreeMap<String, usize> = BTreeMap::new();
    for (answer, seen) in told[1].iter().zip(&lists[1]) {
        // One that could not be used says nothing of who gave it.
        let who = answer.as_ref().filter(|_| seen.is_some());
        let who = who.and_then(|answer| answer["engine"].as_str());
        *answered.entry(who.unwrap_or("v1").into()).or_default() += 1;
    }
    let compared: Vec<Compared> = given
        .iter()
        .zip(&readings)
        .map(|(item, reading)| Compared {
            reading,
            category: item["category"].as_str(),
            held: false,
        })
        .collect();
    let difference = changed(&compared, &lists[0], &lists[1]);
    // Not by bytes: v2 says who answered, which v1 never does.
    let plain = |answer: &Option<Value>| answer.as_ref().map(|answer| answer.without(&WHO));
    let unlike = told[0]
        .iter()
        .zip(&told[1])
        .filter(|(one, other)| plain(one) != plain(other))
        .count();
    let failed = lists
        .each_ref()
        .map(|lists| lists.iter().filter(|seen| seen.is_none()).count());
    let all = [&metrics["v1"], &metrics["v2"]].map(|found| &found["groups"]["all"]);
    let mut conditions = no_worse("fixed", Some(all), &ci.no_worse, &ci.no_more);
    let itself = answered.get("v2") == Some(&items.len()) && answered.len() == 1;
    let who: Vec<String> = answered
        .iter()
        .map(|(name, count)| format!("{name} {count}"))
        .collect();
    let texts = |answers: &[Answer]| -> Vec<Option<Vec<u8>>> {
        answers.iter().map(|answer| answer.0.clone()).collect()
    };
    let (unnamed, named, first) = (texts(&unnamed), texts(&named), texts(&raw[0]));
    let alike = unnamed == named && named == first && unnamed.iter().all(Option::is_some);
    let arguments = *by_none == base && *by_v1 == base && *by_v2 == with("v2");
    conditions.extend([
        hard(
            "fixed: every reading answered by both",
            Some(failed == [0, 0]),
            format!("v1 {} failed, v2 {} failed", failed[0], failed[1]),
        ),
        hard(
            "fixed: v2 answered for itself",
            Some(itself),
            who.join(", "),
        ),
        hard(
            "rollback: \"engine\": \"v1\" gives the arguments v1 always had",
            Some(arguments),
            "profile engine v1 -> base arguments",
        ),
        hard(
            "rollback: v1 named and unnamed answer alike, byte for byte",
            Some(alike),
            format!("{} readings", items.len()),
        ),
    ]);
    let fine = conditions.iter().all(conditions::passed);
    let answered = answered.into_iter().collect::<Map>();
    let adoption = root.join(conditions::ADOPTION);
    Ok(object! {
        "fixture": object! {"file": name_of(root, &fixture), "sha256": file(&fixture)?, "readings": items.len()},
        "adoption": object! {"file": conditions::ADOPTION, "sha256": file(&adoption)?},
        "metrics": metrics,
        "answeredBy": answered,
        "changed": difference,
        "answersThatDiffer": unlike,
        "conditions": conditions,
        "passed": fine,
    })
}

#[cfg(test)]
mod tests {
    use super::super::conditions::tests::{root, rules};
    use super::*;
    use crate::runtime::tests::folder;
    use std::os::unix::fs::PermissionsExt;

    /// A search program made up for the tests: it knows the fixture's answers, and goes
    /// wrong as v2 in one way.
    fn compared(how: &str) -> Value {
        let folder = folder(&format!("ab-fixed-{how}"));
        let given = std::fs::read(root().join(&rules().ci.fixture)).unwrap();
        let given = Value::parse(&given).unwrap();
        let mut tables = [String::new(), String::new()];
        for (at, item) in given["readings"].items().enumerate() {
            let reading = item["reading"].as_str().unwrap();
            let right = item["expect"].as_str().unwrap();
            let mut words = vec![right, reading];
            let plain = object! {"surfaces": words.clone(), "phrases": Value::Null};
            tables[0] += &format!("{reading}\t{}\n", plain.line());
            if how == "dies" && at >= 3 {
                continue;
            }
            if how == "worse" && at == 0 {
                words.reverse();
            }
            let mut answer = object! {"surfaces": words, "phrases": Value::Null, "engine": "v2", "adapter": 1usize};
            if how == "fallback" {
                answer.set("engine", "v1");
                answer.set("fallback", "timeout");
            }
            tables[1] += &format!("{reading}\t{}\n", answer.line());
        }
        for (engine, table) in ENGINES.iter().zip(tables) {
            std::fs::write(folder.join(engine), table).unwrap();
        }
        let script = r#"#!/bin/sh
case "$*" in *"--engine v2"*) own=v2;; *) own=v1;; esac
while read -r line; do
  reading=${line#*'"reading": "'}
  found=$(grep -m1 "^${reading%%\"*}	" "$(dirname "$0")/$own") || exit 1
  echo "OREOREIME:${found#*	}"
done
"#;
        let program = folder.join("search");
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let found = compare(&root(), &program, Path::new("no dictionary"), &rules()).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        found
    }

    fn failed(found: &Value) -> Vec<&str> {
        let open = |one: &&Value| !conditions::passed(one);
        let names = found["conditions"].items().filter(open);
        names.map(|one| one["name"].as_str().unwrap()).collect()
    }

    fn fine(found: &Value) -> bool {
        found["passed"].as_bool().unwrap()
    }

    #[test]
    fn alike_passes_and_shows_no_change() {
        let found = compared("alike");
        assert!(fine(&found), "{:?}", failed(&found));
        assert_eq!(found["changed"]["count"].as_int(), Some(0));
        assert_eq!(found["answersThatDiffer"].as_int(), Some(0));
        assert_eq!(found["answeredBy"]["v2"], found["fixture"]["readings"]);
    }

    #[test]
    fn worse_fails_and_is_listed() {
        let found = compared("worse");
        assert!(!fine(&found));
        assert_eq!(failed(&found), ["fixed: top1"]);
        assert_eq!(found["changed"]["listed"].items().len(), 1);
    }

    #[test]
    fn v1_standing_in_for_v2_is_not_a_comparison() {
        let found = compared("fallback");
        assert!(!fine(&found));
        assert_eq!(
            failed(&found),
            ["fixed: fallbacks", "fixed: v2 answered for itself"]
        );
    }

    #[test]
    fn no_answer_is_no_pass() {
        let found = compared("dies");
        assert!(!fine(&found));
        assert!(failed(&found).contains(&"fixed: every reading answered by both"));
    }
}
