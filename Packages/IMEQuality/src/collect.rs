//! Puts many inputs through the probe and keeps what was seen, input by input.
use crate::{
    candidate::{number, FINGERPRINTS, MODES, SPLITS, STAGES},
    error::{about, refused, unusable, Error, Result},
    object,
    probe::{Answers, Typed},
    sqlite::Row,
    store::{fault, Store},
    value::{Map, Value},
};
use std::{
    collections::HashSet,
    fs::File,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{sync_channel, RecvTimeoutError, SyncSender, TrySendError},
        Arc,
    },
    thread,
    time::Duration,
};

/// So many failures in a row are no accident of single inputs.
const GIVE_UP_AFTER: usize = 5;

#[derive(Clone)]
pub struct Options {
    pub limit: i64,
    pub stages: Vec<&'static str>,
    pub modes: Vec<&'static str>,
    pub splits: Vec<&'static str>,
    pub retries: usize,
    pub timeout: f64,
    pub jobs: usize,
    /// Whether somebody wants the run to end now.
    pub interrupted: fn() -> bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            limit: 100,
            stages: STAGES.to_vec(),
            modes: MODES.to_vec(),
            splits: SPLITS.to_vec(),
            retries: 2,
            timeout: 60.0,
            jobs: 1,
            interrupted: || false,
        }
    }
}

impl Options {
    pub fn check(&self) -> Result<()> {
        number(self.limit, "limit", 1, 100)?;
        number(self.retries as i64, "retries", 0, 10)?;
        // Each has an engine of its own in memory.
        number(self.jobs as i64, "jobs", 1, 4)?;
        if !(0.001..=86_400.0).contains(&self.timeout) {
            return refused("timeout: not a time in seconds, of at most a day");
        }
        Ok(())
    }

    /// What changes the result; how it is gone about does not.
    pub fn shaping(&self) -> Value {
        let sorted = |names: &[&str]| {
            let mut names = names.to_vec();
            names.sort_unstable();
            names.dedup();
            names.into_iter().collect::<Value>()
        };
        object! {"limit": self.limit, "stages": sorted(&self.stages), "modes": sorted(&self.modes), "splits": sorted(&self.splits)}
    }
}

/// What a run asked, and how much of it failed. The commands print the summary in the
/// store instead; the tests read these.
#[cfg_attr(not(test), allow(dead_code))]
pub struct Counts {
    pub asked: usize,
    pub failed: usize,
}

type Seen<'a> = (&'a Value, Result<Value>);

