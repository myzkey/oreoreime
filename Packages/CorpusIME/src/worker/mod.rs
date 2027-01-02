//! Search, scoring, ranking and the last touches in one process (#134): what
//! `worker.py` did with the search as its child. `Worker` is the whole of
//! it as a library, for `server` (the program's `worker` command) and later for
//! `ffi`; see `docs/rust-worker.md`.
//!
//! Readings and candidates are only in memory: nothing is written, logged or
//! sent. What is reported about a failure never has them.
mod bundled;
mod cache;
mod ranking;
pub(crate) mod server;
#[cfg(test)]
pub(crate) mod tests;
mod vocabulary;

use crate::{
    arrange::{self, ArrangeError, Arranged, Found},
    finish::Extras,
    normalize, options, v2, Alternative, Engine, CANCELLED,
};
use cache::Cache;
use ranking::{Event, Plan, Ranking};
use serde_json::{json, Value};
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{Receiver, RecvTimeoutError},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

/// What the search is asked for, whatever is to be shown.
const FOUND: usize = 100;
/// How long one answer waits for ranking to be opened. Usually it is ready when
/// the search is; from a slow disk the dictionary answers alone meanwhile.
const PATIENCE: Duration = Duration::from_millis(300);
/// How often a request that waits is asked whether it was given up.
const GLANCE: Duration = Duration::from_millis(5);

#[derive(Clone, Debug, PartialEq)]
enum Wanted {
    Candidates,
    /// The readings of written text.
    Readings,
    /// How natural these are next to the reading.
    Comparison(Vec<String>),
}

/// One request, checked. Fields that are not known here are ignored, among them
/// the `context` of v2's ranking: v1 uses none.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    id: u64,
    reading: String,
    limit: usize,
    wanted: Wanted,
    timed: bool,
    trace: bool,
    /// Protected or private input: neither the answer nor the words that were
    /// looked up are kept, not even in memory.
    hidden: bool,
}

impl Request {
    /// Errors do not say what was sent.
    pub fn parse(message: &Value) -> Result<Self, &'static str> {
        let request = message.as_object().ok_or("Invalid request")?;
        let id = request.get("id").map_or(Some(0), Value::as_u64);
        let says = |field: &str| request.get(field) == Some(&Value::Bool(true));
        let text = |value: &Value, longest: usize| {
            let text = value.as_str()?;
            let fits = (1..=longest).contains(&text.chars().count()) && !text.contains('\0');
            fits.then(|| text.to_owned())
        };
        let reading = request
            .get("reading")
            .and_then(|reading| text(reading, 256));
        let limit = request.get("limit").ok_or("Invalid candidate limit")?;
        let wanted = match request.get("among") {
            None | Some(Value::Null) if says("written") => Wanted::Readings,
            None | Some(Value::Null) => Wanted::Candidates,
            Some(among) => {
                let readings = among.as_array().filter(|a| (1..160).contains(&a.len()));
                let readings = readings.and_then(|a| a.iter().map(|r| text(r, 24)).collect());
                Wanted::Comparison(readings.ok_or("Invalid comparison")?)
            }
        };
        let limit = match wanted {
            Wanted::Comparison(_) => 0,
            _ => limit
                .as_u64()
                .and_then(|limit| usize::try_from(limit).ok())
                .filter(|limit| (1..=100).contains(limit))
                .ok_or("Invalid candidate limit")?,
        };
        Ok(Self {
            id: id.ok_or("Invalid request number")?,
            reading: reading.ok_or("Invalid reading")?,
            limit,
            wanted,
            timed: says("timed"),
            trace: says("trace"),
            hidden: says("protected") || says("private"),
        })
    }
}

/// Why there is no answer.
enum Stop {
    Cancelled,
    Failed(String),
}
impl From<String> for Stop {
    fn from(error: String) -> Self {
        if error == CANCELLED {
            Self::Cancelled
        } else {
            Self::Failed(error)
        }
    }
}

fn milliseconds(time: Duration) -> f64 {
    time.as_secs_f64() * 1e3
}

pub struct Worker {
    engine: Engine,
    choice: v2::EngineChoice,
    /// None while it is being opened, and when it cannot be used.
    ranking: Option<Box<Ranking>>,
    events: Option<Receiver<Event>>,
    unusable: Option<String>,
    cache: Cache,
}

