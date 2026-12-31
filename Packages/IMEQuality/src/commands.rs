//! The commands that the Python `ime-quality` had before, with the same options,
//! output and exit codes.
use crate::{
    arguments::{Arguments, Known},
    error::{refused, unusable, Error, Result},
    evaluate::{self, Judge},
    gate::Gate,
    importers, object, paths,
    probe::{Answers, Probe, Setting, Typed},
    report,
    store::{fault, Store},
    validate,
    value::Value,
};
use std::path::PathBuf;

pub const HELP: &str = "\
usage: ime-quality-rs [--database FILE] [--config FILE] [--json] COMMAND ...

validate [--repository] [--show N]      look for errors without changing anything
gate [--output FILE]                    put recorded answers of the engine through the app, and compare
                                        with what is expected; needs no engine
gate --record [--run RUN] [--dataset D] take the answers of a run, and what the app makes of them now,
                                        as what is expected
probe (--reading TEXT | --keys KEYS)    show the candidates of one made-up input at each stage; keeps nothing
evaluate [--dataset D] [--run RUN] [--output FILE]
                                        measure a run against what is known to be right or wrong
baseline NAME MEASUREMENT               keep a measurement under a name, to compare others with; never
                                        replaces one
compare MEASUREMENT --baseline B [--show N]
                                        say what became better or worse since a baseline
report MEASUREMENT --output FILE [--baseline B] [--format html|json]
                                        write a measurement, and what changed, as a file

  --repository      check the files of this repository; needs no database
  --show N          print at most N problems (default: 50), or N of each kind of difference (default: 10)
  --dataset D       fixed inputs (default: benchmark-v1)
  --run RUN         default: the newest
  --baseline B      its name, or a file made by evaluate
  --output FILE     a new file (evaluate: build/quality/measurement-….json.gz)
  --database FILE   working database (default: build/quality/quality.sqlite3)
  --config FILE     JSON file with settings (database); options win over it
  --json            print the result as JSON

exit codes:
  0  done
  1  validate found errors, inputs failed in evaluate, or compare or gate found something worse
  2  wrong use of the command
  3  data was refused; nothing was changed
  4  a path that is not read or written
  5  not a database of this tool, or of another version
  6  the database, a file or the engine could not be used";

const COMMON: [&str; 2] = ["database", "config"];

/// What a command found: for programs, for people, and whether that is good.
pub struct Done {
    result: Value,
    message: String,
    good: bool,
}

struct Call {
    root: PathBuf,
    given: Arguments,
}

fn known(command: &str) -> Option<Known> {
    Some(match command {
        "validate" => Known {
            flags: &["repository"],
            values: &["show"],
            places: 0,
        },
        "gate" => Known {
            flags: &["record"],
            values: &["output", "run", "dataset"],
            places: 0,
        },
        "probe" => Known {
            flags: &[],
            values: &["reading", "keys"],
            places: 0,
        },
        "evaluate" => Known {
            flags: &[],
            values: &["dataset", "run", "output"],
            places: 0,
        },
        "baseline" => Known {
            flags: &[],
            values: &[],
            places: 2,
        },
        "compare" => Known {
            flags: &[],
            values: &["baseline", "show"],
            places: 1,
        },
        "report" => Known {
            flags: &[],
            values: &["baseline", "format", "output"],
            places: 1,
        },
        _ => return None,
    })
}

