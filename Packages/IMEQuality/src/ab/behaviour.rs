//! How the engines behave while they are used (#85), asked through the worker itself, the
//! one process that the app starts, without the app around it:
//!
//! - typing: every prefix of some development sentences, one after another, as the app
//!   asks after each key. A key press changes the first candidate when the new first
//!   candidate does not begin with the one before; and whether it settles at the end.
//! - the whole development sentences: Top1, Recall@8 and the list of thirty, with the
//!   time of each answer; those the app would have given up (five seconds), those not
//!   answered at all, and those that v1 answered in place of v2 (`fallback`).
//! - cold start: from starting the worker to its first answer, and to the first answer
//!   that is ranked (the dictionary answers alone while the model is opened).
//! - giving up: long text asked and given up at different moments, how soon the worker is
//!   free, how many were answered anyway, and whether the next answer is still right.
//! - memory: the most that macOS charged to the worker (peak footprint).
//!
//! Each side is started afresh in every round, and the rounds take the sides in another
//! order each time, so that a machine that others use is shared alike. Development
//! sentences only; they were looked at and tuned with, so nothing here decides.
use super::{
    conditions::{shares, Rules},
    count::times,
};
use crate::{
    child::Lines,
    error::{Error, Result},
    object,
    runtime::Runtime,
    sentences::{having, spellings, Item, Variant},
    value::{Map, Value},
};
use std::{
    collections::HashSet,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

/// How long the app waits for one answer (`EngineAdapter`'s `responseTimeout`).
const APP_PATIENCE: f64 = 5_000.0;
/// How long is waited here before a worker is taken for stuck, and started again.
const PATIENCE: f64 = 30.0;
/// How long the model may take to be opened.
const OPENING: Duration = Duration::from_secs(120);
/// What the app asks for when the conversion key is pressed, and the first page.
const LISTED: usize = 30;
const PAGE: usize = 8;
/// Long text that is given up, as in EngineContractTests' `give-up`.
const LONG: usize = 250;
const FIRST: &str = "きょう";

/// How much is measured.
#[derive(Clone, Debug)]
pub struct Plan {
    pub rounds: usize,
    /// One in so many development sentences is typed.
    pub every: usize,
    /// How many long texts are given up in each round.
    pub cancels: usize,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            rounds: 3,
            every: 10,
            cancels: 20,
        }
    }
}

/// One configuration that is measured.
#[derive(Clone, Debug)]
pub struct Side {
    pub name: String,
    pub runtime: PathBuf,
    /// False where ranking is left out on purpose, so that the dictionary answers alone.
    pub ranked: bool,
}

/// One answer, or none.
#[derive(Clone, Debug, Default)]
struct Answer {
    surfaces: Vec<String>,
    milliseconds: f64,
    /// Which engine answered, where the worker says so (v2 only), and why v1 did.
    engine: Option<String>,
    fallback: Option<String>,
    /// Why the dictionary answered alone.
    alone: Option<String>,
}

struct Worker {
    lines: Lines,
    next: u64,
}

