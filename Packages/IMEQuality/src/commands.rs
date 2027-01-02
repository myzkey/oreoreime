//! The commands, their options and what they print.
mod data;

use crate::{
    ab,
    arguments::{Arguments, Known},
    diagnose,
    error::{refused, unusable, Error, Result},
    evaluate::{self, Judge},
    explain,
    gate::Gate,
    importers, name_list, names, object, paths,
    probe::{Answers, Probe, Setting, Typed, ENGINE},
    proper_noun_entries, report,
    runtime::Runtime,
    sample,
    sentences::{self, Fresh, Reader},
    store::{fault, Store},
    today, validate,
    value::Value,
};
use std::path::{Path, PathBuf};

pub const HELP: &str = "\
usage: ime-quality-rs [--database FILE] [--config FILE] [--json] COMMAND ...

init                                    create an empty working database
status                                  count what the database holds
generate [--count N] [--seed N] [--include-prefixes] [--output FILE]
                                        make input from the vocabulary of this project
import --repository                     bring in the exclusions and accepted spellings of this repository
import (exclusions | positive | variants) FILE [--license TEXT --origin TEXT]
                                        the same from another file; one from elsewhere needs its terms
import (inputs FILE | labels FOLDER)    bring in what generate made, or labels that were exported
migrate                                 bring an older database up to date; the old file is kept
backup FILE                             copy the database to a new file
restore FILE                            put a backup in place; the present database is kept
schema                                  print the tables
collect --input FILE [--limit N] [--stage S]... [--mode M]... [--split S]... [--resume | --again]
        [--jobs N] [--retries N] [--timeout SECONDS]
                                        put generated input through the engine and keep what was seen
runs [RUN]                              list the runs, or show what one of them found
classify [--run RUN] [--dry-run]        propose what the candidates of a run are; decides nothing
proposals [--run RUN] [--label L] [--reason R] [--limit N]
                                        list proposals, the most important to look at first
review --reviewer NAME [--run RUN] [--label L] [--reason R] [--status S] [--sort impact|reading] [--limit N]
       [--scope S]                      decide about proposals one by one; --scope for each negative label
review --write FILE [the same]          write them as a table to fill in
review --read FILE --reviewer NAME      take over a table that was filled in; all of it or nothing
history [READING [SURFACE]] [--limit N] show decisions
history --withdraw ID --reviewer NAME --reason TEXT
                                        take back the newest decision about a candidate
export [--format jsonl] [--output FOLDER]
                                        write the approved labels to a new folder
build-filter [--labels FOLDER] [--approved-only] [--dry-run | --write]
                                        show what approved labels would add to the exclusions of the app, or
                                        change Data/default-candidate-exclusions.tsv and the Swift file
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
sample MEASUREMENT --output FILE [--mode M] [--count N] [--seed N]
                                        draw shown candidates not known yet, for a person to judge; for
                                        measuring only
estimate MEASUREMENT --labels FILE [--mode M]
                                        how many of the shown candidates are wrong, from a judged sample
sentences FILE [--variants FILE] [--engine FILE] [--output FILE] [--show N]
                                        convert whole sentences; exact spelling, approved variants and
                                        proposed ones apart
sentence-sets [--archive FILE] [--output FOLDER]
                                        cut the Tatoeba sentences the models never saw into a development
                                        and a hold-out set
fresh-sentences --used FILE... [--archive FILE] [--output FOLDER] [--count N] [--seed N] [--name NAME]
                [--longest N]           make a new hold-out set from left-out sentences no set has used
proper-nouns [--set FILE] [--engine FILE] [--variants FILE] [--output FILE] [--show N]
                                        convert the names of a development set (category name) and count
                                        top1, recall@8, one entry of the dictionary or not, and kinds of error
place-names --archive FILE [--engine FILE] [--output FILE]
                                        count the (reading, town) pairs of Japan Post's utf_ken_all.zip that
                                        are not one entry of the dictionary; the archive is the one in
                                        Data/sources.lock.json
name-list [--fetch]                     make the list of well-known names from Wikidata (P1814): the
                                        development part and a check held out like a release holdout,
                                        from the pages of Data/quality/name-list.json or fetched anew
proper-noun-entries [--fetch | --record] [--person-links N] [--cost C] [--output FILE]
                                        make the table of well-known names that the engine adds
                                        (build/data/engine/proper-nouns/entries-v2.tsv) and the set of the
                                        names held out of it from Wikidata, as Data/proper-nouns.json
                                        records them; --record takes a table that
                                        differs (its settings or the dictionary changed); with --output,
                                        a trial that writes only its table