impl Worker {
    /// PROFILE is what `cargo xtask configure-engine` writes. Without a search
    /// there is no worker; without ranking it answers from the dictionary alone.
    pub fn open(profile: &Value) -> Result<Self, String> {
        let choice = match profile.get("engine").map(Value::as_str) {
            None | Some(Some("v1")) => v2::EngineChoice::V1,
            Some(Some("v2")) => v2::EngineChoice::V2,
            _ => return Err("Invalid engine".into()),
        };
        let ranked = |part: &Value| part.as_object().is_none_or(|part| !part.is_empty());
        if choice == v2::EngineChoice::V2
            && profile
                .get("v2_ranking")
                .is_some_and(|part| !part.is_null() && ranked(part))
        {
            return Err("There is no v2 ranking any more: take v2_ranking out".into());
        }
        let arguments = profile["base_arguments"].as_array();
        let arguments = arguments.ok_or("The profile has no base_arguments")?.iter();
        let arguments: Option<Vec<String>> =
            arguments.map(|a| a.as_str().map(str::to_owned)).collect();
        let arguments = arguments.ok_or("base_arguments holds only text")?;
        let dictionary = options::argument(&arguments, "--dictionary");
        let dictionary = dictionary.ok_or("Dictionary argument required")?;
        let events = Plan::parse(profile, Path::new(&dictionary))?.open();
        let engine = thread::scope(|scope| {
            let words = scope.spawn(|| vocabulary::check(&arguments));
            let engine = options::open(&arguments);
            words.join().unwrap_or(Err("Vocabulary".into()))?;
            engine
        })?;
        Ok(Self {
            engine,
            choice,
            ranking: None,
            events: Some(events),
            unusable: None,
            cache: Cache::default(),
        })
    }

    /// The latest request that was given up. Requests are numbered upwards, so
    /// this gives up the earlier ones too. It may change while one is answered.
    pub fn given_up(&self) -> Arc<AtomicU64> {
        self.engine.given_up.clone()
    }

    /// Why the dictionary answers alone, if that is for good.
    pub fn unusable(&self) -> Option<&str> {
        self.unusable.as_deref()
    }

    /// Nothing is left of what was asked until now: no answers, no words that were
    /// looked up, nothing of what the model computed. For when what was just typed
    /// turns out to be protected or private.
    pub fn forget(&mut self) {
        self.cache = Cache::default();
        self.engine.forget();
        if let Some(ranking) = &mut self.ranking {
            ranking.forget();
        }
    }

    /// The answer in the protocol's words. An error is for good: the engine's
    /// files are damaged, or the request was not one.
    pub fn answer(&mut self, request: &Request) -> Result<Value, String> {
        self.engine.request = request.id;
        let mut found = match self.found(request) {
            Ok(found) => found,
            Err(Stop::Cancelled) => json!({ "surfaces": [], "cancelled": true }),
            Err(Stop::Failed(error)) => return Err(error),
        };
        if request.id != 0 {
            found["id"] = request.id.into();
        }
        Ok(found)
    }

    fn found(&mut self, request: &Request) -> Result<Value, Stop> {
        if self.engine.cancelled() {
            return Err(Stop::Cancelled);
        }
        match &request.wanted {
            Wanted::Candidates => self.candidates(request),
            Wanted::Readings => {
                let (reading, limit) = (&request.reading, request.limit);
                let readings = self
                    .engine
                    .apart(request.hidden, |engine| engine.readings(reading, limit))?;
                Ok(json!({ "surfaces": readings }))
            }
            Wanted::Comparison(others) => {
                let mut readings = vec![request.reading.clone()];
                readings.extend_from_slice(others);
                let compared = self
                    .engine
                    .apart(request.hidden, |engine| engine.compare(&readings))?;
                let (surfaces, costs): (Vec<_>, Vec<_>) = compared.into_iter().unzip();
                Ok(json!({ "surfaces": surfaces, "costs": costs }))
            }
        }
    }

