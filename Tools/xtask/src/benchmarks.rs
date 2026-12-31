//! A benchmark report against budgets and against an earlier report.
//!
//! Reports made under different conditions are not compared: another machine,
//! build, engine configuration or memory size says nothing about a change in the
//! code.
use crate::failure::{Failure, Result};
use crate::json;
use crate::options::Options;
use serde_json::Value;
use std::path::Path;

const SAME: [&str; 5] = ["machine", "memoryBytes", "build", "engine", "configuration"];
/// A regression has to be both a share and an amount: a hundredth of a
/// millisecond more is noise, however large it is as a share.
const TIME: [(&str, f64, f64); 2] = [("p50", 1.25, 2.0), ("p95", 1.35, 4.0)];
const MEMORY: (f64, u64) = (1.15, 24 << 20);

pub fn run(arguments: &[String]) -> Result<()> {
    let options = Options::parse(arguments, &["--baseline", "--budgets", "--set"], &[], 1)?;
    let (baseline, budgets) = (options.value("--baseline"), options.value("--budgets"));
    if baseline.is_none() && budgets.is_none() {
        return Err(Failure::usage("Give --baseline, --budgets or both"));
    }
    let report = json::read(Path::new(&options.rest[0]))?;
    let mut problems = Vec::new();
    if json::text(&report["conditions"], "build")? != "release" {
        problems.push("Only a release build can be judged".to_string());
    }
    if let Some(budgets) = budgets {
        let set = options.value("--set").unwrap_or("reference");
        let budgets = json::read(Path::new(budgets))?;
        let budgets = budgets
            .get(set)
            .ok_or_else(|| Failure::from(format!("No budgets named {set}")))?;
        problems.extend(over_budget(&report, budgets)?);
    }
    if let Some(baseline) = baseline {
        let before = json::read(Path::new(baseline))?;
        let changed = differences(&before, &report)?;
        if !changed.is_empty() {
            return Err(Failure::new(
                2,
                format!(
                    "Not comparable, measured under other conditions: {}",
                    changed.join(", ")
                ),
            ));
        }
        problems.extend(regressions(&before, &report)?);
    }
    for problem in &problems {
        println!("SLOWER {problem}");
    }
    if !problems.is_empty() {
        return Err(Failure::reported());
    }
    println!(
        "Benchmark: {} scenarios within limits",
        json::list(&report, "scenarios")?.len()
    );
    Ok(())
}

fn number(value: &Value, field: &str) -> Result<f64> {
    value[field]
        .as_f64()
        .ok_or_else(|| Failure::from(format!("No number in the field {field}")))
}

fn whole(value: &Value, field: &str) -> Result<u64> {
    value[field]
        .as_u64()
        .ok_or_else(|| Failure::from(format!("No whole number in the field {field}")))
}

/// The limits of one kind; none if the budgets do not name it.
fn limits<'a>(budgets: &'a Value, kind: &str) -> Result<Vec<(&'a String, &'a Value)>> {
    match budgets.get(kind) {
        None => Ok(Vec::new()),
        Some(limits) => Ok(json::object(limits)?.iter().collect()),
    }
}

fn named<'a>(items: &'a [Value], field: &str, name: &str) -> Option<&'a Value> {
    items.iter().rfind(|item| item[field] == name)
}

fn over_budget(report: &Value, budgets: &Value) -> Result<Vec<String>> {
    let mut problems = Vec::new();
    let scenarios = json::list(report, "scenarios")?;
    for (name, limits) in limits(budgets, "milliseconds")? {
        let Some(scenario) = named(scenarios, "id", name) else {
            problems.push(format!("{name}: not measured"));
            continue;
        };
        let times = &scenario["milliseconds"];
        let (samples, failures, timeouts) = (
            whole(times, "samples")?,
            whole(times, "failures")?,
            whole(times, "timeouts")?,
        );
        let needed = match limits.get("samples") {
            None => 1,
            Some(_) => whole(limits, "samples")?,
        };
        if samples < needed || failures > 0 || timeouts > 0 {
            problems.push(format!(
                "{name}: {samples} samples, {failures} failures, {timeouts} timeouts"
            ));
        }
        for (key, limit) in json::object(limits)? {
            if key == "samples" {
                continue;
            }
            let time = number(times, key)?;
            if time > number(limits, key)? {
                problems.push(format!("{name}: {key} {time:.2} ms is over {limit} ms"));
            }
        }
    }
    let states = json::list(report, "memory")?;
    let budgets = limits(budgets, "peakFootprintMegabytes")?;
    for (name, limit) in &budgets {
        let (state, process) = name
            .split_once('/')
            .ok_or_else(|| Failure::from(format!("{name}: not a state and a process")))?;
        let found = named(states, "id", state)
            .and_then(|state| state["processes"].as_array())
            .and_then(|processes| {
                let does = |found: &&Value| {
                    let name = found["name"].as_str().unwrap_or("");
                    name.split('+').any(|part| part == process)
                };
                processes.iter().rfind(does)
            });
        let Some(found) = found else {
            problems.push(format!("{name}: not measured"));
            continue;
        };
        let megabytes = |limit: &Value| {
            limit
                .as_u64()
                .ok_or_else(|| Failure::from(format!("{name}: the limit is not a whole number")))
        };
        // One process that does the work of several has what they have together.
        let mut limit = megabytes(limit)?;
        for part in json::text(found, "name")?.split('+') {
            let other = format!("{state}/{part}");
            if part != process {
                if let Some((_, more)) = budgets.iter().find(|(name, _)| **name == other) {
                    limit += megabytes(more)?;
                }
            }
        }
        let peak = whole(found, "peakFootprintBytes")?;
        if peak > limit << 20 {
            problems.push(format!("{name}: peak {} MB is over {limit} MB", peak >> 20));
        }
    }
    Ok(problems)
}