impl Worker {
    /// A worker that is ready, and the times to its first answer and its first ranked one.
    fn start(runtime: &Runtime, ranked: bool) -> Result<(Self, f64, f64)> {
        let started = Instant::now();
        let mut worker = Self {
            lines: runtime.worker()?,
            next: 0,
        };
        let mut first = None;
        loop {
            let answer = worker.ask(FIRST, PAGE, &[]);
            let answer =
                answer.ok_or_else(|| Error::Unusable("the worker did not answer".into()))?;
            let spent = started.elapsed();
            first.get_or_insert(spent.as_secs_f64() * 1e3);
            match answer.alone.as_deref() {
                Some("opening") if spent < OPENING => {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
                None if ranked => {}
                Some("unusable") if !ranked => {}
                other => {
                    let why = other.unwrap_or("it is ranked");
                    return Err(Error::Unusable(format!(
                        "the worker does not answer as configured: {why}"
                    )));
                }
            }
            let ready = spent.as_secs_f64() * 1e3;
            return Ok((worker, first.unwrap_or(ready), ready));
        }
    }

    fn send(&mut self, request: Value) -> Option<u64> {
        self.next += 1;
        let mut request = request;
        request.set("id", self.next as i64);
        self.lines.send(&request).then_some(self.next)
    }

    fn receive(&mut self, started: Instant) -> Option<(Value, f64)> {
        let answer = self.lines.answer(PATIENCE).ok()?;
        let spent = started.elapsed().as_secs_f64() * 1e3;
        Some((Value::parse(&answer).ok()?, spent))
    }

    /// With `timed`, so that the worker says who answered; the answer is the same.
    fn ask(&mut self, reading: &str, limit: usize, more: &[&str]) -> Option<Answer> {
        let mut request = object! {"reading": reading, "limit": limit, "timed": true};
        for flag in more {
            request.set(flag, true);
        }
        let started = Instant::now();
        self.send(request)?;
        let (answer, milliseconds) = self.receive(started)?;
        let text = |name: &str| answer[name].as_str().map(str::to_owned);
        Some(Answer {
            surfaces: answer["surfaces"]
                .items()
                .filter_map(|s| s.as_str().map(str::to_owned))
                .collect(),
            milliseconds,
            engine: text("engine"),
            fallback: text("fallback"),
            alone: text("ranking"),
        })
    }

    /// The most that macOS charged to it.
    fn footprint(&self) -> Option<u64> {
        peak_footprint(self.lines.process.id())
    }
}

#[cfg(target_os = "macos")]
fn peak_footprint(pid: u32) -> Option<u64> {
    // `struct rusage_info_v4` is 296 bytes: a UUID of 16, then 35 numbers of 8. Its
    // `ri_lifetime_max_phys_footprint` is at byte 240.
    extern "C" {
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut [u64; 37]) -> i32;
    }
    let mut usage = [0u64; 37];
    // SAFETY: the buffer is as large as RUSAGE_INFO_V4 (4) writes, and lives through the
    // call; a process that has gone only makes it fail.
    let status = unsafe { proc_pid_rusage(pid as i32, 4, &mut usage) };
    (status == 0).then_some(usage[30])
}

#[cfg(not(target_os = "macos"))]
fn peak_footprint(_: u32) -> Option<u64> {
    None
}

/// The load of the machine over the last minute, for the record.
pub fn load() -> Option<f64> {
    extern "C" {
        fn getloadavg(loads: *mut f64, count: i32) -> i32;
    }
    let mut loads = [0.0f64; 3];
    // SAFETY: room for the three that are asked for.
    let found = unsafe { getloadavg(loads.as_mut_ptr(), 3) };
    (found >= 1).then_some((loads[0] * 100.0).round() / 100.0)
}

/// What one side did in one round.
#[derive(Default)]
struct Round {
    first: f64,
    ready: f64,
    typed: Vec<Vec<Option<Answer>>>,
    whole: Vec<Option<Answer>>,
    released: Vec<f64>,
    finished: usize,
    unanswered_cancels: usize,
    wrong_after: usize,
    footprint: Option<u64>,
    restarts: usize,
    load: Option<f64>,
}

/// Long text from consecutive readings, starting at another one each time.
fn long_text(items: &[Item], at: usize) -> String {
    let mut text = String::new();
    let mut next = at * 37;
    while text.chars().count() < LONG && !items.is_empty() {
        text += &items[next % items.len()].reading;
        next += 1;
    }
    text.chars().take(LONG).collect()
}

fn round(side: &Side, items: &[Item], typed: &[&Item], plan: &Plan) -> Result<Round> {
    let runtime = Runtime::read(&side.runtime)?;
    let (mut worker, first, ready) = Worker::start(&runtime, side.ranked)?;
    let mut found = Round {
        first,
        ready,
        load: load(),
        ..Round::default()
    };
    // A worker that stopped answering is started again, as the app does.
    let again = |worker: &mut Worker, found: &mut Round| -> Result<()> {
        found.restarts += 1;
        *worker = Worker::start(&runtime, side.ranked)?.0;
        Ok(())
    };
    for item in typed {
        let chars: Vec<char> = item.reading.chars().collect();
        let mut prefixes = Vec::new();
        for end in 1..=chars.len() {
            let prefix: String = chars[..end].iter().collect();
            let answer = worker.ask(&prefix, PAGE, &[]);
            if answer.is_none() {
                again(&mut worker, &mut found)?;
            }
            prefixes.push(answer);
        }
        found.typed.push(prefixes);
    }
    for item in items {
        let answer = worker.ask(&item.reading, LISTED, &[]);
        if answer.is_none() {
            again(&mut worker, &mut found)?;
        }
        found.whole.push(answer);
    }
    for at in 0..plan.cancels {
        let text = long_text(items, at);
        let started = Instant::now();
        let Some(id) = worker.send(object! {"reading": text, "limit": 100usize}) else {
            again(&mut worker, &mut found)?;
            continue;
        };
        // At different moments, so that every stage is given up somewhere.
        thread::sleep(Duration::from_millis(5 + 15 * at as u64));
        let given_up = Instant::now();
        worker.lines.send(&object! {"cancel": id as i64});
        match worker.receive(started) {
            Some((answer, _)) if answer["cancelled"].as_bool() == Some(true) => {
                found.released.push(given_up.elapsed().as_secs_f64() * 1e3)
            }
            Some(_) => found.finished += 1,
            None => {
                found.unanswered_cancels += 1;
                again(&mut worker, &mut found)?;
                continue;
            }
        }
        // Searched again (a trace is never answered from what was kept): still the same.
        let item = &items[at % items.len()];
        let after = worker.ask(&item.reading, LISTED, &["trace"]);
        let before = found.whole[at % items.len()].as_ref();
        if after.as_ref().map(|a| &a.surfaces) != before.map(|b| &b.surfaces) {
            found.wrong_after += 1;
        }
    }
    found.footprint = worker.footprint();
    Ok(found)
}

