//! Where, and why, the spelling wanted for a made-up reading is lost, stage by stage;
//! and how the first candidate shown instead is made. For one reading, or for a set of
//! them with the causes counted. Keeps nothing.
//!
//! The stages, in order:
//!
//! - lattice: whether the words of the dictionary, and the reading itself, can make it
//! - search: whether the search keeps it among what it ranks; if not, whether the beam
//!   lost it, a rule of the search took it away, or it scores worse than what is kept.
//!   The search is run once more, held to the spelling, to tell these apart
//! - features, neural, orthography, consensus, validity, worker: the steps of
//!   `worker.py`, run one by one by `stages.py` with its own functions
//! - app: what the app shows, from the probe
//!
//! The worker in Rust does not show its steps one by one. Between the features and its
//! answer nothing is told apart then, and that is called the ranking.
//!
//! A search that ran out of time or room says so, and nothing is said of where the
//! spelling was lost there. A step that cannot be seen is not guessed: when the steps do
//! not add up to what the worker answers, the ranking is not split.
use crate::{
    candidate::normalized_reading,
    child::{Lines, Silence},
    error::{refused, unusable, Error, Result},
    object,
    probe::{Answers, Probe, Setting, Typed},
    runtime::{Runtime, Worker},
    sentences::{self, count, having, most, surfaces, Variant},
    store::fault,
    value::{Map, Value},
};
use std::{
    collections::HashSet,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};
use unicode_normalization::UnicodeNormalization;

const STAGES: [&str; 9] = [
    "lattice",
    "search",
    "features",
    "neural",
    "orthography",
    "consensus",
    "validity",
    "worker",
    "app",
];
/// The ranker's weights are the search's features, then the neural cost.
const NAMES: [&str; 10] = [
    "lexical",
    "connection",
    "spelling",
    "characters",
    "words",
    "tokens",
    "kanji",
    "unknownKana",
    "content",
    "neural",
];
const LIMITS: [&str; 6] = [
    "beam",
    "heldBeam",
    "pool",
    "nodes",
    "budgetMilliseconds",
    "neural",
];
/// Milliseconds for the search of one reading; also the most.
pub const BUDGET: i64 = 20000;
const PATIENCE: f64 = 120.0;
const STAGES_SCRIPT: &str = "Tools/IMEQuality/ime_quality/stages.py";

/// Where it was lost, for people.
fn place(name: &str) -> &'static str {
    match name {
        "shown" => "shown first",
        "lattice" => "not made of the words of the dictionary, nor of the reading itself",
        "unknown" => "not known: the search ran out of time or room",
        "search-rule" => "taken away by a rule of the search",
        "beam" => "lost by the beam: it scores better than what the search kept",
        "search-score" => "scores worse than all that the search keeps",
        "features" => "ranked below by the features and weights",
        "neural" => "moved down by the neural cost",
        "orthography" => "moved down by the orthography",
        "consensus" => "moved down by the consensus",
        "validity" => "moved down by the validity check",
        "worker" => "moved down by names, symbols or emoji",
        "ranking" => "ranked below; the steps cannot be told apart, so not split",
        "app" => "taken away or moved down by the app",
        _ => "",
    }
}

/// Why, for people.
fn reason(name: &str) -> &'static str {
    match name {
        "none" => "nothing is wrong",
        "missing-entry" => "an unknown word: the dictionary has no such word",
        "reading-mismatch" => "the words are known, but with other readings",
        "homophone-limit" => "only with more homophones than the search takes",
        "fragment-composition" => "made of fragments: a piece of katakana and a single kanji",
        "segmentation-connection" => "cut in other places; the connections cost it",
        "homophone-context" => "the same cuts, other words: homophones that the context does not tell apart",
        "spelling-variant" => "another way of writing the same: kana for kanji, or one proposed in Data/orthographic-variants.tsv",
        "score" => "scores worse, though cut otherwise",
        "beam" => "a search error: the beam",
        "search-rule" => "a rule of the search",
        "display-policy" => "what the app shows, and how many",
        "limit-reached" => "not known: a limit was reached",
        _ => "",
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn is(value: &Value) -> bool {
    value.as_bool() == Some(true)
}

fn nfc(text: &str) -> String {
    text.nfc().collect()
}

fn is_kanji(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}' | '々')
}

fn is_katakana(c: char) -> bool {
    matches!(c, 'ァ'..='ヺ' | 'ー')
}

fn katakana(text: &str) -> String {
    let changed = |c: char| match c {
        'ぁ'..='ゖ' => char::from_u32(c as u32 + 96).unwrap_or(c),
        _ => c,
    };
    text.chars().map(changed).collect()
}

/// A path that has something in it.
fn pieces(path: &Value) -> Option<&[Value]> {
    path.as_list().filter(|path| !path.is_empty())
}

fn spelled(path: &[Value]) -> String {
    path.iter().map(|piece| text(&piece["surface"])).collect()
}

/// What a path is made of, as in the analysis of #77.
fn shape(path: &Value) -> Option<&'static str> {
    let path = pieces(path)?;
    let surface = |at: usize| path.get(at).map_or("", |piece| text(&piece["surface"]));
    for (at, piece) in path.iter().enumerate() {
        // Katakana cut off a borrowed word of the dictionary, next to a kanji: デー多, サー馬ー.
        let around = [at.checked_sub(1).map_or("", surface), surface(at + 1)];
        if !text(&piece["joins"]).is_empty() && around.concat().contains(is_kanji) {
            return Some("fragment");
        }
    }
    let known = |piece: &Value| ["dictionary", "number"].contains(&text(&piece["origin"]));
    if !path.iter().all(known) {
        return Some("not-dictionary");
    }
    if path.len() == 1 {
        return Some("one-word");
    }
    let single = |piece: &&Value| {
        let mut letters = text(&piece["surface"]).chars();
        letters.next().is_some_and(is_kanji) && letters.next().is_none()
    };
    if path.iter().filter(single).count() * 2 >= path.len() {
        return Some("single-kanji");
    }
    Some("dictionary-words")
}

