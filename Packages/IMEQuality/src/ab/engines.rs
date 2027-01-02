//! The engines themselves, asked through the app's own code (the probe), and the
//! programs that test them. The comparison knows them only by the trait, so that it can
//! be tested with made-up ones.
use super::{
    behaviour::{self, Plan, Side},
    conditions::{Rules, CONTRACTS},
    count::Lists,
    Say,
};
use crate::{
    collect::{self, Options},
    diagnose::{self, Stages},
    error::{refused, Result},
    evaluate, fingerprints, importers, object,
    probe::{Answers, Probe, Setting, Typed},
    runtime::Runtime,
    sentences::{surfaces, Item, Seen, Variant},
    store::{fault, Source, Store},
    value::{Map, Value},
};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{atomic::AtomicBool, Arc},
    time::{Duration, Instant},
};

pub trait Engines {
    /// One hash for each part, and what they were made of.
    fn fingerprints(&self, runtime: &Path) -> Result<(Value, Value)>;
    fn commit(&self) -> Result<String>;
    /// An error unless it answers with all that it is configured to have.
    fn check(&self, runtime: &Path) -> Result<()>;
    /// A measurement of a fixed dataset.
    fn benchmark(&self, runtime: &Path, store: &Path, dataset: &str, jobs: usize) -> Result<Value>;
    fn sentences(&self, runtime: &Path, readings: &[&str], name: &str) -> Result<Vec<Lists>>;
    fn session(&self, runtime: &Path) -> Result<Box<dyn Stages>>;
    /// EngineContractTests --benchmark, judged by these budgets.
    fn times(&self, runtime: &Path, output: &Path, budgets: &str, set: &str) -> Result<Value>;
    /// Whether the contract test of this name passed.
    fn contract(&self, runtime: &Path, name: &str, output: &Path) -> bool;
    /// How the worker of each side behaves while used (`behaviour`).
    fn behaviour(
        &self,
        sides: &[Side],
        items: &[Item],
        rows: &[Variant],
        plan: &Plan,
        rules: &Rules,
    ) -> Result<Value>;
}

/// The engine's own memory in each state of EngineContractTests' benchmark: the most that
/// its processes had held by then (peak footprint), the client's left out.
fn worker_memory(report: &Value) -> Value {
    let states = report["memory"].items().map(|state| {
        let id = state["id"].as_str().unwrap_or_default().to_owned();
        let engine = state["processes"]
            .items()
            .filter(|p| p["name"].as_str().is_some_and(|n| n != "client"))
            .filter_map(|p| p["peakFootprintBytes"].as_int())
            .sum::<i64>();
        (id, Value::from(engine))
    });
    states.collect::<Map>().into()
}

pub struct Real<'a> {
    pub root: &'a Path,
    pub say: Say<'a>,
}

fn last_line(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    text.trim().lines().last().unwrap_or("failed").to_owned()
}

/// A line every ten seconds, for whoever waits.
fn progress<'a>(say: Say<'a>) -> impl FnMut(usize, usize, usize) + 'a {
    let started = Instant::now();
    let mut last = started;
    move |count, total, failed| {
        let now = Instant::now();
        if now - last < Duration::from_secs(10) && count != total {
            return;
        }
        last = now;
        let each = (now - started).as_secs_f64() / count.max(1) as f64;
        let left = each * (total - count) as f64 / 60.0;
        say(&format!(
            "{count}/{total}, {failed} failed, about {left:.0} minutes left"
        ));
    }
}

/// A probe whose engine is ready. The worker in Rust answers its first requests from the
/// dictionary alone while it opens the model, and the app does not say so; `check` has
/// seen that it does open it.
fn probe(root: &Path, runtime: &Path, stop: Arc<AtomicBool>) -> Result<Probe> {
    let setting = Setting {
        engine: Some(runtime),
        stop,
        ..Setting::default()
    };
    let mut probe = Probe::start(root, setting)?;
    Runtime::read(runtime)?;
    probe.ask("ready", Typed::Reading("きょう"), &["diagnostic"], 1)?;
    std::thread::sleep(Duration::from_secs(2));
    Ok(probe)
}