/// The key presses of one typed text at which the first candidate changed: the new one
/// does not begin with the one before, or there is none any more.
fn first(answer: &Option<Answer>) -> Option<&String> {
    answer.as_ref().and_then(|a| a.surfaces.first())
}

fn changes(prefixes: &[Option<Answer>]) -> Vec<bool> {
    let mut found = Vec::new();
    for pair in prefixes.windows(2) {
        let Some(before) = first(&pair[0]) else {
            continue;
        };
        found.push(first(&pair[1]).is_none_or(|now| !now.starts_with(before.as_str())));
    }
    found
}

fn median(values: &mut [f64]) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    (!values.is_empty()).then(|| values[(values.len() - 1) / 2])
}

fn milliseconds(answers: &[&Option<Answer>]) -> Value {
    let spent: Vec<Option<f64>> = answers
        .iter()
        .map(|a| a.as_ref().map(|a| a.milliseconds))
        .collect();
    times(&spent)
}

/// What is the same in every round, from the first; and how many lists differ in another.
fn side_value(rounds: &[Round], items: &[Item], rights: &[HashSet<String>]) -> Value {
    let first = &rounds[0];
    let hits = |last: usize| -> Vec<bool> {
        first
            .whole
            .iter()
            .zip(rights)
            .map(|(answer, right)| {
                answer
                    .as_ref()
                    .is_some_and(|a| a.surfaces.iter().take(last).any(|s| right.contains(s)))
            })
            .collect()
    };
    let count = |flags: &[bool]| flags.iter().filter(|f| **f).count();
    let lists = |round: &Round| -> Vec<Option<Vec<String>>> {
        let typed = round.typed.iter().flatten();
        let all = typed.chain(&round.whole);
        all.map(|a| a.as_ref().map(|a| a.surfaces.clone()))
            .collect()
    };
    let own = lists(first);
    let unsteady = rounds[1..]
        .iter()
        .map(|round| {
            own.iter()
                .zip(lists(round))
                .filter(|(a, b)| **a != *b)
                .count()
        })
        .max()
        .unwrap_or(0);
    // Typing: the key presses, and where each text settled.
    let (mut presses, mut changed, mut settled, mut last_share) = (0, 0, 0, 0.0);
    for prefixes in &first.typed {
        let flags = changes(prefixes);
        presses += flags.len();
        changed += count(&flags);
        let last = flags.iter().rposition(|f| *f);
        settled += usize::from(flags.last() != Some(&true));
        let length = prefixes.len().max(1) as f64;
        last_share += last.map_or(0.0, |at| (at + 2) as f64 / length);
    }
    let texts = first.typed.len();
    // Over every round: who answered, and what no one would have waited for.
    let mut answered = Map::default();
    let (mut fallbacks, mut searched, mut late, mut failed, mut alone) =
        (0usize, 0usize, 0, 0usize, 0);
    let mut reasons = Map::default();
    for round in rounds {
        for answer in round.typed.iter().flatten().chain(&round.whole) {
            let Some(answer) = answer else {
                failed += 1;
                continue;
            };
            late += usize::from(answer.milliseconds > APP_PATIENCE);
            alone += usize::from(answer.alone.is_some());
            if let Some(engine) = &answer.engine {
                searched += 1;
                let known = answered.get(engine).and_then(Value::as_int).unwrap_or(0);
                answered.set(engine, known + 1);
            }
            if let Some(reason) = &answer.fallback {
                fallbacks += 1;
                let known = reasons.get(reason).and_then(Value::as_int).unwrap_or(0);
                reasons.set(reason, known + 1);
            }
        }
    }
    let each = |of: &dyn Fn(&Round) -> Option<f64>| -> Value {
        rounds.iter().map(|round| Value::from(of(round))).collect()
    };
    let middle = |of: &dyn Fn(&Round) -> Option<f64>| -> Value {
        let mut values: Vec<f64> = rounds.iter().filter_map(of).collect();
        median(&mut values).into()
    };
    let whole_times = |round: &Round| milliseconds(&round.whole.iter().collect::<Vec<_>>());
    let typed_times =
        |round: &Round| milliseconds(&round.typed.iter().flatten().collect::<Vec<_>>());
    let released =
        |round: &Round| times(&round.released.iter().map(|t| Some(*t)).collect::<Vec<_>>());
    let part = |value: Value, name: &str| value[name].as_f64();
    let sum = |of: &dyn Fn(&Round) -> usize| rounds.iter().map(of).sum::<usize>();
    let megabytes = |round: &Round| {
        round
            .footprint
            .map(|b| (b as f64 / 1048576.0 * 10.0).round() / 10.0)
    };
    object! {
        "whole": object! {
            "inputs": items.len(),
            "top1": count(&hits(1)), "recall@8": count(&hits(PAGE)), "listed": count(&hits(LISTED)),
            "empty": first.whole.iter().filter(|a| a.as_ref().is_some_and(|a| a.surfaces.is_empty())).count(),
            "milliseconds": rounds.iter().map(whole_times).collect::<Value>(),
            "p50": middle(&|r| part(whole_times(r), "p50")),
            "p95": middle(&|r| part(whole_times(r), "p95")),
        },
        "typing": object! {
            "texts": texts, "presses": presses, "changed": changed,
            "share": if presses == 0 { Value::Null } else { Value::from(changed as f64 / presses as f64) },
            "steadyAtEnd": settled,
            "lastChange": if texts == 0 { Value::Null } else { Value::from(last_share / texts as f64) },
            "p50": middle(&|r| part(typed_times(r), "p50")),
            "p95": middle(&|r| part(typed_times(r), "p95")),
        },
        "answers": object! {
            "searchedSaid": searched, "answeredBy": answered, "fallbacks": fallbacks,
            "fallbackReasons": reasons, "lateForTheApp": late, "unanswered": failed,
            "dictionaryAlone": alone, "restarts": sum(&|r| r.restarts),
            "listsDifferingInAnotherRound": unsteady,
        },
        "start": object! {
            "firstAnswer": each(&|r| Some(r.first)), "ranked": each(&|r| Some(r.ready)),
            "firstMedian": middle(&|r| Some(r.first)), "rankedMedian": middle(&|r| Some(r.ready)),
        },
        "giveUp": object! {
            "asked": sum(&|r| r.released.len() + r.finished + r.unanswered_cancels),
            "released": sum(&|r| r.released.len()), "finishedAnyway": sum(&|r| r.finished),
            "unanswered": sum(&|r| r.unanswered_cancels), "wrongAfter": sum(&|r| r.wrong_after),
            "p50": middle(&|r| part(released(r), "p50")), "p95": middle(&|r| part(released(r), "p95")),
            "max": middle(&|r| part(released(r), "max")),
        },
        "peakFootprintMB": each(&megabytes),
        "peakFootprintMedianMB": middle(&megabytes),
        "load": each(&|r| r.load),
    }
}