/// What costs the wanted spelling more than the other, most first.
fn difference<'a>(wanted: &'a Value, other: &Value) -> Vec<(&'a str, f64)> {
    if other.pairs().len() == 0 {
        return Vec::new();
    }
    let number = |value: &Value| value.as_f64().unwrap_or_default();
    let pairs = wanted.pairs();
    let mut found: Vec<(&str, f64)> = pairs
        .map(|(name, value)| (name.as_str(), number(value) - number(&other[name.as_str()])))
        .collect();
    found.sort_by(|one, other| other.1.total_cmp(&one.1));
    found
}

// Asking ---------------------------------------------------------------------

/// The engine's stages, and the app if wanted.
pub trait Stages {
    fn stages(&mut self, reading: &str, expect: &str, budget: i64) -> Result<Value>;
    /// Null without the app.
    fn app(&mut self, reading: &str, number: usize) -> Result<Value>;
}

enum Steps {
    /// `stages.py`, run by the Python of the engine.
    Python(Lines),
    /// The search with a trace, and the worker.
    Rust(Box<Runtime>, Lines, Lines),
}

/// For any number of readings.
pub struct Session {
    steps: Steps,
    probe: Option<Probe>,
}

fn next(lines: &mut Lines, what: &str) -> Result<Value> {
    let line = lines.answer(PATIENCE).map_err(|silence| {
        Error::Unusable(match silence {
            Silence::Late => format!("{what} did not answer in time"),
            Silence::Ended => format!("{what} ended"),
        })
    })?;
    Value::parse(&line).map_err(|e| Error::Unusable(format!("{what} answered no JSON: {e}")))
}

impl Session {
    pub fn start(root: &Path, engine: &Path, app: bool) -> Result<Self> {
        let runtime = Runtime::read(engine)?;
        let start = |command: &mut Command| {
            command.env_clear().env("PATH", "/usr/bin:/bin");
            Lines::start(command)
                .map_err(|e| Error::Unusable(format!("the stages did not start: {e}")))
        };
        let steps = match &runtime.worker {
            Worker::Python { script } => {
                let mut command = Command::new(&runtime.executable);
                command.arg(root.join(STAGES_SCRIPT));
                command.arg("--worker-script").arg(script);
                command.arg("--worker").arg(&runtime.search);
                command.arg("--configuration").arg(&runtime.configuration);
                let mut lines = start(&mut command)?;
                next(&mut lines, "the stages")?;
                Steps::Python(lines)
            }
            Worker::Rust => {
                runtime.check()?;
                let mut command = Command::new(&runtime.search);
                command.args(runtime.search_arguments()?).arg("--trace");
                let search = start(&mut command)?;
                let worker = runtime.worker()?;
                Steps::Rust(Box::new(runtime), search, worker)
            }
        };
        let setting = Setting {
            timeout: PATIENCE,
            engine: Some(engine),
            ..Setting::default()
        };
        let probe = app.then(|| Probe::start(root, setting)).transpose()?;
        Ok(Self { steps, probe })
    }
}