/// Runs a command and prints what it found; false when that is not good.
pub fn run(words: &[String]) -> Result<bool> {
    let mut words = words.to_vec();
    // The options that all commands have may stand before the command too.
    let mut at = 0;
    while let Some(word) = words.get(at).filter(|word| word.starts_with("--")) {
        let name = word.trim_start_matches('-');
        at += if COMMON.contains(&name) { 2 } else { 1 };
    }
    if words.iter().any(|word| word == "--help" || word == "-h") {
        println!("{}\n\n{HELP}", crate::dataset::HELP);
        return Ok(true);
    }
    if at >= words.len() {
        return Err(Error::Usage(HELP.into()));
    }
    let command = words.remove(at);
    let known = known(&command)
        .ok_or_else(|| Error::Usage(format!("{command}: no such command\n\n{HELP}")))?;
    let given = Arguments::of(&words, &known)?;
    let json = given.flag("json");
    let call = Call {
        root: paths::root()?,
        given,
    };
    let done = match command.as_str() {
        "validate" => call.validate(),
        "gate" => call.gate(),
        "probe" => call.probe(),
        "evaluate" => call.evaluate(),
        "baseline" => call.baseline(),
        "compare" => call.compare(),
        _ => call.report(),
    }?;
    println!(
        "{}",
        if json {
            done.result.pretty(2)
        } else {
            done.message
        }
    );
    Ok(done.good)
}

impl Call {
    fn database(&self) -> Result<PathBuf> {
        let mut set = None;
        if let Some(path) = self.given.path("config") {
            let name = path.display();
            let bytes = paths::limited(&self.root, &path, 1 << 20)?;
            let Ok(values) = Value::parse(&bytes) else {
                return refused(format!("{name}: not JSON"));
            };
            let fine = values
                .pairs()
                .all(|(name, value)| name == "database" && value.as_str().is_some());
            if values.as_map().is_none() || !fine {
                return refused(format!("{name}: only database can be set"));
            }
            set = values["database"].as_str().map(PathBuf::from);
        }
        let given = self.given.path("database").or(set);
        Ok(given.unwrap_or_else(|| self.root.join(paths::DATABASE)))
    }

    fn store(&self) -> Result<Store> {
        Store::open(&self.root, &self.database()?)
    }

    fn validate(&self) -> Result<Done> {
        let show = self.given.number("show", 50)?;
        let store = if self.given.flag("repository") {
            let store = Store::in_memory()?;
            importers::repository(&store, &self.root)?;
            store
        } else {
            self.store()?
        };
        let found = validate::problems(&store)?;
        let errors = found.iter().filter(|problem| problem.error).count();
        let warnings = found.len() - errors;
        let line = |p: &validate::Problem| format!("{}: {}: {}\n", p.severity(), p.code, p.message);
        let mut message: String = found.iter().take(show).map(line).collect();
        if found.len() > show {
            message += &format!("and {} more\n", found.len() - show);
        }
        message += &format!("Quality data: {errors} errors, {warnings} warnings");
        let problem = |p: &validate::Problem| object! {"severity": p.severity(), "code": p.code, "message": &p.message};
        let problems: Value = found.iter().map(problem).collect();
        Ok(Done {
            result: object! {"errors": errors, "warnings": warnings, "problems": problems},
            message,
            good: errors == 0,
        })
    }

    fn gate(&self) -> Result<Done> {
        let dataset = |name: &str| evaluate::dataset(&self.root, name);
        let gate = Gate::new(&self.root, &dataset);
        if self.given.flag("record") {
            let store = self.store()?;
            let run = newest(&store, self.given.get("run"))?;
            let name = self.given.get("dataset").unwrap_or("benchmark-v1");
            let recorded = gate.record(&store, &run, name, gate.probe(), ci())?;
            let message = format!(
                "Recorded {} inputs, {} of them with candidates known to be wrong; review quality-gate with git diff",
                recorded["inputs"].line(),
                recorded["known_wrong"].line()
            );
            return Ok(Done {
                result: recorded,
                message,
                good: true,
            });
        }
        let (value, result) = gate.check(gate.probe())?;
        if let Some(output) = self.given.path("output") {
            let place = paths::new(&self.root, &output)?;
            let page = report::page(&value, &result["measured"]["metrics"], Some(&result));
            paths::put(&place, page.as_bytes())?;
        }
        let good = result["passed"].as_bool() == Some(true);
        let mut lines = report::comparison(&result, 50);
        lines.push(if good {
            "Only the app was checked, with answers that the engine gave earlier".into()
        } else {
            "If this is wanted, record it again with \"ime-quality-rs gate --record\" and say why in the pull request".into()
        });
        Ok(Done {
            result,
            message: lines.join("\n"),
            good,
        })
    }