/// Puts it in line unless everything ends.
fn put<'a>(answers: &SyncSender<Seen<'a>>, mut seen: Seen<'a>, stop: &AtomicBool) {
    while !stop.load(Ordering::Relaxed) {
        match answers.try_send(seen) {
            Err(TrySendError::Full(back)) => seen = back,
            _ => return,
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// Asks for what is not there yet. Ends the run, one way or another. `probe` makes one
/// that gives up when the flag is set.
pub fn collect<P: Answers>(
    store: &Store,
    run: &str,
    inputs: &[Value],
    options: &Options,
    probe: impl Fn(Arc<AtomicBool>) -> Result<P> + Sync,
    mut progress: impl FnMut(usize, usize, usize),
) -> Result<Counts> {
    let mut done = HashSet::new();
    let known = "SELECT input FROM collected WHERE run=? AND status='done'";
    store.db.each(known, &[run.into()], |row| {
        done.insert(row.text("input").to_owned());
        Ok(())
    })?;
    let id = |item: &Value| item["id"].as_str().unwrap_or_default().to_owned();
    let todo: Vec<&Value> = inputs
        .iter()
        .filter(|item| !done.contains(&id(item)))
        .collect();
    let stop = Arc::new(AtomicBool::new(false));
    let next = AtomicUsize::new(0);

    let ask = |current: &mut Option<P>, item: &Value| -> Result<Value> {
        let probe = match current {
            Some(probe) => probe,
            None => current.insert(probe(stop.clone())?),
        };
        let typed = match (item["typed_keys"].as_str(), item["reading"].as_str()) {
            (Some(keys), _) => Typed::Keys(keys),
            (None, reading) => Typed::Reading(reading.unwrap_or_default()),
        };
        probe.ask(&id(item), typed, &options.modes, options.limit)
    };
    let work = |answers: SyncSender<_>| {
        let mut current = None;
        while let Some(item) = todo.get(next.fetch_add(1, Ordering::Relaxed)) {
            let mut answer = unusable("not asked");
            for _ in 0..=options.retries {
                answer = ask(&mut current, item);
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                match &answer {
                    // The probe is gone with it; the next attempt gets a new one.
                    Err(Error::Unusable(_)) => current = None,
                    Err(_) => break,
                    Ok(seen) if seen["observations"].items().any(|one| fault(one).is_some()) => {}
                    Ok(_) => break,
                }
            }
            put(&answers, (item, answer), &stop);
        }
    };
    let (mut count, mut failed, mut row) = (0, 0, 0);
    let result = thread::scope(|scope| {
        // Bounded, so that nothing piles up when writing is slower than asking.
        let (send, answers) = sync_channel(8);
        for _ in 0..options.jobs.clamp(1, 4).min(todo.len()) {
            let send = send.clone();
            scope.spawn(|| work(send));
        }
        drop(send);
        let mut take = |(item, answer): Seen| -> Result<()> {
            let (answer, error) = match answer {
                Ok(mut answer) => {
                    let error = fault(&answer).map(str::to_owned);
                    let seen = answer["observations"].items();
                    let wanted = seen.filter(|one| {
                        let stage = one["stage"].as_str().unwrap_or_default();
                        options.stages.contains(&stage)
                    });
                    let wanted: Value = wanted.collect();
                    answer.set("observations", wanted);
                    (answer, error)
                }
                Err(Error::Unusable(error)) => (Value::map(), Some(error)),
                Err(other) => return Err(other),
            };
            let same = ["reading", "unfinished"].map(|name| {
                let one = |value: &Value| value[name].as_str().unwrap_or_default().to_owned();
                (one(&answer), one(item))
            });
            let [reading, unfinished] = same;
            if error.is_none() && (reading.0 != reading.1 || unfinished.0 != unfinished.1) {
                return refused(format!(
                    "{}: the app read '{}' and '{}' instead of '{}' and '{}'",
                    id(item),
                    reading.0,
                    unfinished.0,
                    reading.1,
                    unfinished.1
                ));
            }
            let fine = store.add_answer(run, &id(item), &answer, error.as_deref())?;
            count += 1;
            failed += usize::from(!fine);
            row = if fine { 0 } else { row + 1 };
            progress(count, todo.len(), failed);
            if row >= GIVE_UP_AFTER {
                let last = error.unwrap_or_else(|| "an error of the engine".into());
                return unusable(format!(
                    "{run}: {row} inputs in a row failed, the last with \"{last}\""
                ));
            }
            Ok(())
        };
        let result = loop {
            let seen = answers.recv_timeout(Duration::from_millis(200));
            if (options.interrupted)() {
                break Err(Error::Stopped);
            }
            match seen {
                Ok(seen) => {
                    if let Err(error) = take(seen) {
                        break Err(error);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break Ok(()),
            }
        };
        stop.store(true, Ordering::Relaxed);
        result
    });
    let status = match &result {
        Ok(()) => "finished",
        Err(Error::Stopped) => "cancelled",
        Err(_) => "failed",
    };
    store.finish_run(run, status)?;
    result.map(|()| Counts {
        asked: count,
        failed,
    })
}

/// One collector for one database: two would undo each other's order. Until the file
/// that is given back is closed.
pub fn alone(database: &Path) -> Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut name = database.as_os_str().to_owned();
    name.push(".lock");
    let mut file = File::options();
    let file = file.create(true).truncate(false).write(true).mode(0o600);
    let file = file.open(&name).map_err(about(database))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(_) => refused(format!(
            "{}: something else is collecting into it",
            database.display()
        )),
    }
}

/// How a run is begun.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Begin {
    New,
    /// Go on with the run that has the same engine, input and options.
    Resume,
    /// The same once more, as another run.
    Again,
}

/// A new run, or the one to go on with. Only ever with the same things.
pub fn open_run(
    store: &Store,
    prints: &Value,
    how: Begin,
    seed: Option<i64>,
    manifest: &str,
) -> Result<String> {
    let mut own = Value::map();
    for name in FINGERPRINTS {
        own.set(name, &prints[name]);
    }
    let base = format!("run-{}", &own.digest()[..12]);
    let sql = "SELECT id FROM runs WHERE id=? OR id GLOB ? ORDER BY created,rowid";
    let same = [Value::from(&base), format!("{base}-[0-9]*").into()];
    let same = store.db.all(sql, &same)?;
    let last = same.last().map(|row| row.text("id").to_owned());
    match (how, last) {
        (Begin::Resume, Some(last)) => {
            store.continue_run(&last)?;
            Ok(last)
        }
        (Begin::Resume, None) => {
            let sql = "SELECT * FROM runs ORDER BY rowid DESC LIMIT 1";
            let Some(last) = store.db.first(sql, &[])? else {
                return refused("there is no run to go on with");
            };
            let column = |name| if name == "commit" { "commit_hash" } else { name };
            let changed = FINGERPRINTS.into_iter();
            let changed: Vec<&str> = changed
                .filter(|name| last[column(name)] != prints[*name])
                .collect();
            refused(format!(
                "{} cannot go on: {} changed since; start a new run without --resume",
                last.text("id"),
                changed.join(", ")
            ))
        }
        (Begin::New, Some(last)) => refused(format!("{last} exists with the same engine, input and options; use --resume to go on with it, or --again to do it once more")),
        (_, last) => {
            let run = match last {
                None => base,
                Some(_) => format!("{base}-{}", same.len() + 1),
            };
            store.start_run(&run, prints, seed, manifest)?;
            Ok(run)
        }
    }
}

/// What a run found, in numbers.
pub fn summary(store: &Store, run: &str) -> Result<Value> {
    let all = |sql: &str| store.db.all(sql, &[run.into()]);
    let one = |sql: &str| -> Result<i64> {
        let row = store.db.first(sql, &[run.into()])?;
        Ok(row.map_or(0, |row| row.int("n")))
    };
    let Some(found) = store
        .db
        .first("SELECT status FROM runs WHERE id=?", &[run.into()])?
    else {
        return refused(format!("run {run}: unknown"));
    };
    let unique = "SELECT DISTINCT key_reading,key_surface FROM observations JOIN retrievals ON id=retrieval WHERE run=?";
    let open = format!("SELECT count(*) AS n FROM ({unique}) AS seen WHERE NOT EXISTS (SELECT 1 FROM approved_labels WHERE key_reading=seen.key_reading AND key_surface=seen.key_surface)
                    AND NOT EXISTS (SELECT 1 FROM current_records WHERE key_reading=seen.key_reading AND key_surface=seen.key_surface)");
    let nothing = "SELECT count(*) AS n FROM collected WHERE run=? AND status='done' AND NOT EXISTS (SELECT 1 FROM retrievals WHERE retrievals.run=collected.run AND retrievals.input=collected.input)";
    let requests = all("SELECT mode,stage,retrieval_limit,count(*) AS requests,sum(status='empty') AS empty,sum(status='error') AS errors,sum(returned) AS candidates,avg(milliseconds) AS milliseconds
                      FROM retrievals WHERE run=? GROUP BY mode,stage,retrieval_limit ORDER BY mode,stage,retrieval_limit")?;
    let ranks = all("SELECT CASE WHEN rank=1 THEN '1' WHEN rank<=8 THEN '2-8' WHEN rank<=30 THEN '9-30' ELSE '31-' END AS place,count(DISTINCT key_reading||char(0)||key_surface) AS different
                     FROM observations JOIN retrievals ON id=retrieval WHERE run=? AND stage='presented' GROUP BY place ORDER BY min(rank)")?;
    let categories = all("SELECT category,count(*) AS inputs,sum(status='failed') AS failed,sum(prefix_of IS NOT NULL) AS beginnings FROM collected JOIN inputs ON inputs.id=input WHERE run=? GROUP BY category ORDER BY category")?;
    let errors = all("SELECT error,count(*) AS n FROM collected WHERE run=? AND error IS NOT NULL GROUP BY error ORDER BY count(*) DESC LIMIT 20")?;
    let pairs = |rows: &[Row], name: &str, count: &str| -> Value {
        let pair = |row: &Row| (row.text(name).to_owned(), row.int(count));
        rows.iter().map(pair).collect::<Map>().into()
    };
    let sum = |name: &str| categories.iter().map(|row| row.int(name)).sum::<i64>();
    Ok(object! {
        "run": run,
        "status": found.text("status"),
        "inputs": sum("inputs"),
        "failed": sum("failed"),
        "nothing_to_ask": one(nothing)?,
        "different_candidates": one(&format!("SELECT count(*) AS n FROM ({unique})"))?,
        "unclassified": one(&open)?,
        "requests": requests.iter().map(Row::object).collect::<Value>(),
        "presented_by_rank": pairs(&ranks, "place", "different"),
        "categories": categories.iter().map(Row::object).collect::<Value>(),
        "errors": pairs(&errors, "error", "n"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::{prints, with_input};

    /// Says what it is told to, one after another.
    struct Told<'a>(&'a AtomicUsize, &'a [&'a str]);

    impl Answers for Told<'_> {
        fn ask(&mut self, id: &str, _: Typed, _: &[&str], _: i64) -> Result<Value> {
            let at = self.0.fetch_add(1, Ordering::Relaxed);
            let seen = match self.1[at.min(self.1.len() - 1)] {
                "gone" => return unusable("gone"),
                "error" => object! {"error": "late", "candidates": Vec::<Value>::new()},
                word => {
                    object! {"candidates": vec![object! {"reading": "あ", "surface": word, "origin": "o"}]}
                }
            };
            let mut one = object! {"stage": "ranked", "mode": "diagnostic", "limit": 9usize};
            one.merge(&seen);
            Ok(object! {"id": id, "reading": "あ", "unfinished": "", "observations": vec![one]})
        }
    }

    fn collected(words: &[&str], reading: &str) -> (Result<Counts>, String, usize) {
        let store = with_input("1");
        let manifest = store.add_manifest("run", &Value::map()).unwrap();
        store.start_run("run", &prints(), None, &manifest).unwrap();
        let input =
            object! {"id": "1", "reading": reading, "unfinished": "", "typed_keys": Value::Null};
        let asked = AtomicUsize::new(0);
        let probe = |_| Ok(Told(&asked, words));
        let found = collect(
            &store,
            "run",
            &[input],
            &Options::default(),
            probe,
            |_, _, _| {},
        );
        let status = store
            .db
            .first("SELECT status FROM runs", &[])
            .unwrap()
            .unwrap();
        (
            found,
            status.text("status").into(),
            asked.load(Ordering::Relaxed),
        )
    }

    #[test]
    fn a_failure_is_tried_again_and_then_noted() {
        for (words, failed, asked) in [
            (&["亜"][..], 0, 1),
            (&["gone", "error", "亜"], 0, 3),
            (&["gone"], 1, 3),
            (&["error"], 1, 3),
        ] {
            let (found, status, times) = collected(words, "あ");
            let found = found.unwrap();
            assert_eq!((found.asked, found.failed, times), (1, failed, asked));
            assert_eq!(status, "finished");
        }
    }

    #[test]
    fn another_reading_than_was_typed_ends_the_run() {
        let (found, status, _) = collected(&["亜"], "い");
        assert!(matches!(found, Err(Error::Refused(_))));
        assert_eq!(status, "failed");
    }

    #[test]
    fn many_failures_in_a_row_end_the_run() {
        let store = Store::in_memory().unwrap();
        let source = crate::store::Source {
            name: "t",
            sha256: "0",
            kind: "synthetic",
            license: "MIT",
            origin: "t",
            publishable: true,
        };
        let inputs: Vec<Value> = (0..9)
            .map(|n: usize| object! {"id": n.to_string(), "reading": "あ", "category": "c", "family": "f", "unfinished": "", "split": "train", "roots": Vec::<String>::new()})
            .collect();
        let source = store.add_source(&source).unwrap().0;
        store.add_inputs(source, &inputs).unwrap();
        let manifest = store.add_manifest("run", &Value::map()).unwrap();
        store.start_run("run", &prints(), None, &manifest).unwrap();
        let asked = AtomicUsize::new(0);
        let options = Options {
            retries: 0,
            ..Options::default()
        };
        let probe = |_| Ok(Told(&asked, &["gone"]));
        let found = collect(&store, "run", &inputs, &options, probe, |_, _, _| {});
        assert!(matches!(found, Err(Error::Unusable(why)) if why.contains("5 inputs in a row")));
        let kept = store.db.all("SELECT * FROM collected", &[]).unwrap();
        assert_eq!(kept.len(), 5);
    }

    /// Two spellings and one more than was asked for, whatever the input.
    struct Same;

    impl Answers for Same {
        fn ask(&mut self, id: &str, typed: Typed, modes: &[&str], limit: i64) -> Result<Value> {
            let (Typed::Reading(reading) | Typed::Keys(reading)) = typed;
            let one = |stage: &str, mode: &str, count: i64| {
                let row = |n: i64| object! {"reading": reading, "surface": format!("{reading}{n}"), "origin": "o"};
                object! {"stage": stage, "mode": mode, "limit": limit, "candidates": (0..count).map(row).collect::<Value>()}
            };
            let seen = modes.iter().flat_map(|mode| {
                [
                    one("ranked", mode, limit),
                    one("presented", mode, limit + 1),
                ]
            });
            let seen: Value = seen.collect();
            Ok(object! {"id": id, "reading": reading, "unfinished": "", "observations": seen})
        }
    }

    const INPUTS: [[&str; 3]; 6] = [
        ["a", "あ", "train"],
        ["b", "い", "train"],
        ["c", "う", "development"],
        ["d", "え", "train"],
        ["e", "お", "holdout"],
        ["f", "か", "train"],
    ];

    fn inputs() -> Vec<Value> {
        let input = |[id, reading, split]: &[&str; 3]| object! {"id": *id, "reading": *reading, "unfinished": "", "typed_keys": Value::Null, "split": *split};
        INPUTS.iter().map(input).collect()
    }

    fn set() -> Store {
        crate::store::tests::with_inputs("t", true, &INPUTS).0
    }

    fn begin(store: &Store, how: Begin) -> Result<String> {
        let manifest = object! {"inputs": INPUTS.len()};
        let manifest = store.add_manifest("run", &manifest).unwrap();
        open_run(store, &prints(), how, Some(42), &manifest)
    }

    fn found(store: &Store) -> Vec<Vec<Value>> {
        let sql = "SELECT input,stage,mode,retrieval_limit,returned,rank,surface,origin FROM retrievals LEFT JOIN observations ON retrieval=id ORDER BY 1,2,3,4,6";
        let rows = store.db.all(sql, &[]).unwrap();
        rows.into_iter().map(|row| row.cells).collect()
    }

    fn few() -> Options {
        Options {
            limit: 3,
            modes: vec!["conversion"],
            ..Options::default()
        }
    }

    fn all(store: &Store, run: &str, options: &Options) -> Result<Counts> {
        collect(store, run, &inputs(), options, |_| Ok(Same), |_, _, _| {})
    }

    #[test]
    fn a_run_that_is_stopped_can_go_on_and_ends_up_the_same() {
        use std::sync::atomic::AtomicI64;
        static LEFT: AtomicI64 = AtomicI64::new(3);
        let whole = set();
        let run = begin(&whole, Begin::New).unwrap();
        assert_eq!(all(&whole, &run, &few()).unwrap().asked, 6);
        let result = summary(&whole, &run).unwrap();
        assert_eq!(result["status"].as_str(), Some("finished"));
        assert_eq!(result["inputs"].as_int(), Some(6));
        let rows = result["requests"].items();
        let mut requests: Vec<_> = rows
            .map(|row| {
                (
                    row["stage"].as_str().unwrap(),
                    row["candidates"].as_int().unwrap(),
                )
            })
            .collect();
        requests.sort_unstable();
        assert_eq!(requests, [("presented", 24), ("ranked", 18)]);

        let store = set();
        let run = begin(&store, Begin::New).unwrap();
        let options = Options {
            interrupted: || LEFT.fetch_sub(1, Ordering::Relaxed) <= 0,
            ..few()
        };
        assert!(matches!(all(&store, &run, &options), Err(Error::Stopped)));
        let status = |store: &Store| summary(store, &run).unwrap()["status"].clone();
        assert_eq!(status(&store).as_str(), Some("cancelled"));
        let kept = store.counts().unwrap()["collected"].as_int().unwrap();
        assert!(kept < 6);
        assert_eq!(begin(&store, Begin::Resume).unwrap(), run);
        let rest = all(&store, &run, &few()).unwrap();
        assert_eq!(rest.asked as i64, 6 - kept);
        assert_eq!(status(&store).as_str(), Some("finished"));
        assert_eq!(found(&store), found(&whole));
        assert!(crate::validate::problems(&store).unwrap().is_empty());
        // Several at once see the same.
        let store = set();
        let run = begin(&store, Begin::New).unwrap();
        all(&store, &run, &Options { jobs: 4, ..few() }).unwrap();
        assert_eq!(found(&store), found(&whole));
    }

    #[test]
    fn only_the_wanted_stages_are_kept() {
        let store = set();
        let run = begin(&store, Begin::New).unwrap();
        let options = Options {
            stages: vec!["presented"],
            ..few()
        };
        all(&store, &run, &options).unwrap();
        assert!(found(&store)
            .iter()
            .all(|row| row[1].as_str() == Some("presented")));
        assert!(!found(&store).is_empty());
    }

    #[test]
    fn runs_are_told_apart() {
        let store = set();
        let run = begin(&store, Begin::New).unwrap();
        let error = begin(&store, Begin::New).unwrap_err().to_string();
        assert!(error.contains("--resume"), "{error}");
        let again = format!("{run}-2");
        assert_eq!(begin(&store, Begin::Again).unwrap(), again);
        assert_eq!(begin(&store, Begin::Resume).unwrap(), again);
        let manifest = store.add_manifest("run", &Value::map()).unwrap();
        for name in FINGERPRINTS {
            let mut other = prints();
            other.set(name, "new");
            let error = open_run(&store, &other, Begin::Resume, None, &manifest);
            let error = error.unwrap_err().to_string();
            assert!(error.contains(&format!("{name} changed")), "{error}");
        }
        let mut other = prints();
        other.set("model", "new");
        let other = open_run(&store, &other, Begin::New, None, &manifest).unwrap();
        assert!(![run, again].contains(&other));
    }

    #[test]
    fn one_collector_for_one_database() {
        let folder = crate::store::tests::Folder::new("alone");
        let database = folder.0.join("q.sqlite3");
        let first = alone(&database).unwrap();
        let error = alone(&database).unwrap_err().to_string();
        assert!(error.contains("something else"), "{error}");
        drop(first);
        alone(&database).unwrap();
    }

    #[test]
    fn options_out_of_range_are_refused() {
        few().check().unwrap();
        for wrong in [
            Options { limit: 0, ..few() },
            Options {
                limit: 101,
                ..few()
            },
            Options { jobs: 0, ..few() },
            Options { jobs: 5, ..few() },
            Options {
                retries: 11,
                ..few()
            },
            Options {
                timeout: 0.0,
                ..few()
            },
            Options {
                timeout: f64::NAN,
                ..few()
            },
        ] {
            assert!(matches!(wrong.check(), Err(Error::Refused(_))));
        }
        let shaping = few().shaping();
        let other = Options {
            jobs: 2,
            retries: 5,
            ..few()
        };
        assert_eq!(other.shaping(), shaping);
        assert_ne!(Options { limit: 99, ..few() }.shaping(), shaping);
    }
}