    fn candidates(&mut self, request: &Request) -> Result<Value, Stop> {
        let started = Instant::now();
        let reading = normalize(&request.reading);
        self.look();
        // What the search found is not kept, so a trace asks it again.
        let known = match request.hidden || request.trace {
            true => None,
            false => self.cache.get(&reading),
        };
        let judge = |ranking: &Option<Box<Ranking>>, arranged: &Arranged| {
            let judge = ranking.as_ref().and_then(|r| r.arranger.judge());
            arrange::shown(arranged, judge, request.limit)
        };
        // Which engine answered, for whoever measures (`timed` or `trace`).
        let mut route = json!({});
        let (shown, mut stages, traced) = match known {
            Some(arranged) => (judge(&self.ranking, arranged), json!({}), None),
            None => {
                let (surfaces, alternatives) =
                    self.search(&request.reading, request.hidden, &mut route)?;
                let searched = started.elapsed();
                self.wait()?;
                let extras = Extras::of(&reading);
                let found = Found {
                    reading: &reading,
                    alternatives: &alternatives,
                    extras: &extras,
                };
                let begun = Instant::now();
                let ranked = self.rank(&found, request.hidden)?;
                let (arranged, scored, note) = match ranked {
                    Ok((arranged, scored)) => {
                        let note = arranged.failed.is_some().then_some("not judged");
                        (arranged, scored, note)
                    }
                    Err(note) => {
                        let plain = Arranged::unranked(surfaces.clone(), &found);
                        (plain, Duration::ZERO, Some(note))
                    }
                };
                let shown = judge(&self.ranking, &arranged);
                let traced = request.trace.then(|| {
                    let decoder = &surfaces[..request.limit.min(surfaces.len())];
                    let origins = arrange::origins(&shown.surfaces, &alternatives, &extras);
                    let doubts = shown.doubted.as_ref();
                    let doubts = doubts.map(|_| arrange::doubts(&arranged, &shown.surfaces));
                    (json!(decoder), json!(origins), doubts, note)
                });
                // An answer that ranking could improve is not kept.
                if !request.hidden && note.is_none() {
                    self.cache.keep(&reading, arranged);
                }
                if let Some(note) = note.filter(|_| request.timed) {
                    route["ranking"] = note.into();
                }
                let rest = begun.elapsed().saturating_sub(scored);
                let stages = json!({
                    "search": milliseconds(searched), "searchTransport": 0.0,
                    "neural": milliseconds(scored), "rank": milliseconds(rest),
                });
                (shown, stages, traced)
            }
        };
        let mut found = json!({ "surfaces": shown.surfaces, "phrases": shown.phrases });
        if let Some(doubted) = shown.doubted {
            found["doubted"] = json!(doubted);
        }
        if let Some((decoder, origins, doubts, note)) = traced {
            found["decoder"] = decoder;
            found["origins"] = origins;
            if let Some(doubts) = doubts {
                found["doubts"] = json!(doubts);
            }
            if let Some(note) = note {
                found["ranking"] = note.into();
            }
        }
        if request.timed {
            stages["worker"] = milliseconds(started.elapsed()).into();
            found["timings"] = stages;
        }
        if request.timed || request.trace {
            for (field, value) in route.as_object().into_iter().flatten() {
                found[field] = value.clone();
            }
        }
        Ok(found)
    }

    /// What the search found. NOTED is told which engine answered, and why v1
    /// did if v2 was asked for; nothing for v1.
    fn search(
        &mut self,
        reading: &str,
        hidden: bool,
        noted: &mut Value,
    ) -> Result<(Vec<String>, Vec<Alternative>), Stop> {
        let mut route = v2::Route::new(self.choice, None)?;
        let nothing = v2::Fields::default();
        let found = self.engine.apart(hidden, |engine| {
            v2::search(engine, reading, &nothing, FOUND, &mut route)
        });
        route.annotate(noted);
        Ok(found?)
    }

    /// The list, or in a word why the dictionary has to answer alone.
    fn rank(
        &mut self,
        found: &Found,
        hidden: bool,
    ) -> Result<Result<(Arranged, Duration), &'static str>, Stop> {
        let Some(ranking) = &mut self.ranking else {
            let note = match self.unusable {
                Some(_) => "unusable",
                None => "opening",
            };
            return Ok(Err(note));
        };
        let engine = &self.engine;
        let cancel = || engine.cancelled();
        match catch_unwind(AssertUnwindSafe(|| ranking.rank(found, hidden, &cancel))) {
            Ok(Ok(ranked)) => Ok(Ok(ranked)),
            Ok(Err(ArrangeError::Cancelled)) => Err(Stop::Cancelled),
            Ok(Err(_)) => Ok(Err("failed")),
            Err(_) => {
                // It may have been left half changed.
                self.give_up_ranking("Internal error".into());
                Ok(Err("failed"))
            }
        }
    }

    fn give_up_ranking(&mut self, why: String) {
        (self.ranking, self.events, self.unusable) = (None, None, Some(why));
        // It was ranked with what turned out to be damaged. What the model held
        // of the last request went with `ranking`.
        self.cache.clear();
    }

    fn receive(&mut self, event: Event) {
        match event {
            Event::Ready(ranking) => self.ranking = Some(ranking),
            Event::Unusable(why) => self.give_up_ranking(why),
        }
    }

    /// Takes note of what has been opened, or turned out to be damaged, since.
    fn look(&mut self) {
        while let Some(event) = self.events.as_ref().and_then(|e| e.try_recv().ok()) {
            self.receive(event);
        }
    }

    fn wait(&mut self) -> Result<(), Stop> {
        let until = Instant::now() + PATIENCE;
        while self.ranking.is_none() {
            let left = until.saturating_duration_since(Instant::now());
            let Some(events) = self.events.as_ref().filter(|_| !left.is_zero()) else {
                break;
            };
            match events.recv_timeout(left.min(GLANCE)) {
                Ok(event) => self.receive(event),
                Err(RecvTimeoutError::Disconnected) => {
                    self.give_up_ranking("Ranking could not be opened".into())
                }
                Err(RecvTimeoutError::Timeout) if self.engine.cancelled() => {
                    return Err(Stop::Cancelled)
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        Ok(())
    }
}

/// Notes that a request was given up, and all before it.
pub fn give_up(given_up: &AtomicU64, request: u64) {
    given_up.fetch_max(request, Ordering::Relaxed);
}