    fn probe(&self) -> Result<Done> {
        let typed = match (self.given.get("reading"), self.given.get("keys")) {
            (Some(reading), None) => Typed::Reading(reading),
            (None, Some(keys)) => Typed::Keys(keys),
            _ => return Err(Error::Usage("either --reading or --keys".into())),
        };
        let mut probe = Probe::start(&self.root, Setting::default())?;
        let answer = probe.ask("probe", typed, &crate::candidate::MODES, 100)?;
        if let Some(error) = fault(&answer) {
            return refused(error);
        }
        let shown = probe.greeting["firstPage"].as_int();
        let Some(shown) = shown else {
            return unusable("the probe did not say how many are shown at once");
        };
        let mut lines = vec![text(&answer["reading"]).to_owned()];
        if !text(&answer["unfinished"]).is_empty() {
            lines[0] += &format!(" ({})", text(&answer["unfinished"]));
        }
        for item in answer["observations"].items() {
            let candidates = item["candidates"].items();
            let count = candidates.len();
            // What is not from the search says where it is from.
            let words: Vec<String> = candidates
                .take(shown as usize)
                .map(|candidate| match text(&candidate["origin"]) {
                    "search" => text(&candidate["surface"]).to_owned(),
                    origin => format!("{} [{origin}]", text(&candidate["surface"])),
                })
                .collect();
            let (mode, stage) = (text(&item["mode"]), text(&item["stage"]));
            let limit = item["limit"].as_int().unwrap_or_default();
            let rest = fault(item).map_or_else(|| words.join(" "), str::to_owned);
            lines.push(format!("{mode:11}{stage:10}{limit:>4}{count:>4}  {rest}"));
        }
        Ok(Done {
            result: answer,
            message: lines.join("\n"),
            good: true,
        })
    }
}

impl Call {
    fn evaluate(&self) -> Result<Done> {
        let store = self.store()?;
        let run = newest(&store, self.given.get("run"))?;
        let name = self.given.get("dataset").unwrap_or("benchmark-v1");
        let dataset = evaluate::dataset(&self.root, name)?;
        let value = evaluate::measure(&store, &run, &dataset, None)?;
        let measured = evaluate::metrics(&value, &Judge::new(&value["labels"]));
        let id = text(&value["id"]);
        let given = self.given.path("output");
        let own = format!("build/quality/measurement-{}.json.gz", &id[..12]);
        let path = given.clone().unwrap_or_else(|| self.root.join(own));
        // Named after what is in it, so the same again is there already.
        let there = given.is_none()
            && path.exists()
            && evaluate::load(&self.root, &path)?["id"] == value["id"];
        if !there {
            evaluate::save(&self.root, &value, &path)?;
        }
        let path = path.display().to_string();
        let mut lines = report::lines(&value, &measured);
        lines.push(format!("Wrote {path}"));
        Ok(Done {
            result: object! {
                "measurement": &path,
                "id": id,
                "dataset": &value["dataset"],
                "run": &value["run"],
                "fingerprints": &value["fingerprints"],
                "metrics": measured,
            },
            message: lines.join("\n"),
            good: evaluate::whole(&value),
        })
    }

    /// A baseline by its name, or any measurement by its file.
    fn measurement(&self, given: &str) -> Result<Value> {
        let mut path = PathBuf::from(given);
        if !path.exists() && !given.contains('/') && !given.ends_with(".gz") {
            path = evaluate::baseline(&self.root, given)?;
            if !path.exists() {
                return refused(format!(
                    "{given}: no such baseline; record one with \"ime-quality-rs baseline\""
                ));
            }
        }
        evaluate::load(&self.root, &path)
    }

    fn first(&self) -> Result<Value> {
        evaluate::load(&self.root, self.given.place(0, "MEASUREMENT")?.as_ref())
    }