impl Stages for Session {
    fn stages(&mut self, reading: &str, expect: &str, budget: i64) -> Result<Value> {
        match &mut self.steps {
            Steps::Python(lines) => {
                lines.send(&object! {"reading": reading, "expect": expect, "budget": budget});
                next(lines, "the stages")
            }
            Steps::Rust(runtime, search, worker) => {
                let mut explain = |surface: &str| {
                    search.send(&object! {"reading": reading, "limit": 100usize, "explain": surface, "budget": budget});
                    next(search, "the search")
                };
                let payload = explain(expect)?;
                if let Some(error) = fault(&payload) {
                    return Ok(object! {"error": error});
                }
                // While the model is still being opened, the worker answers without it.
                let until = Instant::now() + Duration::from_secs_f64(PATIENCE);
                let answer = loop {
                    worker.send(&object! {"reading": reading, "limit": 100usize, "trace": true});
                    let answer = next(worker, "the worker")?;
                    if text(&answer["ranking"]) != "opening" || Instant::now() > until {
                        break answer;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                };
                if let Some(why) = answer["ranking"].as_str() {
                    return Ok(
                        object! {"error": format!("the worker answered from the dictionary alone: {why}")},
                    );
                }
                let mut found = steps(&runtime.profile, reading, expect, &payload, &answer);
                let first = text(answer["surfaces"].items().next().unwrap_or(&Value::Null));
                let explained = &payload["explanation"]["first"]["surface"];
                let known = [expect, text(explained), ""].contains(&first);
                if !known && text(&found["origins"][first]) == "search" {
                    // How the first that is shown is made, when the search did not put it first.
                    let other = explain(first)?;
                    found.set("shownFirst", &other["explanation"]["reference"]);
                }
                Ok(found)
            }
        }
    }

    fn app(&mut self, reading: &str, number: usize) -> Result<Value> {
        let Some(probe) = &mut self.probe else {
            return Ok(Value::Null);
        };
        let modes = ["diagnostic", "conversion"];
        let answer = probe.ask(&format!("d{number}"), Typed::Reading(reading), &modes, 100)?;
        let list = |mode: &str, stage: &str| {
            let own = |o: &&Value| text(&o["mode"]) == mode && text(&o["stage"]) == stage;
            let mut fine = answer["observations"]
                .items()
                .filter(|o| fault(o).is_none());
            fine.rfind(own)
        };
        let shown = list("conversion", "presented");
        let candidates = shown.map(|shown| shown["candidates"].items());
        let origins = candidates.unwrap_or_default();
        let origins = origins.map(|c| (text(&c["surface"]).to_owned(), c["origin"].clone()));
        Ok(object! {
            "shown": shown.and_then(surfaces),
            "origins": origins.collect::<Map>(),
            "ranked": list("diagnostic", "ranked").and_then(surfaces),
        })
    }
}

/// What `stages.py` says of `worker.py`, as far as the search and the answer of the
/// worker in Rust show it: the order by the features and weights alone, and the answer.
fn steps(profile: &Value, reading: &str, expect: &str, payload: &Value, answer: &Value) -> Value {
    let alternatives = payload["alternatives"].as_list().unwrap_or_default();
    let kana = normalized_reading(reading);
    let kana = kana.chars().filter(|c| ('ぁ'..='ヿ').contains(c)).count() as i64;
    let long = kana > profile["short_length"].as_int().unwrap_or_default();
    let weights = &profile[if long {
        "long_weights"
    } else {
        "short_weights"
    }];
    let weighed = |features: &Value| -> Vec<(String, f64)> {
        let pairs = features.items().zip(weights.items());
        let costs = pairs.map(|(one, other)| {
            one.as_f64().unwrap_or_default() * other.as_f64().unwrap_or_default()
        });
        let names = NAMES.iter().take(NAMES.len() - 1);
        names.map(|name| (*name).to_owned()).zip(costs).collect()
    };
    let score = |features: &Value| weighed(features).iter().map(|(_, cost)| cost).sum::<f64>();
    let unique = |list: Vec<&Value>, most: usize| -> Vec<String> {
        let mut seen = HashSet::new();
        let surfaces = list.into_iter().map(|a| nfc(text(&a["surface"])));
        surfaces
            .filter(|s| seen.insert(s.clone()))
            .take(most)
            .collect()
    };
    let mut ranked: Vec<(f64, &Value)> = alternatives
        .iter()
        .map(|a| (score(&a["features"]), a))
        .collect();
    ranked.sort_by(|one, other| {
        let names = || text(&one.1["surface"]).cmp(text(&other.1["surface"]));
        one.0.total_cmp(&other.0).then_with(names)
    });
    let features = unique(ranked.iter().map(|(_, a)| *a).collect(), 100);
    let listed: Vec<&str> = answer["surfaces"].items().map(text).collect();
    // Only what the features say: the neural cost is not told.
    let mut ranker = Value::map();
    let wanted = [Some(expect), listed.first().copied()];
    let wanted = wanted.into_iter().flatten();
    for surface in wanted.chain(features.first().map(String::as_str)) {
        let found = ranked
            .iter()
            .find(|(_, a)| nfc(text(&a["surface"])) == surface);
        let reference = &payload["explanation"]["reference"];
        let (costs, not_found) = match found {
            Some((_, a)) => (weighed(&a["features"]), false),
            None if surface == expect && is(&reference["reached"]) => {
                (weighed(&reference["features"]), true)
            }
            None => continue,
        };
        let mut one = object! {
            "score": costs.iter().map(|(_, cost)| cost).sum::<f64>(),
            "contributions": costs.into_iter().collect::<Map>(),
        };
        if not_found {
            one.set("notFound", true);
        }
        ranker.set(surface, one);
    }
    let origins = answer["surfaces"].items().map(|s| text(s).to_owned());
    let origins = origins.zip(answer["origins"].items().cloned());
    let mut stages = Value::map();
    if !alternatives.is_empty() {
        stages = object! {
            "search": unique(alternatives.iter().collect(), usize::MAX),
            "features": features,
            "worker": listed,
        };
    }
    object! {
        "search": &payload["explanation"],
        "weights": weights,
        "weightsFor": if long { "long" } else { "short" },
        "names": NAMES.to_vec(),
        "limits": object! {"neural": &profile["neural_limit"]},
        "stages": stages,
        "origins": origins.collect::<Map>(),
        "ranker": ranker,
    }
}

// Judging --------------------------------------------------------------------

struct Ways {
    /// The approved ways of writing it.
    right: HashSet<String>,
    /// The proposed ones also.
    variants: HashSet<String>,
}

/// Why one path is behind another.
fn because(
    ways: &Ways,
    competitor: Option<&str>,
    costs: (&Value, &Value),
    paths: (&Value, &Value),
) -> &'static str {
    if competitor.is_some_and(|surface| ways.variants.contains(surface)) {
        return "spelling-variant";
    }
    if shape(paths.1) == Some("fragment") {
        return "fragment-composition";
    }
    let (path, other) = (pieces(paths.0), pieces(paths.1));
    // Katakana that the dictionary does not have, made of the reading as it is.
    let unknown = |piece: &Value| {
        let kana = ["kana-run", "kana"].contains(&text(&piece["origin"]));
        kana && text(&piece["surface"]).chars().all(is_katakana)
    };
    if path.is_some_and(|path| path.iter().any(unknown)) {
        return "missing-entry";
    }
    if let (Some(path), Some(other)) = (path, other) {
        let span = |piece: &Value| (piece["start"].as_int(), piece["end"].as_int());
        if path.iter().map(span).eq(other.iter().map(span)) {
            let pairs = path.iter().zip(other);
            let differ: Vec<(&Value, &Value)> = pairs
                .filter(|(one, other)| one["surface"] != other["surface"])
                .collect();
            // The same words, one side written as they are read: kana for kanji.
            let as_read = |piece: &Value| {
                let (surface, reading) = (nfc(text(&piece["surface"])), text(&piece["reading"]));
                surface == reading || surface == katakana(reading)
            };
            let kana = !differ.is_empty()
                && (differ.iter().all(|(one, _)| as_read(one))
                    || differ.iter().all(|(_, other)| as_read(other)));
            return if kana {
                "spelling-variant"
            } else {
                "homophone-context"
            };
        }
    }
    match difference(costs.0, costs.1).first() {
        Some(("connection" | "tokens", more)) if *more > 0.0 => "segmentation-connection",
        _ => "score",
    }
}