/// The same inputs as the first side, in pairs.
fn against(
    base: &Round,
    other: &Round,
    rights: &[HashSet<String>],
    items: &[Item],
    typed: &[&Item],
    rules: &Rules,
) -> Value {
    let hits = |round: &Round, last: usize| -> Vec<bool> {
        round
            .whole
            .iter()
            .zip(rights)
            .map(|(a, right)| {
                a.as_ref()
                    .is_some_and(|a| a.surfaces.iter().take(last).any(|s| right.contains(s)))
            })
            .collect()
    };
    let families: Vec<Option<&str>> = items.iter().map(|item| item.family.as_deref()).collect();
    let mut found = Value::map();
    for (name, last) in [("top1", 1), ("recall@8", PAGE), ("listed", LISTED)] {
        found.set(
            name,
            shares(&hits(base, last), &hits(other, last), &families, rules),
        );
    }
    // Key presses where both had a first candidate before; each text is one family.
    let (mut one, mut two, mut texts) = (Vec::new(), Vec::new(), Vec::new());
    for ((a, b), item) in base.typed.iter().zip(&other.typed).zip(typed) {
        for (pair_a, pair_b) in a.windows(2).zip(b.windows(2)) {
            let (Some(was_a), Some(was_b)) = (first(&pair_a[0]), first(&pair_b[0])) else {
                continue;
            };
            let moved =
                |now: Option<&String>, was: &str| now.is_none_or(|now| !now.starts_with(was));
            one.push(moved(first(&pair_a[1]), was_a));
            two.push(moved(first(&pair_b[1]), was_b));
            texts.push(Some(item.reading.as_str()));
        }
    }
    found.set("typing changed", shares(&one, &two, &texts, rules));
    let lists = |round: &Round| -> Vec<Option<Vec<String>>> {
        round
            .whole
            .iter()
            .map(|a| a.as_ref().map(|a| a.surfaces.clone()))
            .collect()
    };
    let differ = lists(base)
        .iter()
        .zip(lists(other))
        .filter(|(a, b)| **a != *b)
        .count();
    found.set("listsDiffering", differ);
    found
}