fn differences(before: &Value, after: &Value) -> Result<Vec<&'static str>> {
    let mut found = Vec::new();
    for key in SAME {
        let of = |report: &Value| {
            report["conditions"]
                .get(key)
                .cloned()
                .ok_or_else(|| Failure::from(format!("No condition {key}")))
        };
        if of(before)? != of(after)? {
            found.push(key);
        }
    }
    Ok(found)
}

fn regressions(before: &Value, after: &Value) -> Result<Vec<String>> {
    let mut problems = Vec::new();
    let (old, new) = (
        json::list(before, "scenarios")?,
        json::list(after, "scenarios")?,
    );
    for scenario in new {
        let name = json::text(scenario, "id")?;
        let Some(previous) = named(old, "id", name) else {
            continue;
        };
        let (previous, times) = (&previous["milliseconds"], &scenario["milliseconds"]);
        for (key, share, amount) in TIME {
            // The tail of a few samples is only their slowest one.
            if key == "p95" && whole(previous, "samples")?.min(whole(times, "samples")?) < 20 {
                continue;
            }
            let (was, now) = (number(previous, key)?, number(times, key)?);
            if now > was * share && now > was + amount {
                problems.push(format!("{name}: {key} {was:.2} -> {now:.2} ms"));
            }
        }
    }
    for scenario in old {
        let name = json::text(scenario, "id")?;
        if named(new, "id", name).is_none() {
            problems.push(format!("{name}: no longer measured"));
        }
    }
    let old = json::list(before, "memory")?;
    for state in json::list(after, "memory")? {
        let id = json::text(state, "id")?;
        for process in json::list(state, "processes")? {
            let name = json::text(process, "name")?;
            let previous = old
                .iter()
                .filter(|state| state["id"] == id)
                .filter_map(|state| state["processes"].as_array())
                .find_map(|processes| named(processes, "name", name));
            let Some(previous) = previous else {
                continue;
            };
            // What the measuring program holds at the moment comes and goes.
            let keys: &[&str] = match name {
                "client" => &["peakFootprintBytes"],
                _ => &["footprintBytes", "peakFootprintBytes"],
            };
            for key in keys {
                let (was, now) = (whole(previous, key)?, whole(process, key)?);
                if now as f64 > was as f64 * MEMORY.0 && now > was + MEMORY.1 {
                    problems.push(format!(
                        "{id}/{name}: {key} {} -> {} MB",
                        was >> 20,
                        now >> 20
                    ));
                }
            }
        }
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{arguments, Folder};
    use serde_json::json;

    struct Report {
        p50: f64,
        p95: f64,
        samples: u64,
        peak: u64,
        failures: u64,
    }

    const USUAL: Report = Report {
        p50: 20.0,
        p95: 30.0,
        samples: 50,
        peak: 400,
        failures: 0,
    };

    impl Report {
        fn json(&self) -> Value {
            let (p95, peak) = (self.p95, self.peak << 20);
            json!({"conditions": {"machine": "m", "memoryBytes": 1, "build": "release", "engine": "configured", "configuration": "c", "commit": "x"},
                "scenarios": [{"id": "miss", "milliseconds": {"samples": self.samples, "p50": self.p50, "p95": p95, "p99": p95, "max": p95, "failures": self.failures, "timeouts": 0}}],
                "memory": [{"id": "long", "processes": [{"name": "ranker", "footprintBytes": peak, "peakFootprintBytes": peak}]}]})
        }
    }

    fn found(before: Report, after: Report) -> usize {
        regressions(&before.json(), &after.json()).unwrap().len()
    }

    #[test]
    fn noise_is_not_a_regression() {
        assert_eq!(
            found(
                USUAL,
                Report {
                    p50: 22.0,
                    p95: 36.0,
                    peak: 420,
                    ..USUAL
                }
            ),
            0
        );
        assert_eq!(
            found(
                Report {
                    p50: 0.1,
                    p95: 0.2,
                    ..USUAL
                },
                Report {
                    p50: 0.4,
                    p95: 0.9,
                    ..USUAL
                }
            ),
            0
        );
    }

    #[test]
    fn slower_and_larger_are_found() {
        assert_eq!(
            found(
                USUAL,
                Report {
                    p50: 30.0,
                    p95: 50.0,
                    peak: 600,
                    ..USUAL
                }
            ),
            4
        );
        assert_eq!(
            found(
                Report {
                    samples: 5,
                    ..USUAL
                },
                Report {
                    samples: 5,
                    p95: 90.0,
                    ..USUAL
                }
            ),
            0
        );
    }

    #[test]
    fn a_missing_scenario_is_found() {
        let mut after = USUAL.json();
        after["scenarios"] = json!([]);
        assert_eq!(
            regressions(&USUAL.json(), &after).unwrap(),
            ["miss: no longer measured"]
        );
    }

    #[test]
    fn other_conditions_are_not_compared() {
        let mut after = USUAL.json();
        after["conditions"]["machine"] = json!("n");
        assert_eq!(differences(&USUAL.json(), &after).unwrap(), ["machine"]);
        let mut after = USUAL.json();
        after["conditions"]["commit"] = json!("y");
        assert!(differences(&USUAL.json(), &after).unwrap().is_empty());
    }

    #[test]
    fn budgets() {
        let budgets = json!({"milliseconds": {"miss": {"p95": 40, "samples": 20}}, "peakFootprintMegabytes": {"long/ranker": 500}});
        let over = |report: Report, budgets: &Value| over_budget(&report.json(), budgets).unwrap();
        assert!(over(USUAL, &budgets).is_empty());
        assert_eq!(
            over(
                Report {
                    p95: 41.0,
                    peak: 501,
                    ..USUAL
                },
                &budgets
            ),
            [
                "miss: p95 41.00 ms is over 40 ms",
                "long/ranker: peak 501 MB is over 500 MB"
            ]
        );
        assert_eq!(
            over(
                Report {
                    samples: 3,
                    ..USUAL
                },
                &budgets
            )
            .len(),
            1
        );
        assert_eq!(
            over(
                Report {
                    failures: 1,
                    ..USUAL
                },
                &budgets
            )
            .len(),
            1
        );
        assert_eq!(
            over(USUAL, &json!({"milliseconds": {"other": {"p95": 1}}})).len(),
            1
        );
        assert_eq!(
            over(USUAL, &json!({"peakFootprintMegabytes": {"long/other": 1}})).len(),
            1
        );
        assert!(over_budget(
            &USUAL.json(),
            &json!({"milliseconds": {"miss": {"p42": 1}}})
        )
        .is_err());
    }

    #[test]
    fn one_process_for_two_has_the_budgets_of_both() {
        let budgets = json!({"peakFootprintMegabytes": {"long/ranker": 300, "long/search": 130, "other/search": 900}});
        let over = |peak: u64| {
            let mut report = Report { peak, ..USUAL }.json();
            report["memory"][0]["processes"][0]["name"] = json!("ranker+search");
            let other =
                json!({"id": "other", "processes": [{"name": "search", "peakFootprintBytes": 0}]});
            report["memory"].as_array_mut().unwrap().push(other);
            over_budget(&report, &budgets).unwrap()
        };
        assert!(over(430).is_empty());
        assert_eq!(
            over(431),
            [
                "long/ranker: peak 431 MB is over 430 MB",
                "long/search: peak 431 MB is over 430 MB"
            ]
        );
        // Without the other one, only its own.
        assert_eq!(over_budget(&USUAL.json(), &budgets).unwrap().len(), 3);
    }

    #[test]
    fn exit_codes_tell_slower_from_not_comparable() {
        let folder = Folder::new();
        let mut other = USUAL.json();
        other["conditions"]["machine"] = json!("n");
        let mut debug = USUAL.json();
        debug["conditions"]["build"] = json!("debug");
        let slow = Report { p50: 90.0, ..USUAL }.json();
        folder.write(
            "budgets",
            r#"{"reference": {"milliseconds": {"miss": {"p50": 40}}}, "ci": {}}"#,
        );
        for (name, report) in [
            ("usual", USUAL.json()),
            ("slow", slow),
            ("other", other),
            ("debug", debug),
        ] {
            folder.write(name, report.to_string());
        }
        let code = |texts: &[&str]| {
            let texts: Vec<String> = arguments(texts)
                .into_iter()
                .map(|text| {
                    if text.starts_with('-') || text == "ci" {
                        text
                    } else {
                        folder.path(&text).display().to_string()
                    }
                })
                .collect();
            run(&texts).map_or_else(|failure| failure.code, |()| 0)
        };
        for (texts, expected) in [
            (&["usual", "--budgets", "budgets"][..], 0),
            (&["usual", "--baseline", "usual"], 0),
            (&["slow", "--budgets", "budgets"], 1),
            (&["slow", "--budgets", "budgets", "--set", "ci"], 0),
            (&["slow", "--baseline", "usual"], 1),
            (&["other", "--baseline", "usual"], 2),
            (&["debug", "--budgets", "budgets"], 1),
            (&["none", "--budgets", "budgets"], 1),
            (&["usual"], 2),
            (&["usual", "--budgets"], 2),
        ] {
            assert_eq!(code(texts), expected, "{texts:?}");
        }
    }
}