explain READING SURFACE                 say where the spelling wanted for one made-up reading is lost
diagnose (READING --expect SPELLING | --set FILE [--limit N]) [--budget MS] [--no-app] [--engine FILE]
         [--variants FILE] [--output FILE]
                                        say stage by stage where, and why, it is lost; keeps nothing
ab [--change C] [--release] [--external] [--sentences FOLDER] [--engine FILE] [--rules FILE] [--diagnose N]
   [--labels FILE] [--jobs N] [--no-engine-benchmark] [--no-contracts] [--output FOLDER]
                                        compare CorpusIME v1 and v2 under the same dictionary, data, settings
                                        and inputs, and judge by Data/quality/v2-adoption.json
ab --fixed [--program FILE] [--rules FILE] [--output FILE]
                                        the small comparison of every change: made-up dictionary and
                                        readings, no engine data
ab --judged FOLDER --labels FILE --labelled-by WHO [--audit FILE]
                                        go on with that comparison: the labels are its invalid-sample.tsv
                                        filled in, the audit the audit-*.tsv it drew, filled in by a person
                                        who has not seen the labels

  --repository      the files of this repository; validate needs no database for them
  --count N         generate: how many, beginnings included (default: 1000)
  --seed N          generate: another seed gives another choice (default: 42)
  --include-prefixes
                    make three in ten of them beginnings of others
  --stage, --mode, --split
                    of collect: may be repeated (default: all)
  --resume          go on with the run that has the same engine, input and options
  --again           do the same once more, as another run
  --jobs N          engines at the same time, 1 to 4 (default: 1)
  --retries N       for each input that fails (default: 2)
  --timeout SECONDS for one input (default: 60)
  --status S        pending, abstained or rejected (default: pending)
  --show N          print at most N problems (default: 50), or N of each kind of difference (default: 10)
  --dataset D       fixed inputs (default: benchmark-v1)
  --run RUN         default: the newest
  --baseline B      its name, or a file made by evaluate
  --output FILE     a new file (evaluate: build/quality/measurement-….json.gz, generate:
                    build/quality/inputs.jsonl) or folder (export: build/quality/export)
  --database FILE   working database (default: build/quality/quality.sqlite3)
  --mode M          suggestion, conversion or handover (default: conversion)
  --engine FILE     an engine configuration (default: build/engine/EngineRuntime.json); for ab one of v1
  --sentences FOLDER
                    where development.json, regression.json and the holdouts are (default: build/quality/sentences)
  --change C        what v2 changes: ranking, only the order of the candidates, or search, what is found
                    too; without it nothing passes
  --release         open the release holdout to decide on v2: it can be done once, and is written down in
                    Data/quality/dataset-uses.json
  --external        measure the external holdout too, for information: it decides nothing, and is written
                    down as well
  --config FILE     JSON file with settings (database); options win over it
  --json            print the result as JSON