/// Where it was lost, and why. Nothing is said that the stages did not show.
fn classify(found: &Value, rows: &[Variant]) -> Value {
    let expect = text(&found["expect"]);
    let ways = Ways {
        right: sentences::spellings(expect, &having(rows, &["approved"])),
        variants: sentences::spellings(expect, &having(rows, &["approved", "proposed"])),
    };
    let (search, lists, app) = (&found["search"], &found["stages"], &found["app"]);
    let shown = app["shown"].as_list();
    let rank = |list: &[Value]| {
        let mut items = list.iter();
        let at = items.position(|word| ways.right.contains(text(word)))?;
        Some(at + 1)
    };
    let listed = |name: &str| lists[name].as_list();
    let mut ranks: Vec<(&str, Option<usize>)> = STAGES
        .into_iter()
        .filter_map(|name| Some((name, rank(lists.get(name)?.as_list().unwrap_or_default()))))
        .collect();
    if let Some(shown) = shown {
        ranks.push(("app", rank(shown)));
    }
    let of = |name: &str| {
        let own = ranks.iter().find(|(other, _)| *other == name);
        own.and_then(|(_, rank)| *rank)
    };
    let last = shown.or(listed("worker")).unwrap_or_default();
    let first = last.first().and_then(Value::as_str);
    // Whether the steps run one by one are what the worker answers.
    let reproduced = app["ranked"].as_list().is_none_or(|ranked| {
        let answered = listed("worker").unwrap_or_default();
        answered[..ranked.len().min(answered.len())] == *ranked
    });
    let named = ranks
        .iter()
        .map(|(name, rank)| ((*name).to_owned(), Value::from(*rank)));
    let mut result = object! {
        "ranks": named.collect::<Map>(), "first": first, "reproduced": reproduced,
    };
    let mut lost = |stage: &str, cause: &str, more: Option<(&str, Value)>| {
        result.set("stage", stage);
        result.set("cause", cause);
        if let Some((name, value)) = more {
            result.set(name, value);
        }
        result.clone()
    };
    if first.is_some_and(|first| ways.right.contains(first)) {
        return lost("shown", "none", None);
    }
    if first.is_some_and(|first| ways.variants.contains(first)) {
        let below = STAGES
            .into_iter()
            .find(|name| of(name).is_some_and(|rank| rank != 1));
        let stage = if of("worker") == Some(1) {
            "app"
        } else {
            below.unwrap_or("search")
        };
        return lost(stage, "spelling-variant", None);
    }
    if !text(&search["stopped"]).is_empty() {
        let limit = search["stopped"].clone();
        return lost("unknown", "limit-reached", Some(("limit", limit)));
    }
    let (reference, pool) = (&search["reference"], &search["pool"]);
    if of("search").is_none() {
        if !is(&search["madeWithEveryHomophone"]) {
            let read = search["readingsOfSurface"].items().len() > 0;
            let cause = if read {
                "reading-mismatch"
            } else {
                "missing-entry"
            };
            return lost("lattice", cause, None);
        }
        if !is(&search["made"]) {
            return lost("lattice", "homophone-limit", None);
        }
        match reference["reached"].as_bool() {
            None => {
                let limit = reference["limit"].clone();
                return lost("unknown", "limit-reached", Some(("limit", limit)));
            }
            Some(false) => {
                let rule = "the search cannot spell it".into();
                return lost("search-rule", "search-rule", Some(("rule", rule)));
            }
            Some(true) => {}
        }
        if is(&pool["ended"]) && !is(&pool["keptByLoneKatakana"]) {
            let rule = if is(&pool["keptByWholeWords"]) {
                "lone katakana"
            } else {
                "whole borrowed words"
            };
            let cause = if shape(&reference["path"]) == Some("fragment") {
                "fragment-composition"
            } else {
                "search-rule"
            };
            return lost("search-rule", cause, Some(("rule", rule.into())));
        }
        let cutoff = pool["cutoff"].as_f64().filter(|cutoff| *cutoff != 0.0);
        let score = reference["score"].as_f64().unwrap_or(f64::INFINITY);
        if score < cutoff.unwrap_or(f64::INFINITY) || !is(&pool["full"]) {
            return lost("beam", "beam", None);
        }
        let other = &search["first"];
        let cause = because(
            &ways,
            other["surface"].as_str(),
            (&reference["contributions"], &other["contributions"]),
            (&reference["path"], &other["path"]),
        );
        return lost("search-score", cause, None);
    }
    if of("worker") == Some(1) && shown.is_some() {
        return lost("app", "display-policy", None);
    }
    let order: Vec<(&str, Option<usize>)> = ranks
        .iter()
        .filter(|(name, _)| !["lattice", "search"].contains(name))
        .copied()
        .collect();
    let mut moved = None;
    for pair in order.windows(2) {
        if pair[0].1 == Some(1) && pair[1].1 != Some(1) {
            moved = Some(pair[1].0);
        }
    }
    let mut stage = moved.unwrap_or_else(|| {
        let below = order.iter().find(|(_, rank)| *rank != Some(1));
        match of("features") {
            Some(1) => below.map_or("features", |(name, _)| name),
            _ => "features",
        }
    });
    let split = lists.get("neural").is_some();
    let told = ["features", "app"].contains(&stage) || (reproduced && split);
    if !told {
        stage = "ranking";
    }
    // What stands first where it was lost.
    let list = listed(stage).filter(|list| !list.is_empty());
    let competitor = list.unwrap_or(last).first().and_then(Value::as_str);
    let held = |surface: &str| {
        [&search["reference"], &search["first"], &found["shownFirst"]]
            .into_iter()
            .map(|item| &item["path"])
            .find(|path| pieces(path).is_some_and(|path| spelled(path) == surface))
    };
    let ranker = &found["ranker"];
    let mut known: Vec<&String> = ways.right.iter().collect();
    known.sort_unstable();
    let known = known.into_iter().find(|s| ranker.get(s).is_some());
    let wanted = known.map_or(expect, String::as_str);
    let nothing = Value::Null;
    let costs = |surface: &str| {
        // Without the neural cost, no feature can be blamed for what came after them.
        let whole = split || stage != "ranking";
        whole.then(|| &ranker[surface]["contributions"])
    };
    let cause = because(
        &ways,
        competitor,
        (
            costs(wanted).unwrap_or(&nothing),
            competitor.and_then(costs).unwrap_or(&nothing),
        ),
        (
            held(wanted).unwrap_or(&reference["path"]),
            competitor.and_then(held).unwrap_or(&nothing),
        ),
    );
    lost(stage, cause, Some(("against", competitor.into())))
}