    /// Only ever by hand, and never over another one.
    fn baseline(&self) -> Result<Done> {
        let name = self.given.place(0, "NAME")?;
        let path = self.given.place(1, "MEASUREMENT")?;
        let value = evaluate::load(&self.root, path.as_ref())?;
        if ci() {
            return Err(Error::Unsafe("a baseline is not recorded by CI; a check that writes what it is compared with finds nothing".into()));
        }
        if !evaluate::whole(&value) {
            return refused("a run that failed or was stopped is no baseline");
        }
        let path = evaluate::baseline(&self.root, name)?;
        evaluate::save(&self.root, &value, &path)?;
        let path = path.display().to_string();
        Ok(Done {
            message: format!("Recorded {path}"),
            result: object! {"baseline": path, "id": &value["id"]},
            good: true,
        })
    }

    fn compare(&self) -> Result<Done> {
        let show = self.given.number("show", 10)?;
        let old = self.measurement(self.given.need("baseline")?)?;
        let result = evaluate::compare(&old, &self.first()?, None)?;
        Ok(Done {
            message: report::comparison(&result, show).join("\n"),
            good: result["passed"].as_bool() == Some(true),
            result,
        })
    }

    fn report(&self) -> Result<Done> {
        let html = match self.given.get("format") {
            None | Some("html") => true,
            Some("json") => false,
            _ => return Err(Error::Usage("--format: html or json".into())),
        };
        let output = PathBuf::from(self.given.need("output")?);
        let value = self.first()?;
        let measured = evaluate::metrics(&value, &Judge::new(&value["labels"]));
        let baseline = self.given.get("baseline");
        let old = baseline.map(|name| self.measurement(name)).transpose()?;
        let result = old
            .map(|old| evaluate::compare(&old, &value, None))
            .transpose()?;
        let page = if html {
            report::page(&value, &measured, result.as_ref())
        } else {
            let mut all = value.without(&["inputs", "labels"]);
            all.set("metrics", measured);
            all.set("comparison", result.clone());
            all.pretty(2) + "\n"
        };
        let place = paths::new(&self.root, &output)?;
        paths::put(&place, page.as_bytes())?;
        let place = place.display().to_string();
        let passed = result.map(|result| result["passed"].clone());
        Ok(Done {
            message: format!("Wrote {place}"),
            result: object! {"report": place, "passed": passed},
            good: true,
        })
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn ci() -> bool {
    std::env::var_os("CI").is_some_and(|value| !value.is_empty())
}

/// The run of this name, or the newest one.
fn newest(store: &Store, name: Option<&str>) -> Result<String> {
    let sql = "SELECT id FROM runs WHERE id=coalesce(?,id) ORDER BY rowid DESC LIMIT 1";
    let row = store.db.first(sql, &[name.into()])?;
    match (row, name) {
        (Some(row), _) => Ok(row.text("id").into()),
        (None, Some(name)) => refused(format!("run {name}: unknown")),
        (None, None) => refused("no run yet; use collect first"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(line: &str) -> Result<bool> {
        let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
        run(&words)
    }

    #[test]
    fn wrong_use_is_told_from_refused_data() {
        for line in [
            "",
            "nothing",
            "validate --other",
            "probe",
            "probe --reading a --keys b",
            "compare x",
        ] {
            assert!(matches!(call(line), Err(Error::Usage(_))), "{line}");
        }
        assert!(matches!(
            call("validate --database build/none"),
            Err(Error::Refused(_))
        ));
        assert!(call("--json validate --repository").unwrap());
        assert!(call("validate --help").unwrap());
    }

    /// Scripts/test-quality.sh is no success where there is no engine.
    #[test]
    fn measuring_without_an_engine_fails() {
        let root = paths::root().unwrap();
        let folder =
            std::env::temp_dir().join(format!("ime-quality-script-{}", std::process::id()));
        let script = folder.join("Scripts/test-quality.sh");
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        std::fs::copy(root.join("Scripts/test-quality.sh"), &script).unwrap();
        let done = std::process::Command::new(&script).output().unwrap();
        assert_eq!(done.status.code(), Some(6));
        assert!(String::from_utf8_lossy(&done.stderr).contains("Nothing was measured"));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