/// The first of these lists that there is.
fn pick(seen: &[Value], places: &[(&str, &str)]) -> Seen {
    let list = |(mode, stage): &(&str, &str)| {
        let own =
            |o: &&Value| o["mode"].as_str() == Some(mode) && o["stage"].as_str() == Some(stage);
        seen.iter().find(own).and_then(surfaces)
    };
    places.iter().find_map(list)
}

impl Engines for Real<'_> {
    fn fingerprints(&self, runtime: &Path) -> Result<(Value, Value)> {
        fingerprints::engine(self.root, runtime)
    }

    fn commit(&self) -> Result<String> {
        fingerprints::commit(self.root)
    }

    fn check(&self, runtime: &Path) -> Result<()> {
        Runtime::read(runtime)?.check()
    }

    fn benchmark(&self, runtime: &Path, place: &Path, dataset: &str, jobs: usize) -> Result<Value> {
        let (records, described) = evaluate::dataset(self.root, dataset)?;
        let options = Options {
            jobs,
            ..Options::default()
        };
        let (parts, details) = self.fingerprints(runtime)?;
        let ids: Value = records.iter().map(|record| record["id"].clone()).collect();
        let mut prints = parts.clone();
        prints.set("commit", self.commit()?);
        prints.set("input", ids.digest());
        prints.set("config", options.shaping().digest());
        let store = Store::create(self.root, place)?;
        importers::repository(&store, self.root)?;
        let source = Source {
            name: dataset,
            sha256: described["inputs_sha256"].as_str().unwrap_or_default(),
            kind: "synthetic",
            license: "MIT",
            origin: "benchmark",
            publishable: true,
        };
        let source = store.add_source(&source)?.0;
        store.add_inputs(source, &records)?;
        let run = format!("ab-{}", place.file_stem().unwrap_or_default().display());
        let content = object! {
            "inputs": records.len(), "options": options.shaping(), "generator": &described, "engine": details,
            "environment": evaluate::environment(), "jobs": options.jobs,
        };
        let manifest = store.add_manifest("run", &content)?;
        store.start_run(&run, &prints, described["seed"].as_int(), &manifest)?;
        let start = |stop| probe(self.root, runtime, stop);
        let counts = collect::collect(&store, &run, &records, &options, start, progress(self.say))?;
        if counts.failed > 0 {
            (self.say)(&format!("  {} of {} failed", counts.failed, counts.asked));
        }
        if self.fingerprints(runtime)?.0 != parts {
            return refused("the engine changed while it was measured");
        }
        let value = evaluate::measure(&store, &run, &(records, described), None)?;
        // Both runs are named alike, so that they can be compared as runs of one thing.
        let mut about = value["run"].clone();
        about.set("id", "ab");
        about.set("created", "");
        let mut value = value.without(&["id"]);
        value.set("run", about);
        Ok(evaluate::sealed(value))
    }

    fn sentences(&self, runtime: &Path, readings: &[&str], name: &str) -> Result<Vec<Lists>> {
        let start = || probe(self.root, runtime, Arc::default());
        let mut current = start()?;
        let mut ask = |id: String, reading: &str, modes: &[&str]| -> Result<Vec<Value>> {
            match current.ask(&id, Typed::Reading(reading), modes, 100) {
                Ok(answer) => {
                    let fine = answer["observations"]
                        .items()
                        .filter(|o| fault(o).is_none());
                    Ok(fine.cloned().collect())
                }
                // One reading fails, and is counted as failed.
                Err(_) => {
                    current = start()?;
                    Ok(Vec::new())
                }
            }
        };
        let mut found = Vec::new();
        for (number, reading) in readings.iter().enumerate() {
            let started = Instant::now();
            let seen = ask(format!("s{number}"), reading, &["conversion"])?;
            let conversion = pick(&seen, &[("conversion", "presented")]);
            let spent = started.elapsed().as_secs_f64() * 1000.0;
            // After the time was taken: it asks the engine for the same again.
            let more = ask(format!("a{number}"), reading, &["diagnostic", "suggestion"])?;
            let typing = [("suggestion", "corrected"), ("suggestion", "presented")];
            found.push(Lists {
                milliseconds: conversion.is_some().then_some(spent),
                conversion,
                automatic: pick(&more, &typing),
                kept: pick(&more, &[("diagnostic", "ranked")]),
            });
            if (number + 1) % 500 == 0 {
                (self.say)(&format!("  {name}: {}/{}", number + 1, readings.len()));
            }
        }
        Ok(found)
    }

    fn session(&self, runtime: &Path) -> Result<Box<dyn Stages>> {
        let session = diagnose::Session::start(self.root, runtime, true)?;
        Ok(Box::new(session))
    }

    fn times(&self, runtime: &Path, output: &Path, budgets: &str, set: &str) -> Result<Value> {
        let made = Command::new("swift")
            .args(["run", "-c", "release", "EngineContractTests"])
            .args(["--benchmark", "--output"])
            .arg(output)
            .current_dir(self.root)
            .env("OREOREIME_ENGINE_CONFIG", runtime)
            .stdout(Stdio::null())
            .output();
        let report = std::fs::read(output)
            .ok()
            .and_then(|bytes| Value::parse(&bytes).ok());
        let report = match (made, report) {
            (Ok(done), Some(report)) if done.status.success() => report,
            (made, _) => {
                let why = made.map_or_else(|e| e.to_string(), |done| last_line(&done.stderr));
                return Ok(object! {"measured": false, "detail": vec![why]});
            }
        };
        let checked = Command::new("cargo")
            .args(["run", "--quiet", "--locked", "--manifest-path"])
            .arg(self.root.join("Tools/xtask/Cargo.toml"))
            .args(["--", "compare-benchmarks"])
            .arg(output)
            .arg("--budgets")
            .arg(self.root.join(budgets))
            .args(["--set", set])
            .current_dir(self.root)
            .output();
        let (within, said) = checked.map_or_else(
            |_| (false, String::new()),
            |done| {
                let said = String::from_utf8_lossy(&done.stdout).into_owned();
                (done.status.success(), said)
            },
        );
        let problems = said.lines().filter(|line| line.starts_with("SLOWER"));
        let some = |value: &Value, names: &[&str]| -> Value {
            let known = names
                .iter()
                .filter_map(|name| Some((*name, value.get(name)?)));
            let known = known.map(|(name, value)| (name.to_owned(), value.clone()));
            known.collect::<Map>().into()
        };
        let scenarios = report["scenarios"].items().map(|one| {
            let id = one["id"].as_str().unwrap_or_default().to_owned();
            let names = ["p50", "p95", "max", "samples", "failures", "timeouts"];
            let mut times = some(&one["milliseconds"], &names);
            if one["counts"].pairs().len() > 0 {
                times.set("counts", &one["counts"]);
            }
            (id, times)
        });
        let memory = worker_memory(&report);
        Ok(object! {
            "measured": true,
            "withinBudgets": within,
            "problems": problems.collect::<Value>(),
            "conditions": some(&report["conditions"], &["machine", "memoryBytes", "build"]),
            "scenarios": scenarios.collect::<Map>(),
            "peakFootprintBytes": memory,
        })
    }

    fn behaviour(
        &self,
        sides: &[Side],
        items: &[Item],
        rows: &[Variant],
        plan: &Plan,
        rules: &Rules,
    ) -> Result<Value> {
        behaviour::measure(sides, items, rows, plan, rules, self.say)
    }

    fn contract(&self, runtime: &Path, name: &str, output: &Path) -> bool {
        let Some((_, words)) = CONTRACTS.iter().find(|(other, _)| *other == name) else {
            return false;
        };
        let place = output.display().to_string();
        let mut parts = words
            .split(' ')
            .map(|part| part.replace("{output}", &place));
        let program = PathBuf::from(parts.next().unwrap_or_default());
        let program = match program.components().count() {
            1 => program,
            _ => self.root.join(program),
        };
        let mut command = Command::new(program);
        command
            .args(parts)
            .current_dir(self.root)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if words.contains("{output}") {
            command.env("OREOREIME_ENGINE_CONFIG", runtime);
        }
        command.status().is_ok_and(|status| status.success())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_of_the_engine_leaves_the_client_out() {
        let report = Value::parse(
            br#"{"memory": [{"id": "memory-started", "processes": [
                {"name": "client", "peakFootprintBytes": 5},
                {"name": "ranker", "peakFootprintBytes": 7},
                {"name": "search", "peakFootprintBytes": 2}]}]}"#,
        )
        .unwrap();
        assert_eq!(worker_memory(&report).line(), r#"{"memory-started": 9}"#);
    }
}