pub fn diagnose(
    session: &mut dyn Stages,
    reading: &str,
    expect: &str,
    number: usize,
    budget: i64,
    rows: &[Variant],
) -> Result<Value> {
    let expect = nfc(expect.trim());
    let whole = !reading.trim().is_empty()
        && !expect.is_empty()
        && reading.chars().count() <= 256
        && expect.chars().count() <= 512
        && !reading.contains('\0')
        && !expect.contains('\0');
    if !whole {
        return refused("give a made-up reading and the spelling that is wanted for it");
    }
    if !(100..=BUDGET).contains(&budget) {
        return refused(format!("the time budget is between 100 and {BUDGET} ms"));
    }
    let staged = session.stages(reading, &expect, budget)?;
    let mut found = object! {"reading": reading, "expect": expect};
    if let Some(error) = fault(&staged) {
        found.set("error", error);
        return Ok(found);
    }
    if staged["search"].as_map().is_none() {
        return unusable("the search does not explain; build it again");
    }
    found.merge(&staged);
    found.set("app", session.app(reading, number)?);
    let diagnosis = classify(&found, rows);
    let first = diagnosis["first"].as_str().map(str::to_owned);
    let shown = text(&diagnosis["stage"]) == "shown";
    found.set("diagnosis", diagnosis);
    if let Some(first) = first.filter(|_| !shown) {
        let path = [&found["shownFirst"], &found["search"]["first"]]
            .into_iter()
            .map(|item| &item["path"])
            .find(|path| pieces(path).is_some_and(|path| spelled(path) == first));
        let path = path.cloned().unwrap_or(Value::Null);
        let origins = [&found["app"]["origins"], &found["origins"]];
        let origin = origins
            .into_iter()
            .filter_map(|origins| origins[first.as_str()].as_str())
            .find(|origin| !origin.is_empty());
        let wrong = object! {
            "surface": &first, "origin": origin, "shape": shape(&path), "path": path,
            "ranker": &found["ranker"][first.as_str()],
        };
        found.set("wrong", wrong);
    }
    let mut limits = found["search"]["limits"].clone();
    if limits.as_map().is_none() {
        limits = Value::map();
    }
    limits.merge(&staged["limits"]);
    found.set("limits", limits);
    Ok(found)
}

// Words ----------------------------------------------------------------------

fn piece(piece: &Value) -> String {
    let mut extra = vec![text(&piece["reading"]), text(&piece["origin"])];
    extra.extend(piece["pos"].as_str().filter(|pos| !pos.is_empty()));
    format!("{} ({})", text(&piece["surface"]), extra.join(", "))
}

fn joined(path: &[Value], words: impl Fn(&Value) -> String) -> String {
    path.iter().map(words).collect::<Vec<_>>().join(" | ")
}

fn limits(value: &Value) -> String {
    let known = LIMITS.iter().filter(|name| !value[**name].is_null());
    let known: Vec<String> = known
        .map(|name| format!("{name} {}", value[*name].line()))
        .collect();
    known.join(", ")
}

pub fn describe(found: &Value) -> String {
    let (reading, expect) = (text(&found["reading"]), text(&found["expect"]));
    let mut lines = vec![format!("{reading} → {expect}")];
    if let Some(error) = fault(found) {
        lines.push(format!("  failed: {error}"));
        return lines.join("\n");
    }
    let (d, search) = (&found["diagnosis"], &found["search"]);
    let (stage, cause) = (text(&d["stage"]), text(&d["cause"]));
    lines.push(format!("  lost at: {stage}: {}", place(stage)));
    let rule = d["rule"].as_str().map(|rule| format!(" ({rule})"));
    lines.push(format!(
        "  cause:   {cause}: {}{}",
        reason(cause),
        rule.unwrap_or_default()
    ));
    let (reference, pool) = (&search["reference"], &search["pool"]);
    if let Some(path) = pieces(&reference["path"]) {
        lines.push(format!("  path:    {}", joined(path, piece)));
    } else if let Some(made) = pieces(&search["pieces"]) {
        let words = |p: &Value| format!("{} ({})", text(&p["surface"]), text(&p["reading"]));
        lines.push(format!("  made of: {}", joined(made, words)));
    }
    if pool.pairs().len() > 0 {
        let size = pool["size"].line();
        let kept = match pool["index"].as_int().filter(|index| *index != 0) {
            Some(index) => format!("{index}. of {size}"),
            None => format!("not among {size}"),
        };
        let costs = reference["score"].as_f64().zip(pool["cutoff"].as_f64());
        let costs = costs.map(|(score, cutoff)| {
            format!("; held to it, it costs {score:.1}, the last kept {cutoff:.1}")
        });
        lines.push(format!("  search:  {kept}{}", costs.unwrap_or_default()));
    }
    let ranks = d["ranks"].pairs().map(|(name, rank)| {
        let rank = rank.as_int().map_or("-".into(), |rank| rank.to_string());
        format!("{name} {rank}")
    });
    let ranks = ranks.collect::<Vec<_>>().join(", ");
    let differ = if is(&d["reproduced"]) {
        ""
    } else {
        " (steps differ from the worker)"
    };
    lines.push(format!("  ranks:   {ranks}{differ}"));
    let wrong = &found["wrong"];
    if wrong.as_map().is_some() {
        let path = pieces(&wrong["path"]).map(|path| joined(path, piece));
        let shape = wrong["shape"].as_str().map(|shape| format!("; {shape}"));
        lines.push(format!(
            "  first:   {} [{}] {}{}",
            text(&wrong["surface"]),
            wrong["origin"].as_str().unwrap_or("None"),
            path.unwrap_or("not from the search".into()),
            shape.unwrap_or_default()
        ));
        let (mine, other) = (&found["ranker"][expect], &wrong["ranker"]);
        if let (Some(score), Some(against)) = (mine["score"].as_f64(), other["score"].as_f64()) {
            let worse = difference(&mine["contributions"], &other["contributions"]);
            let worse: Vec<String> = worse
                .iter()
                .filter(|(_, more)| *more > 0.05)
                .take(3)
                .map(|(name, more)| format!("{name} +{more:.1}"))
                .collect();
            let worse = worse.join(", ");
            lines.push(format!(
                "  costs:   {score:.1} against {against:.1}; more for {worse}"
            ));
        }
    }
    lines.push(format!("  limits:  {}", limits(&found["limits"])));
    lines.join("\n")
}

// Many -----------------------------------------------------------------------