exit codes:
  0  done
  1  validate found errors, inputs failed in collect or evaluate, compare or gate found
     something worse, or ab does not pass
  2  wrong use of the command
  3  data was refused; nothing was changed
  4  a path that is not read or written
  5  not a database of this tool, or of another version
  6  the database, a file or the engine could not be used
  130  stopped from outside; collect can go on with --resume";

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
        "init" | "status" | "migrate" | "schema" => Known::NONE,
        "backup" | "restore" | "runs" => Known {
            places: 1,
            ..Known::NONE
        },
        "generate" => Known {
            flags: &["include-prefixes"],
            values: &["count", "seed", "output"],
            ..Known::NONE
        },
        "import" => Known {
            flags: &["repository"],
            values: &["license", "origin"],
            places: 2,
            ..Known::NONE
        },
        "collect" => Known {
            flags: &["resume", "again"],
            values: &["input", "limit", "jobs", "retries", "timeout"],
            lists: &["stage", "mode", "split"],
            ..Known::NONE
        },
        "classify" => Known {
            flags: &["dry-run"],
            values: &["run"],
            ..Known::NONE
        },
        "proposals" => Known {
            values: &["run", "label", "reason", "limit"],
            ..Known::NONE
        },
        "review" => Known {
            values: &[
                "reviewer", "write", "read", "status", "sort", "run", "label", "reason", "limit",
                "scope",
            ],
            ..Known::NONE
        },
        "history" => Known {
            values: &["limit", "withdraw", "reviewer", "reason"],
            places: 2,
            ..Known::NONE
        },
        "export" => Known {
            values: &["format", "output"],
            ..Known::NONE
        },
        "build-filter" => Known {
            flags: &["approved-only", "dry-run", "write"],
            values: &["labels"],
            ..Known::NONE
        },
        "validate" => Known {
            flags: &["repository"],
            values: &["show"],
            ..Known::NONE
        },
        "gate" => Known {
            flags: &["record"],
            values: &["output", "run", "dataset"],
            ..Known::NONE
        },
        "probe" => Known {
            values: &["reading", "keys"],
            ..Known::NONE
        },
        "evaluate" => Known {
            values: &["dataset", "run", "output"],
            ..Known::NONE
        },
        "baseline" => Known {
            places: 2,
            ..Known::NONE
        },
        "compare" => Known {
            values: &["baseline", "show"],
            places: 1,
            ..Known::NONE
        },
        "report" => Known {
            values: &["baseline", "format", "output"],
            places: 1,
            ..Known::NONE
        },
        "sample" => Known {
            values: &["mode", "count", "seed", "output"],
            places: 1,
            ..Known::NONE
        },
        "estimate" => Known {
            values: &["mode", "labels"],
            places: 1,
            ..Known::NONE
        },
        "sentences" => Known {
            values: &["variants", "output", "show", "engine"],
            places: 1,
            ..Known::NONE
        },
        "sentence-sets" => Known {
            values: &["archive", "output"],
            ..Known::NONE
        },
        "fresh-sentences" => Known {
            values: &["archive", "output", "count", "seed", "name", "longest"],
            lists: &["used"],
            ..Known::NONE
        },
        "proper-nouns" => Known {
            values: &["set", "engine", "variants", "output", "show"],
            ..Known::NONE
        },
        "place-names" => Known {
            values: &["archive", "engine", "output"],
            ..Known::NONE
        },
        "name-list" => Known {
            flags: &["fetch"],
            ..Known::NONE
        },
        "proper-noun-entries" => Known {
            flags: &["fetch", "record"],
            values: &["person-links", "cost", "output"],
            ..Known::NONE
        },
        "explain" => Known {
            places: 2,
            ..Known::NONE
        },
        "diagnose" => Known {
            flags: &["no-app"],
            values: &[
                "expect", "set", "limit", "budget", "engine", "variants", "output",
            ],
            places: 1,
            ..Known::NONE
        },
        "ab" => Known {
            flags: &[
                "fixed",
                "release",
                "external",
                "no-engine-benchmark",
                "no-contracts",
                "no-behaviour",
                "behaviour",
                "ablation",
            ],
            values: &[
                "program",
                "rounds",
                "every",
                "cancels",
                "cpu-program",
                "rules",
                "engine",
                "sentences",
                "change",
                "judged",
                "labelled-by",
                "audit",
                "diagnose",
                "labels",
                "jobs",
                "output",
            ],
            ..Known::NONE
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
    let done = call.run(&command)?;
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
    fn run(&self, command: &str) -> Result<Done> {
        if let Some(done) = self.data(command) {
            return done;
        }
        match command {
            "validate" => self.validate(),
            "gate" => self.gate(),
            "probe" => self.probe(),
            "evaluate" => self.evaluate(),
            "baseline" => self.baseline(),
            "compare" => self.compare(),
            "sample" => self.sample(),
            "estimate" => self.estimate(),
            "sentences" => self.sentences(),
            "sentence-sets" => self.sentence_sets(),
            "fresh-sentences" => self.fresh_sentences(),
            "proper-nouns" => self.proper_nouns(),
            "place-names" => self.place_names(),
            "name-list" => self.name_list(),
            "proper-noun-entries" => self.proper_noun_entries(),
            "explain" => self.explain(),
            "diagnose" => self.diagnose(),
            "ab" => self.ab(),
            _ => self.report(),
        }
    }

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

const SENTENCES: &str = "build/quality/sentences";
const ARCHIVE: &str = "build/data/raw/tatoeba-jpn-20261230.tsv.bz2";
const PROGRAM: &str = "Packages/CorpusIME/target/release/oreoreime-corpus";

/// For whoever waits; what was found goes to the standard output.
fn say(message: &str) {
    eprintln!("{message}");
}

impl Call {
    /// The path that was given, or this one of the repository.
    fn path(&self, name: &str, otherwise: &str) -> PathBuf {
        let given = self.given.path(name);
        given.unwrap_or_else(|| self.root.join(otherwise))
    }

    fn readable(&self, path: &Path) -> Result<PathBuf> {
        paths::readable(&self.root, path)
    }

    fn mode(&self) -> Result<&str> {
        let mode = self.given.get("mode").unwrap_or("conversion");
        if evaluate::SEEN_BY_PEOPLE.contains(&mode) {
            return Ok(mode);
        }
        let all = evaluate::SEEN_BY_PEOPLE.join(", ");
        Err(Error::Usage(format!("--mode: one of {all}")))
    }

    fn sample(&self) -> Result<Done> {
        let mode = self.mode()?;
        let count = self.given.number("count", 300)?;
        let seed = self.given.number("seed", 1)?;
        let output = PathBuf::from(self.given.need("output")?);
        let value = self.measurement(self.given.place(0, "MEASUREMENT")?)?;
        let rows = sample::draw(&value, mode, count, seed)?;
        let place = paths::new(&self.root, &output)?;
        paths::put(&place, sample::text(&rows).as_bytes())?;
        let (count, place) = (rows.len(), place.display().to_string());
        Ok(Done {
            message: format!(
                "{count} candidates to judge in {place}: fill in label as valid, invalid or unsure"
            ),
            result: object! {"candidates": count, "file": place},
            good: true,
        })
    }

    fn estimate(&self) -> Result<Done> {
        let mode = self.mode()?;
        let labels = self.given.need("labels")?;
        let value = self.measurement(self.given.place(0, "MEASUREMENT")?)?;
        let bytes = paths::limited(&self.root, labels.as_ref(), paths::MAX_FILE)?;
        let result = sample::estimate(&value, mode, &sample::read(bytes, labels)?)?;
        Ok(Done {
            message: sample::describe(&result),
            result,
            good: true,
        })
    }

    /// The dictionary of an engine configuration.
    fn lexicon_of(&self, engine: &Path) -> Result<crate::lexicon::Lexicon> {
        let runtime = Runtime::read(engine)?;
        let Some(folder) = runtime.profile["dictionary"].as_str() else {
            return unusable(format!("{}: names no dictionary", engine.display()));
        };
        crate::lexicon::Lexicon::open(&Path::new(folder).join("lexicon.sqlite3"))
    }

    fn write_output(&self, result: &Value) -> Result<()> {
        if let Some(output) = self.given.path("output") {
            let place = paths::writable(&self.root, &output)?;
            paths::put(&place, (result.pretty(1) + "\n").as_bytes())?;
        }
        Ok(())
    }

    fn proper_nouns(&self) -> Result<Done> {
        let show = self.given.number("show", 5)?;
        let set = self.readable(&self.path("set", "build/quality/datasets/development.json"))?;
        let name = set.file_name().unwrap_or_default().to_string_lossy();
        let names = names::read(&paths::limited(&self.root, &set, paths::LARGEST)?, &name)?;
        let rows = self.path("variants", sentences::VARIANTS);
        let rows = sentences::variants(&self.root, &rows)?;
        let engine = self.readable(&self.path("engine", ENGINE))?;
        let lexicon = self.lexicon_of(&engine)?;
        let setting = Setting {
            engine: Some(&engine),
            ..Setting::default()
        };
        // The worker answers from the dictionary alone until it has opened the model.
        Runtime::read(&engine)?.check()?;
        let mut probe = Probe::start(&self.root, setting)?;
        probe.ask("ready", Typed::Reading("きょう"), &["diagnostic"], 1)?;
        std::thread::sleep(std::time::Duration::from_secs(2));
        let shown = names::ask(&names, &mut probe)?;
        let (parts, _) = crate::fingerprints::engine(&self.root, &engine)?;
        let set_hash = crate::hash::file(&set).map_err(crate::error::about(&set))?;
        let mut result = object! {"set": name.into_owned(), "sha256": set_hash, "engine": parts};
        result.merge(&names::score(&names, &shown, &rows, &lexicon)?);
        self.write_output(&result)?;
        Ok(Done {
            message: names::describe(&result, show),
            result,
            good: true,
        })
    }

    fn name_list(&self) -> Result<Done> {
        let result = name_list::make(&self.root, self.given.flag("fetch"))?;
        Ok(Done {
            message: name_list::describe(&result),
            result,
            good: true,
        })
    }

    fn proper_noun_entries(&self) -> Result<Done> {
        let trial = match self.given.path("output") {
            None if self.given.flag("person-links") || self.given.flag("cost") => {
                return Err(Error::Usage("a trial needs --output".into()))
            }
            None => None,
            Some(output) => {
                let cost = match self.given.get("cost") {
                    None => None,
                    Some(text) => Some(
                        text.parse()
                            .map_err(|_| Error::Usage("--cost: not a number".into()))?,
                    ),
                };
                let person_links = match self.given.get("person-links") {
                    None => None,
                    Some(_) => Some(self.given.number("person-links", 0)?),
                };
                Some(proper_noun_entries::Trial {
                    person_links,
                    cost,
                    output: paths::writable(&self.root, &output)?,
                })
            }
        };
        let wish = proper_noun_entries::Wish {
            fetching: self.given.flag("fetch"),
            record: self.given.flag("record"),
            trial,
        };
        let result = proper_noun_entries::make(&self.root, wish)?;
        Ok(Done {
            message: proper_noun_entries::describe(&result),
            result,
            good: true,
        })
    }

    fn place_names(&self) -> Result<Done> {
        let archive = self.readable(Path::new(self.given.need("archive")?))?;
        let lock = self.root.join("Data/sources.lock.json");
        let lock = Value::parse(&paths::limited(&self.root, &lock, paths::MAX_FILE)?)
            .map_err(|e| Error::Refused(format!("Data/sources.lock.json: {e}")))?;
        let digest = crate::hash::file(&archive).map_err(crate::error::about(&archive))?;
        let wanted = lock["postal_codes"]["sha256"].as_str().unwrap_or_default();
        if digest != wanted {
            return refused(format!(
                "{}: SHA-256 {digest}, not {wanted} of Data/sources.lock.json",
                archive.display()
            ));
        }
        let output = std::process::Command::new("unzip")
            .arg("-p")
            .arg(&archive)
            .arg("utf_ken_all.csv")
            .output()
            .map_err(|e| Error::Unusable(format!("unzip: {e}")))?;
        if !output.status.success() {
            return unusable(format!("{}: unzip failed", archive.display()));
        }
        let text = String::from_utf8(output.stdout)
            .map_err(|_| Error::Refused("utf_ken_all.csv is not UTF-8".into()))?;
        let pairs = names::towns(&text)?;
        let lexicon = self.lexicon_of(&self.readable(&self.path("engine", ENGINE))?)?;
        let mut result = object! {
            "archive": object! {
                "sha256": digest,
                "revision": lock["postal_codes"]["revision"].clone(),
            },
        };
        result.merge(&names::count_towns(&pairs, &lexicon)?);
        self.write_output(&result)?;
        Ok(Done {
            message: names::describe_towns(&result),
            result,
            good: true,
        })
    }

    fn sentences(&self) -> Result<Done> {
        let show = self.given.number("show", 20)?;
        let set = self.readable(self.given.place(0, "FILE")?.as_ref())?;
        let rows = self.path("variants", sentences::VARIANTS);
        let rows = sentences::variants(&self.root, &rows)?;
        let engine = match self.given.path("engine") {
            Some(engine) => Some(self.readable(&engine)?),
            None => None,
        };
        let setting = Setting {
            engine: engine.as_deref(),
            ..Setting::default()
        };
        let mut probe = Probe::start(&self.root, setting)?;
        let result = sentences::measure(&set, &rows, &mut probe)?;
        if let Some(output) = self.given.path("output") {
            let place = paths::writable(&self.root, &output)?;
            paths::put(&place, (result.pretty(1) + "\n").as_bytes())?;
        }
        Ok(Done {
            message: sentences::describe(&result, show),
            result,
            good: true,
        })
    }

    fn sentence_sets(&self) -> Result<Done> {
        let archive = self.readable(&self.path("archive", ARCHIVE))?;
        let output = self.path("output", SENTENCES);
        for name in ["development.json", "holdout.json"] {
            paths::writable(&self.root, &output.join(name))?;
        }
        let mut reader = Reader::open(&self.root)?;
        let mut read = |text: &str| reader.read(text);
        let result = sentences::make_sets(&archive, &output, &mut read)?;
        let count = |(name, count): &(String, Value)| format!("{name}: {} sentences", count.line());
        let counts: Vec<String> = result.pairs().map(count).collect();
        Ok(Done {
            message: format!("{} in {}", counts.join(", "), output.display()),
            result,
            good: true,
        })
    }

    fn fresh_sentences(&self) -> Result<Done> {
        self.given.need("used")?;
        let wish = Fresh {
            used: Vec::new(),
            count: self.given.number("count", 3000)?,
            seed: self.given.number("seed", 2027)?,
            name: self.given.get("name").unwrap_or("fresh-holdout"),
            longest: self.given.number("longest", 24)?,
        };
        let archive = self.readable(&self.path("archive", ARCHIVE))?;
        // Only to keep what they have out of the new set.
        let used = self.given.all("used").into_iter();
        let used: Result<_> = used.map(|path| paths::compared(path.as_ref())).collect();
        let wish = Fresh {
            used: used?,
            ..wish
        };
        let mut output = self.path("output", SENTENCES);
        for ending in ["manifest.json", "json"] {
            let place = output.join(format!("{}.{ending}", wish.name));
            let place = paths::new(&self.root, &place)?;
            output = place.parent().map_or(output, Path::to_path_buf);
        }
        let mut reader = Reader::open(&self.root)?;
        let mut read = |text: &str| reader.read(text);
        let result = sentences::make_fresh_set(&archive, &output, &mut read, &wish)?;
        Ok(Done {
            message: format!(
                "{} sentences ({} short) in {}, sha256 {}",
                result["sentences"].line(),
                result["short"].line(),
                text(&result["file"]),
                text(&result["sha256"])
            ),
            result,
            good: true,
        })
    }

    fn explain(&self) -> Result<Done> {
        let reading = self.given.place(0, "READING")?;
        let surface = self.given.place(1, "SURFACE")?;
        let engine = self.root.join(ENGINE);
        let search = |request: &Value| explain::search(&Runtime::read(&engine)?, request, 60.0);
        let probe = || {
            let probe = Probe::start(&self.root, Setting::default())?;
            Ok(Box::new(probe) as Box<dyn Answers>)
        };
        let result = explain::explain(reading, surface, search, probe)?;
        Ok(Done {
            message: explain::describe(&result),
            result,
            good: true,
        })
    }

    fn diagnose(&self) -> Result<Done> {
        let (reading, set) = (self.given.place(0, "READING").ok(), self.given.path("set"));
        let budget = self.given.number("budget", diagnose::BUDGET)?;
        let limit = self.given.number("limit", usize::MAX)?;
        let output = self.given.path("output");
        let output = output
            .map(|path| paths::new(&self.root, &path))
            .transpose()?;
        let mut items = match (reading, &set) {
            (Some(reading), None) => {
                let Some(expect) = self.given.get("expect").filter(|text| !text.is_empty()) else {
                    return refused("give the spelling that is wanted with --expect");
                };
                vec![(reading.to_owned(), expect.to_owned())]
            }
            (None, Some(set)) => sentences::read_items(&self.readable(set)?)?
                .into_iter()
                .map(|item| (item.reading, item.surface))
                .collect(),
            _ => return refused("give a reading with --expect, or --set, but not both"),
        };
        let rows = self.path("variants", sentences::VARIANTS);
        let rows = sentences::variants(&self.root, &rows)?;
        let engine = self.readable(&self.path("engine", ENGINE))?;
        let app = !self.given.flag("no-app");
        let mut session = diagnose::Session::start(&self.root, &engine, app)?;
        let (result, mut message) = if let Some(set) = set {
            items.truncate(limit);
            let progress = |done: usize, total: usize| {
                if done.is_multiple_of(50) {
                    say(&format!("{done}/{total}"));
                }
            };
            let mut found = diagnose::batch(&mut session, &items, budget, &rows, progress)?;
            let name = set.file_name().unwrap_or_default().to_string_lossy();
            found.set("set", name.into_owned());
            let message = diagnose::describe_batch(&found, 3);
            (found, message)
        } else {
            let (reading, expect) = &items[0];
            let found = diagnose::diagnose(&mut session, reading, expect, 0, budget, &rows)?;
            let message = diagnose::describe(&found);
            (found, message)
        };
        if let Some(place) = output {
            paths::put(&place, result.pretty(1).as_bytes())?;
            message += &format!("\nwritten to {}", place.display());
        }
        Ok(Done {
            result,
            message,
            good: true,
        })
    }

    fn ab(&self) -> Result<Done> {
        let (root, given) = (&self.root, &self.given);
        let change = given.get("change");
        if change.is_some_and(|change| !["ranking", "search"].contains(&change)) {
            return Err(Error::Usage("--change: ranking or search".into()));
        }
        let (diagnosed, jobs) = (given.number("diagnose", 200)?, given.number("jobs", 1)?);
        // What opens a holdout is never passed over in silence.
        let small = given.flag("fixed") || given.get("judged").is_some();
        if small && (given.flag("release") || given.flag("external")) {
            let why = "--release and --external go with the large comparison only";
            return Err(Error::Usage(why.into()));
        }
        let rules_file = self.readable(&self.path("rules", ab::ADOPTION))?;
        let rules = ab::adoption(root, &rules_file)?;
        let good = |result: &Value| result["passed"].as_bool() == Some(true);
        if given.flag("fixed") {
            let program = self.readable(&self.path("program", PROGRAM))?;
            let result = ab::fixed(root, &program, &rules)?;
            if let Some(output) = given.path("output") {
                let place = paths::writable(root, &output)?;
                paths::put(&place, (result.pretty(1) + "\n").as_bytes())?;
            }
            return Ok(Done {
                message: ab::describe_fixed(&result),
                good: good(&result),
                result,
            });
        }
        let labels = given.path("labels");
        let labels = labels.map(|path| self.readable(&path)).transpose()?;
        if let Some(folder) = given.path("judged") {
            let (Some(labels), Some(by)) = (labels, given.get("labelled-by")) else {
                return refused("--judged needs --labels, the invalid-sample.tsv of that comparison filled in, and --labelled-by");
            };
            let audit = given.path("audit");
            let audit = audit.map(|path| self.readable(&path)).transpose()?;
            let result = ab::judged(root, &folder, &labels, by, audit.as_deref())?;
            return Ok(Done {
                message: ab::describe(&result),
                good: good(&result),
                result,
            });
        }
        let plan = ab::Plan {
            rounds: given.number("rounds", 3)?,
            every: given.number("every", 10)?,
            cancels: given.number("cancels", 20)?,
        };
        let digits: String = today::now()
            .chars()
            .filter(char::is_ascii_digit)
            .take(14)
            .collect();
        let alone = given.flag("behaviour") || given.flag("ablation");
        if alone {
            if given.flag("release") || given.flag("external") {
                let why = "--behaviour and --ablation measure the development sentences only";
                return Err(Error::Usage(why.into()));
            }
            let kind = if given.flag("ablation") {
                "ablation"
            } else {
                "behaviour"
            };
            let own = format!("build/quality/ab/{}-{}-{kind}", &digits[..8], &digits[8..]);
            let folder = self.path("output", &own);
            let place = paths::new(root, &folder.join("report.json"))?;
            let folder = place.parent().map_or(folder, Path::to_path_buf);
            let cpu = given.path("cpu-program");
            let settings = ab::Behaving {
                root,
                folder,
                runtime: self.readable(&self.path("engine", ENGINE))?,
                rules: rules_file,
                sentences: self.path("sentences", SENTENCES),
                plan,
                ablation: given.flag("ablation"),
                cpu: cpu.map(|path| self.readable(&path)).transpose()?,
            };
            let engines = ab::Real { root, say: &say };
            let result = ab::behave(&engines, &settings, &say)?;
            let folder = settings.folder.display();
            return Ok(Done {
                message: format!("{}\nWrote {folder}", ab::describe_behaviour(&result)),
                good: true,
                result,
            });
        }
        let own = format!("build/quality/ab/{}-{}", &digits[..8], &digits[8..]);
        let folder = self.path("output", &own);
        // Only a folder that is not there yet, inside build/. Other programs, which start
        // in the repository, write there too: the whole path.
        let place = paths::new(root, &folder.join("report.json"))?;
        let folder = place.parent().map_or(folder, Path::to_path_buf);
        let settings = ab::Settings {
            root,
            folder,
            runtime: self.readable(&self.path("engine", ENGINE))?,
            rules: rules_file,
            sentences: self.path("sentences", SENTENCES),
            diagnose: diagnosed,
            engine_benchmark: !given.flag("no-engine-benchmark"),
            contracts: !given.flag("no-contracts"),
            labels,
            jobs,
            change: change.map(str::to_owned),
            release: given.flag("release"),
            external: given.flag("external"),
            behaviour: (!given.flag("no-behaviour")).then_some(plan),
        };
        let engines = ab::Real { root, say: &say };
        let result = ab::run(&engines, &settings, &say)?;
        let folder = settings.folder.display();
        Ok(Done {
            message: format!("{}\nWrote {folder}", ab::describe(&result)),
            good: good(&result),
            result,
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
            "import odd x",
            "collect",
            "collect --input x --resume --again",
            "collect --input x --mode odd",
            "collect --input x --limit many",
            "proposals --label odd",
            "review --write a --read b",
            "review --status odd",
            "export --format csv",
            "build-filter --dry-run --write",
            "probe",
            "probe --reading a --keys b",
            "compare x",
            "sample x",
            "estimate x",
            "estimate x --labels a --mode diagnostic",
            "fresh-sentences",
            "explain a",
            "ab --change all",
            "ab --fixed --release",
            "ab --judged x --external",
        ] {
            assert!(matches!(call(line), Err(Error::Usage(_))), "{line}");
        }
        assert!(matches!(
            call("validate --database build/none"),
            Err(Error::Refused(_))
        ));
        for line in [
            "diagnose",
            "diagnose あ",
            "diagnose あ --set x",
            "ab --judged x",
            "import",
            "import positive",
            "import --repository positive x",
            "collect --input x --jobs 9",
            "review",
            "history --withdraw x",
        ] {
            assert!(matches!(call(line), Err(Error::Refused(_))), "{line}");
        }
        assert!(call("--json validate --repository").unwrap());
        assert!(call("validate --help").unwrap());
    }

    /// Whatever its name and wherever it is given, spent or not.
    #[test]
    fn what_is_held_out_is_refused_by_every_command() {
        let root = std::env::temp_dir().join(format!("ime-quality-held-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Data/quality")).unwrap();
        let table = paths::root().unwrap().join(sentences::VARIANTS);
        std::fs::copy(table, root.join(sentences::VARIANTS)).unwrap();
        let file = root.join("any-name.json");
        std::fs::write(&file, r#"[["ほし", "星"]]"#).unwrap();
        Store::create(&root, &root.join(paths::DATABASE)).unwrap();
        let sha256 = crate::hash::file(&file).unwrap();
        for role in ["release", "reserve", "external"] {
            let mut known = Value::map();
            known.set(&sha256, object! {"role": role});
            let ledger = object! {"sets": known, "uses": Vec::<Value>::new()};
            std::fs::write(root.join(paths::LEDGER), ledger.line()).unwrap();
            for line in [
                "report FILE --output build/x",
                "import positive FILE --license a --origin b",
                "import inputs FILE",
                "review --read FILE --reviewer a",
                "restore FILE",
                "validate --config FILE",
                "compare FILE --baseline FILE",
                "sample FILE --output build/x",
                "estimate FILE --labels FILE",
                "sentences FILE",
                "sentence-sets --archive FILE",
                "fresh-sentences --used x --archive FILE",
                "diagnose --set FILE",
                "diagnose a --expect b --engine FILE",
                "ab --rules FILE",
            ] {
                let mut words = line.split(' ').map(|word| match word {
                    "FILE" => file.display().to_string(),
                    word => word.to_owned(),
                });
                let command = words.next().unwrap();
                let words: Vec<String> = words.collect();
                let given = Arguments::of(&words, &known_of(&command)).unwrap();
                let call = Call {
                    root: root.clone(),
                    given,
                };
                let error = call.run(&command).err().unwrap().to_string();
                assert!(
                    error.contains(&format!("held out ({role})")),
                    "{line}: {error}"
                );
            }
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_whole_round() {
        let folder = crate::store::tests::Folder::new("round");
        let name = |name: &str| folder.0.join(name).display().to_string();
        let run = |line: &str| call(&format!("{line} --database {}", name("q.sqlite3")));
        run("init").unwrap();
        assert!(matches!(run("init"), Err(Error::Unsafe(_))));
        let [input, backup, out] = ["i.jsonl", "b.sqlite3", "out"].map(name);
        for line in [
            "import --repository".to_owned(),
            format!("generate --count 20 --output {input}"),
            format!("import inputs {input}"),
            format!("backup {backup}"),
            format!("restore {backup}"),
            "migrate".into(),
            "status --json".into(),
            "schema".into(),
            "runs".into(),
            "history".into(),
            format!("export --output {out}"),
            "build-filter".into(),
            format!("build-filter --labels {out}"),
            "validate".into(),
        ] {
            assert!(run(&line).unwrap(), "{line}");
        }
        // Who decides has to be said, and there has to be a run.
        for line in ["review", "proposals", "runs x"] {
            assert!(matches!(run(line), Err(Error::Refused(_))), "{line}");
        }
    }

    fn known_of(command: &str) -> Known {
        known(command).unwrap()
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
