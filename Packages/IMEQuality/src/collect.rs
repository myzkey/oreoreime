//! Puts many inputs through the probe and keeps what was seen, input by input.
use crate::{
    candidate::{MODES, SPLITS, STAGES},
    error::{refused, unusable, Error, Result},
    object,
    probe::{Answers, Typed},
    store::{fault, Store},
    value::Value,
};
use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{sync_channel, SyncSender, TrySendError},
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
    pub modes: Vec<&'static str>,
    pub retries: usize,
    pub timeout: f64,
    pub jobs: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            limit: 100,
            modes: MODES.to_vec(),
            retries: 2,
            timeout: 60.0,
            jobs: 1,
        }
    }
}

impl Options {
    /// What changes the result; how it is gone about does not.
    pub fn shaping(&self) -> Value {
        let sorted = |names: &[&str]| {
            let mut names = names.to_vec();
            names.sort_unstable();
            names.into_iter().collect::<Value>()
        };
        object! {"limit": self.limit, "stages": sorted(&STAGES), "modes": sorted(&self.modes), "splits": sorted(&SPLITS)}
    }
}

#[allow(dead_code)] // For `ab`, the next part of #141.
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
                Ok(answer) => {
                    let error = fault(&answer).map(str::to_owned);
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
        let result = answers.iter().try_for_each(&mut take);
        stop.store(true, Ordering::Relaxed);
        result
    });
    let status = if result.is_ok() { "finished" } else { "failed" };
    store.finish_run(run, status)?;
    result.map(|()| Counts {
        asked: count,
        failed,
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
}