/// Each reading diagnosed, and the places and causes counted.
pub fn batch(
    session: &mut dyn Stages,
    items: &[(String, String)],
    budget: i64,
    rows: &[Variant],
    mut progress: impl FnMut(usize, usize),
) -> Result<Value> {
    let [mut stages, mut causes, mut shapes, mut origins] = [const { Vec::new() }; 4];
    let (mut failed, mut unlike, mut limits) = (0usize, 0usize, Value::map());
    let mut results = Vec::new();
    for (number, (reading, expect)) in items.iter().enumerate() {
        let found = diagnose(session, reading, expect, number, budget, rows)?;
        let mut one = object! {"reading": reading, "expect": expect};
        limits = match &found["limits"] {
            Value::Null => Value::map(),
            known => known.clone(),
        };
        if let Some(error) = fault(&found) {
            failed += 1;
            one.set("error", error);
            results.push(one);
            continue;
        }
        let (d, wrong) = (&found["diagnosis"], &found["wrong"]);
        count(&mut stages, text(&d["stage"]));
        count(&mut causes, text(&d["cause"]));
        for name in ["stage", "cause", "first", "ranks", "reproduced"] {
            one.set(name, &d[name]);
        }
        unlike += usize::from(!is(&d["reproduced"]));
        if !d["rule"].is_null() {
            one.set("rule", &d["rule"]);
        }
        if wrong.as_map().is_some() {
            let shape = wrong["shape"].as_str();
            count(&mut shapes, shape.unwrap_or("not-from-the-search"));
            count(&mut origins, wrong["origin"].as_str().unwrap_or("unknown"));
            one.set("shape", shape);
        }
        results.push(one);
        progress(number + 1, items.len());
    }
    Ok(object! {
        "count": items.len(),
        "failed": failed,
        "stages": most(stages),
        "causes": most(causes),
        "wrongShapes": most(shapes),
        "wrongOrigins": most(origins),
        "limits": limits,
        "notReproduced": unlike,
        "results": results,
    })
}