/// All sides, the rounds interleaved. `say` tells whoever waits.
pub fn measure(
    sides: &[Side],
    items: &[Item],
    rows: &[Variant],
    plan: &Plan,
    rules: &Rules,
    say: super::Say,
) -> Result<Value> {
    if sides.is_empty() || items.is_empty() || plan.rounds == 0 || plan.every == 0 {
        return Err(Error::Usage("nothing to measure".into()));
    }
    let approved = having(rows, &["approved"]);
    let rights: Vec<HashSet<String>> = items
        .iter()
        .map(|item| spellings(&item.surface, &approved))
        .collect();
    let typed: Vec<&Item> = items.iter().step_by(plan.every).collect();
    let mut rounds: Vec<Vec<Round>> = sides.iter().map(|_| Vec::new()).collect();
    for number in 0..plan.rounds {
        for turn in 0..sides.len() {
            let at = (turn + number) % sides.len();
            let side = &sides[at];
            say(&format!(
                "behaviour round {} of {}: {}",
                number + 1,
                plan.rounds,
                side.name
            ));
            let named = |e: Error| Error::Unusable(format!("{}: {e}", side.name));
            rounds[at].push(round(side, items, &typed, plan).map_err(named)?);
        }
    }
    let mut found = Map::default();
    for (side, own) in sides.iter().zip(&rounds) {
        found.set(&side.name, side_value(own, items, &rights));
    }
    let mut pairs = Map::default();
    for (side, own) in sides.iter().zip(&rounds).skip(1) {
        let value = against(&rounds[0][0], &own[0], &rights, items, &typed, rules);
        pairs.set(&side.name, value);
    }
    let names: Vec<Value> = sides.iter().map(|s| Value::from(s.name.as_str())).collect();
    Ok(object! {
        "set": "development", "sentences": items.len(), "typed": typed.len(),
        "plan": object! {"rounds": plan.rounds, "every": plan.every, "cancels": plan.cancels, "appPatienceMs": APP_PATIENCE},
        "sides": names, "measured": found, "against": pairs,
        "baseline": sides[0].name.as_str(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(first: &str) -> Option<Answer> {
        Some(Answer {
            surfaces: vec![first.to_owned()],
            ..Answer::default()
        })
    }

    #[test]
    fn a_first_candidate_changes_when_the_new_one_does_not_go_on_from_it() {
        let typed = [
            answer("木"),
            answer("きょ"),
            answer("今日"),
            answer("今日は"),
            None,
            answer("京"),
        ];
        assert_eq!(changes(&typed), [true, true, false, true]);
        assert_eq!(changes(&[None, answer("a")]), Vec::<bool>::new());
    }

    #[test]
    fn long_text_is_as_long_as_the_longest_that_is_given_up() {
        let item = |reading: &str| Item {
            reading: reading.into(),
            surface: reading.into(),
            family: None,
            category: None,
        };
        let items = [item("あいう"), item("えお")];
        let text = long_text(&items, 1);
        assert_eq!(text.chars().count(), LONG);
        assert!(text.starts_with("えおあいう"));
    }

    #[test]
    fn the_middle_of_the_rounds_is_one_that_was_measured() {
        assert_eq!(median(&mut [3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&mut [4.0, 1.0]), Some(1.0));
        assert_eq!(median(&mut []), None);
    }
}