pub fn describe_batch(result: &Value, show: usize) -> String {
    let mut lines = vec![
        format!(
            "{} readings; {} failed; steps differ from the worker for {}",
            result["count"].line(),
            result["failed"].line(),
            result["notReproduced"].line()
        ),
        "lost at:".into(),
    ];
    for (stage, count) in result["stages"].pairs() {
        lines.push(format!("  {:>5}  {stage:13}{}", count.line(), place(stage)));
    }
    lines.push("cause:".into());
    for (cause, count) in result["causes"].pairs() {
        let own = |r: &&Value| text(&r["cause"]) == cause && text(&r["stage"]) != "shown";
        let examples: Vec<String> = result["results"]
            .items()
            .filter(own)
            .take(show)
            .map(|r| {
                let first = r["first"].as_str().unwrap_or("None");
                format!("{} → {first}", text(&r["reading"]))
            })
            .collect();
        let examples = examples.join("; ");
        lines.push(format!("  {:>5}  {cause:24}{examples}", count.line()));
    }
    let shapes = result["wrongShapes"].pairs();
    if shapes.len() > 0 {
        let shapes: Vec<String> = shapes
            .map(|(name, count)| format!("{name} {}", count.line()))
            .collect();
        lines.push(format!("first shown, when wrong: {}", shapes.join(", ")));
    }
    lines.push(format!("limits: {}", limits(&result["limits"])));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sentences::tests::row;

    fn rows() -> [Variant; 2] {
        [
            row("variant-001", "下さい", "ください", false, "proposed"),
            row("variant-002", "分かる", "わかる", false, "approved"),
        ]
    }

    fn of(reading: &str, surface: &str, start: usize, end: usize, origin: &str) -> Value {
        object! {"reading": reading, "surface": surface, "start": start, "end": end, "origin": origin, "pos": Value::Null}
    }

    fn word(reading: &str, surface: &str, start: usize, end: usize) -> Value {
        of(reading, surface, start, end, "dictionary")
    }

    fn cut(reading: &str, surface: &str, start: usize, end: usize, joins: &str) -> Value {
        let mut piece = word(reading, surface, start, end);
        piece.set("joins", joins);
        piece
    }

    fn costs(name: &str, value: f64) -> Value {
        let cost = |other: &str| if other == name { value } else { 0.0 };
        NAMES
            .iter()
            .map(|other| ((*other).to_owned(), cost(other)))
            .collect::<Map>()
            .into()
    }

    /// デー多, a known fragment.
    fn fragment() -> Value {
        vec![cut("でー", "デー", 0, 2, "データ"), word("た", "多", 2, 3)].into()
    }

    fn data() -> Value {
        vec![word("でーた", "データ", 0, 3)].into()
    }

    /// What the search says of でーた → デー多, held to it, with parts of it changed.
    fn search(changes: Value) -> Value {
        let mut found = object! {
            "made": true, "madeWithEveryHomophone": true, "stopped": Value::Null,
            "readingsOfSurface": Vec::<Value>::new(),
            "pool": object! {
                "size": 8usize, "beforeRules": 104usize, "full": false, "cutoff": 204.0, "index": Value::Null,
                "ended": false, "keptByWholeWords": Value::Null, "keptByLoneKatakana": Value::Null,
            },
            "reference": object! {"reached": true, "score": 106.0, "path": fragment(), "contributions": costs("lexical", 28.0)},
            "first": object! {"reached": true, "surface": "データ", "score": 29.0, "path": data(), "contributions": costs("lexical", 4.0)},
            "limits": object! {"beam": 512usize, "heldBeam": 8192usize, "pool": 512usize, "nodes": 1000000usize, "budgetMilliseconds": BUDGET},
        };
        for (name, value) in changes.pairs() {
            let mut new = value.clone();
            if value.as_map().is_some() {
                new = found[name.as_str()].clone();
                new.merge(value);
            }
            found.set(name, new);
        }
        found
    }

    const STEPS: [&str; 7] = [
        "search",
        "features",
        "neural",
        "orthography",
        "consensus",
        "validity",
        "worker",
    ];

    fn lists(surfaces: &[&str]) -> Value {
        let list = |name: &&str| ((*name).to_owned(), Value::from(surfaces.to_vec()));
        STEPS.iter().map(list).collect::<Map>().into()
    }

    fn case(expect: &str, search: Value, stages: Value, shown: &[&str]) -> Value {
        let app = object! {"shown": shown.to_vec(), "origins": Value::map(), "ranked": Value::Null};
        object! {"reading": "でーた", "expect": expect, "search": search, "stages": stages, "app": app}
    }

    fn at(found: &Value) -> (String, String) {
        let d = classify(found, &rows());
        (text(&d["stage"]).into(), text(&d["cause"]).into())
    }

    fn assert_at(found: Value, stage: &str, cause: &str) {
        assert_eq!(at(&found), (stage.to_owned(), cause.to_owned()));
    }

    #[test]
    fn a_normal_control_is_shown_first() {
        let own = object! {"reference": object! {"path": data(), "score": 29.0}, "pool": object! {"index": 1usize}};
        let both = ["データ", "でーた"];
        assert_at(
            case("データ", search(own), lists(&both), &both),
            "shown",
            "none",
        );
        // An approved way of writing it counts as right.
        let kana = ["わかる"];
        assert_at(
            case("分かる", search(Value::map()), lists(&kana), &kana),
            "shown",
            "none",
        );
    }

    #[test]
    fn a_known_fragment_is_taken_away_by_a_rule_of_the_search() {
        let pool = object! {"ended": true, "keptByWholeWords": false, "keptByLoneKatakana": false};
        let found = case(
            "デー多",
            search(object! {"pool": pool}),
            lists(&["データ"]),
            &["データ"],
        );
        let d = classify(&found, &rows());
        assert_eq!(text(&d["rule"]), "whole borrowed words");
        assert_at(found, "search-rule", "fragment-composition");
    }

    #[test]
    fn what_the_dictionary_cannot_make() {
        let one = ["データ"];
        let check = |expect: &str, changes: Value, cause: &str| {
            assert_at(
                case(expect, search(changes), lists(&one), &one),
                "lattice",
                cause,
            );
        };
        let mut changes =
            object! {"made": false, "madeWithEveryHomophone": false, "reference": Value::Null};
        check("出ー多", changes.clone(), "missing-entry");
        changes.set("readingsOfSurface", vec!["でーおお"]);
        check("出ー多", changes, "reading-mismatch");
        check("デー多", object! {"made": false}, "homophone-limit");
    }

    #[test]
    fn the_beam_is_told_from_a_worse_score() {
        let one = ["データ"];
        let check = |changes: Value, stage: &str, cause: &str| {
            assert_at(
                case("デー多", search(changes), lists(&one), &one),
                stage,
                cause,
            );
        };
        check(Value::map(), "beam", "beam");
        let full = |cutoff: f64| object! {"full": true, "cutoff": cutoff};
        check(object! {"pool": full(90.0)}, "search-score", "score");
        // What is shown instead is itself made of fragments.
        let changes = object! {
            "pool": full(20.0), "reference": object! {"path": data(), "score": 29.0},
            "first": object! {"surface": "デー多", "path": fragment()},
        };
        let other = ["デー多"];
        assert_at(
            case("データ", search(changes), lists(&other), &other),
            "search-score",
            "fragment-composition",
        );
    }

    #[test]
    fn limits_are_not_taken_for_a_cause() {
        let nothing = Value::Null;
        let stopped =
            object! {"stopped": "time", "pool": &nothing, "reference": &nothing, "first": &nothing};
        let found = case("デー多", search(stopped), Value::map(), &["データ"]);
        assert_at(found, "unknown", "limit-reached");
        let held = object! {"reference": object! {"reached": &nothing, "limit": "nodes"}};
        let found = case("デー多", search(held), lists(&["データ"]), &["データ"]);
        assert_eq!(text(&classify(&found, &rows())["limit"]), "nodes");
        assert_at(found, "unknown", "limit-reached");
    }

    #[test]
    fn the_step_that_moved_it_down_is_named() {
        let (wanted, other) = (["感じを書く", "漢字を書く"], ["漢字を書く", "感じを書く"]);
        let changes = || {
            search(
                object! {"reference": object! {"path": Value::Null}, "pool": object! {"index": 2usize}},
            )
        };
        let mut stages = lists(&wanted);
        stages.set("validity", other.to_vec());
        stages.set("worker", other.to_vec());
        let mut found = case("感じを書く", changes(), stages.clone(), &other);
        let mut app = found["app"].clone();
        app.set("ranked", other.to_vec());
        found.set("app", &app);
        let d = classify(&found, &rows());
        assert_eq!(
            (text(&d["stage"]), text(&d["against"])),
            ("validity", "漢字を書く")
        );
        // When the steps do not add up to what the worker answers, the ranking is not split.
        app.set("ranked", wanted.to_vec());
        found.set("app", app);
        let d = classify(&found, &rows());
        assert_eq!(
            (text(&d["stage"]), d["reproduced"].as_bool()),
            ("ranking", Some(false))
        );
        // Nor where the worker does not show them.
        let own = stages.without(&["neural", "orthography", "consensus", "validity"]);
        let mut found = case("感じを書く", changes(), own, &other);
        let more = |name: &str| object! {"contributions": costs(name, 5.0), "score": 5.0};
        let ranker = object! {"感じを書く": more("connection"), "漢字を書く": more("lexical")};
        found.set("ranker", ranker);
        assert_eq!(at(&found), ("ranking".into(), "score".into()));
        let found = case("感じを書く", changes(), lists(&other), &other);
        assert_eq!(at(&found).0, "features");
    }

    #[test]
    fn the_cause_of_a_score() {
        let rest = || [word("を", "を", 3, 4), word("かく", "書く", 4, 6)];
        let path = |first: &str| {
            let mut path = vec![word("かんじ", first, 0, 3)];
            path.extend(rest());
            Value::from(path)
        };
        let check = |competitor: &str, other: Value, cause: &str| {
            let more = |name: &str| object! {"contributions": costs(name, 5.0), "score": 5.0};
            let nothing = object! {"contributions": costs("", 0.0), "score": 0.0};
            let changes = object! {
                "reference": object! {"path": path("感じ"), "contributions": costs("connection", 5.0)},
                "pool": object! {"index": 2usize},
                "first": object! {"surface": competitor, "path": other, "contributions": costs("", 0.0)},
            };
            let both = [competitor, "感じを書く"];
            let mut found = case("感じを書く", search(changes), lists(&both), &both);
            let mut ranker = object! {"感じを書く": more("connection")};
            ranker.set(competitor, nothing);
            found.set("ranker", ranker);
            assert_eq!(at(&found).1, cause);
        };
        check("漢字を書く", path("漢字"), "homophone-context");
        check("かんじを書く", path("かんじ"), "spelling-variant");
        let other = vec![
            word("かん", "缶", 0, 2),
            word("じを", "字を", 2, 4),
            word("かく", "書く", 4, 6),
        ];
        check("缶字を書く", other.into(), "segmentation-connection");
    }

    #[test]
    fn a_proposed_variant_is_told_and_what_the_app_takes_away() {
        let both = ["来てください", "来て下さい"];
        let own = object! {"pool": object! {"index": 2usize}};
        let found = case("来て下さい", search(own), lists(&both), &both);
        assert_eq!(at(&found).1, "spelling-variant");
        let own = object! {"pool": object! {"index": 1usize}};
        let found = case(
            "データ",
            search(own),
            lists(&["データ"]),
            &["でーた", "データ"],
        );
        assert_at(found, "app", "display-policy");
    }

    #[test]
    fn shapes() {
        assert_eq!(shape(&fragment()), Some("fragment"));
        let server = vec![
            cut("さー", "サー", 0, 2, "サーバー"),
            word("ば", "馬", 2, 3),
            of("ー", "ー", 3, 4, "kana"),
        ];
        assert_eq!(shape(&server.into()), Some("fragment"));
        // A whole word of katakana next to a kanji is not cut off anything.
        let whole = vec![
            word("やぁ", "ヤァ", 0, 2),
            word("わたし", "私", 2, 5),
            word("は", "は", 5, 6),
            word("まいく", "マイク", 6, 9),
        ];
        assert_eq!(shape(&whole.into()), Some("dictionary-words"));
        assert_eq!(shape(&data()), Some("one-word"));
        let typed = vec![of("しg", "しg", 0, 2, "as-typed"), word("を", "を", 2, 3)];
        assert_eq!(shape(&typed.into()), Some("not-dictionary"));
        assert_eq!(shape(&Value::Null), None);
    }

    /// What the stages and the probe would answer, without either.
    #[derive(Default)]
    struct Made(Vec<i64>);

    impl Stages for Made {
        fn stages(&mut self, reading: &str, expect: &str, budget: i64) -> Result<Value> {
            self.0.push(budget);
            if reading == "こわれ" {
                return Ok(object! {"error": "the search ended"});
            }
            let own = if expect == "データ" {
                object! {"reference": object! {"path": data(), "score": 29.0}, "pool": object! {"index": 1usize}}
            } else {
                let pool =
                    object! {"ended": true, "keptByWholeWords": false, "keptByLoneKatakana": false};
                object! {"pool": pool}
            };
            Ok(object! {
                "search": search(own), "stages": lists(&["データ", "でーた"]), "origins": object! {"データ": "search"},
                "limits": object! {"neural": 128usize},
                "ranker": object! {
                    "データ": object! {"score": 28.0, "contributions": costs("lexical", 4.0)},
                    "デー多": object! {"score": 98.0, "contributions": costs("lexical", 28.0)},
                },
            })
        }

        fn app(&mut self, _: &str, _: usize) -> Result<Value> {
            let both = ["データ", "でーた"].to_vec();
            Ok(
                object! {"shown": both.clone(), "origins": object! {"データ": "search"}, "ranked": both},
            )
        }
    }

    #[test]
    fn one_reading_is_described() {
        let found = diagnose(&mut Made::default(), "でーた", "デー多", 0, BUDGET, &rows()).unwrap();
        let words = describe(&found);
        for part in [
            "lost at: search-rule",
            "cause:   fragment-composition",
            "デー (でー, dictionary)",
            "first:   データ [search] データ (でーた, dictionary); one-word",
            "more for lexical +24.0",
            "heldBeam 8192",
            "neural 128",
        ] {
            assert!(words.contains(part), "{part}: {words}");
        }
    }

    #[test]
    fn a_set_is_counted_by_cause() {
        let items = [("でーた", "データ"), ("でーた", "デー多"), ("こわれ", "x")]
            .map(|(reading, expect)| (reading.to_owned(), expect.to_owned()));
        let mut session = Made::default();
        let result = batch(&mut session, &items, 5000, &rows(), |_, _| {}).unwrap();
        assert_eq!(session.0, [5000; 3]);
        assert_eq!(result["stages"].line(), r#"{"shown": 1, "search-rule": 1}"#);
        assert_eq!(
            result["causes"].line(),
            r#"{"none": 1, "fragment-composition": 1}"#
        );
        assert_eq!(result["wrongShapes"].line(), r#"{"one-word": 1}"#);
        let words = describe_batch(&result, 3);
        assert!(words.starts_with("3 readings; 1 failed") && words.contains("でーた → データ"));
    }

    #[test]
    fn nothing_but_a_made_up_reading_and_a_spelling_is_taken() {
        let long = "あ".repeat(257);
        for (reading, expect, budget) in [
            ("", "データ", 1000),
            ("でーた", " ", 1000),
            ("でーた", "データ", 50),
            ("でーた", "データ", 20001),
            (&long, "データ", 1000),
        ] {
            let found = diagnose(&mut Made::default(), reading, expect, 0, budget, &rows());
            assert!(matches!(found, Err(Error::Refused(_))));
        }
    }

    /// The search and the worker in Rust, as docs/rust-worker.md says they answer.
    #[test]
    fn the_worker_in_rust_shows_the_features_and_its_answer() {
        let profile = object! {
            "short_length": 8usize, "neural_limit": 128usize,
            "short_weights": vec![1.0, 1.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0],
            "long_weights": vec![2.0; 10],
        };
        let alternative = |surface: &str, first: f64, third: f64| {
            let features = vec![first, 0.0, third, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
            object! {"surface": surface, "features": features}
        };
        let payload = object! {
            "alternatives": vec![alternative("漢字", 3.0, 0.0), alternative("感じ", 1.0, 2.0), alternative("漢字", 9.0, 0.0)],
            "explanation": search(object! {"pool": object! {"index": 1usize}}),
        };
        let answer = object! {"surfaces": vec!["漢字", "感じ", "かんじ"], "origins": vec!["search", "search", "typed"]};
        let found = steps(&profile, "かんじ", "感じ", &payload, &answer);
        assert_eq!(
            found["stages"].line(),
            r#"{"search": ["漢字", "感じ"], "features": ["感じ", "漢字"], "worker": ["漢字", "感じ", "かんじ"]}"#
        );
        assert_eq!(found["ranker"]["感じ"]["score"].as_f64(), Some(2.0));
        assert_eq!(found["ranker"]["漢字"]["score"].as_f64(), Some(3.0));
        assert!(found["ranker"]["感じ"]["contributions"]["neural"].is_null());
        assert_eq!(text(&found["origins"]["かんじ"]), "typed");
        let mut whole = object! {"reading": "かんじ", "expect": "感じ", "app": Value::Null};
        whole.merge(&found);
        // The features had it first and the worker did not: no step between is blamed.
        assert_eq!(at(&whole).0, "ranking");
    }
}
