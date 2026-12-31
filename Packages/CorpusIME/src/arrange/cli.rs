//! `oreoreime-corpus arrange`: ranking on the command line, to compare it with
//! `worker.py` and to measure it. Not used by the app.
//!
//!   arrange --profile PROFILE.json [--lexicon FILE] [--matrix-from DIR]
//!           [--model DIR [--kernel portable|accelerate]]
//!           [--bench REQUESTS.jsonl [--passes N]]
//!
//! The profile is the engine's (`Data/engine-profile.json`). When it has a
//! `validity` part, `--lexicon` is needed too. Each line of input is
//!
//!   {"reading": ..., "limit": N, "payload": {...}, "scores": [...]}
//!
//! where the payload is what the search answers with `--trace`, and the scores
//! are the character model's for the candidates that it is asked about, in that
//! order. With `--model`, scores that are not given are computed here. A number
//! may be written as a string: then it is read to the last bit, which
//! `serde_json` does not promise for one with many digits.
//!
//! The answer has what the worker answers with `"trace": true` (`surfaces`,
//! `phrases`, `doubted`, `origins`, `doubts`), the whole list as `arranged`, and
//! as `ranked` the list before it was judged. What cannot be answered has
//! `error` instead. With `--bench`, only `arrange` and `shown` are measured, and
//! one JSON report of times is written.
use super::{display, shown, Arranged, Arranger, Found, Settings, Shown};
use crate::{
    finish::Extras,
    inference::{kernel::Kernel, Budget, CharacterModel, RustBackend},
    normalize,
    options::argument,
    validity, Alternative,
};
use serde::{de::Error, Deserialize, Deserializer};
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, Write},
    path::Path,
    sync::Arc,
    time::Instant,
};

/// A number that may be written as a string, to be read to the last bit.
#[derive(Clone, Copy)]
struct Exact(f64);
impl<'de> Deserialize<'de> for Exact {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Written {
            Number(f64),
            Text(String),
        }
        match Written::deserialize(from)? {
            Written::Number(number) => Ok(Self(number)),
            Written::Text(text) => text.parse().map(Self).map_err(D::Error::custom),
        }
    }
}

#[derive(Deserialize)]
struct Searched {
    surface: String,
    features: [Exact; 9],
    #[serde(default)]
    phrases: Vec<(usize, String)>,
}

/// What `protocol` answers with a trace, as far as ranking needs it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Payload {
    alternatives: Vec<Searched>,
    #[serde(default)]
    name_spellings: Vec<String>,
    #[serde(default)]
    everyday_spelling: Option<String>,
    #[serde(default)]
    symbol_candidates: Vec<String>,
    #[serde(default)]
    symbol_word_priority: usize,
    #[serde(default)]
    emoji_candidates: Vec<(usize, String)>,
}

#[derive(Deserialize)]
struct Line {
    reading: String,
    #[serde(default = "all")]
    limit: usize,
    payload: Payload,
    #[serde(default)]
    scores: Option<Vec<Exact>>,
}
fn all() -> usize {
    crate::finish::LONGEST
}

pub(super) struct Request {
    pub reading: String,
    pub limit: usize,
    pub alternatives: Vec<Alternative>,
    pub extras: Extras,
    pub scores: Option<Vec<f64>>,
}
impl Request {
    pub fn parse(line: &str) -> Result<Self, String> {
        let line: Line = serde_json::from_str(line).map_err(|e| e.to_string())?;
        let payload = line.payload;
        let alternative = |path: Searched| Alternative {
            surface: path.surface,
            features: path.features.map(|number| number.0),
            score: 0.0,
            phrases: path.phrases,
            words: None,
            typed: None,
        };
        Ok(Self {
            reading: normalize(&line.reading),
            limit: line.limit,
            alternatives: payload.alternatives.into_iter().map(alternative).collect(),
            extras: Extras {
                names: payload.name_spellings,
                everyday: payload.everyday_spelling,
                symbols: payload.symbol_candidates,
                word_priority: payload.symbol_word_priority,
                emoji: payload.emoji_candidates,
            },
            scores: (line.scores).map(|scores| scores.into_iter().map(|s| s.0).collect()),
        })
    }
    pub fn found(&self) -> Found<'_> {
        Found {
            reading: &self.reading,
            alternatives: &self.alternatives,
            extras: &self.extras,
        }
    }
}

pub(super) fn open(profile: &Value, args: &[String]) -> Result<Arranger, String> {
    let settings = Settings::parse(profile).map_err(|e| e.to_string())?;
    let spelling = match settings.compression {
        None => None,
        Some(_) => Some(validity::cli::analyser(profile, "orthography_model", args)?),
    };
    let (judge, next) = match profile.get("validity") {
        None | Some(Value::Null) => (None, None),
        Some(part) => {
            // Usually it is the same dictionary, opened once.
            let same = part["morphology"] == profile["orthography_model"];
            let analyser = match spelling.as_ref().filter(|_| same) {
                Some(open) => Arc::clone(open),
                None => validity::cli::analyser(part, "morphology", args)?,
            };
            match validity::cli::next(part, &analyser, args)? {
                None => (Some(validity::cli::judge(part, analyser, args)?), None),
                next => (None, next),
            }
        }
    };
    let arranger = Arranger::new(settings, spelling, judge).map_err(|e| e.to_string())?;
    let arranger = match next {
        Some(judge) => arranger.with_next(judge),
        None => arranger,
    };
    Ok(match validity::cli::preference(profile, args)? {
        Some(preference) => arranger.with_preference(preference),
        None => arranger,
    })
}

fn answer(
    arranger: &mut Arranger,
    model: &mut Option<RustBackend>,
    request: &Request,
) -> Result<(Arranged, Shown), String> {
    let (found, never) = (request.found(), || false);
    match (&request.scores, model) {
        (Some(scores), _) => {
            let chosen = arranger.chosen(&found);
            (arranger.costs(&found, &chosen, scores))
                .and_then(|costs| arranger.arrange(&found, &costs, &never))
                .map(|arranged| {
                    let shown = shown(&arranged, arranger.judge(), request.limit);
                    (arranged, shown)
                })
        }
        (None, Some(model)) => arranger.answer(&found, request.limit, model, &never),
        (None, None) => return Err("No scores, and no --model".into()),
    }
    .map_err(|e| e.to_string())
}

pub(super) fn written(request: &Request, arranged: &Arranged, shown: &Shown) -> Value {
    let origins = display::origins(&shown.surfaces, &request.alternatives, &request.extras);
    let mut written = json!({
        "surfaces": shown.surfaces, "phrases": shown.phrases, "origins": origins,
        "arranged": arranged.surfaces, "ranked": arranged.ranked,
    });
    if let Some(doubted) = &shown.doubted {
        written["doubted"] = json!(doubted);
        written["doubts"] = json!(display::doubts(arranged, &shown.surfaces));
    }
    if let Some(failed) = &arranged.failed {
        written["failed"] = failed.to_string().into();
    }
    written
}

pub fn run(args: &[String]) -> Result<(), String> {
    let started = Instant::now();
    let mut arranger = open(&validity::cli::profile(args)?, args)?;
    let mut model = match argument(args, "--model") {
        None => None,
        Some(directory) => {
            let kernel = argument(args, "--kernel").unwrap_or("portable".into());
            let kernel = Kernel::parse(&kernel)?;
            let model = CharacterModel::load(Path::new(&directory), kernel, Budget::default());
            Some(RustBackend::new(model.map_err(|e| e.to_string())?))
        }
    };
    let opened = started.elapsed().as_secs_f64() * 1e3;
    if let Some(path) = argument(args, "--bench") {
        let passes = argument(args, "--passes").map_or(Ok(1), |n| n.parse::<usize>());
        let passes = passes.map_err(|_| "Invalid --passes")?;
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let requests: Result<Vec<_>, _> = text.lines().map(Request::parse).collect();
        drop(text);
        let requests = requests?;
        let report: Result<Vec<_>, String> = (0..passes)
            .map(|_| pass(&mut arranger, &requests))
            .collect();
        println!("{}", json!({ "open_ms": opened, "passes": report? }));
        return Ok(());
    }
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        let request = Request::parse(&line)?;
        let answer = match answer(&mut arranger, &mut model, &request) {
            Ok((arranged, shown)) => written(&request, &arranged, &shown),
            Err(error) => json!({ "error": error }),
        };
        // One at a time: whoever compares may wait for each.
        writeln!(out, "{answer}")
            .and_then(|()| out.flush())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn pass(arranger: &mut Arranger, requests: &[Request]) -> Result<Value, String> {
    let mut times = Vec::with_capacity(requests.len());
    for request in requests {
        let found = request.found();
        let scores = request.scores.as_ref().ok_or("No scores")?;
        let chosen = arranger.chosen(&found);
        let costs = arranger.costs(&found, &chosen, scores);
        let costs = costs.map_err(|e| e.to_string())?;
        let begun = Instant::now();
        let arranged = arranger.arrange(&found, &costs, &|| false);
        let arranged = arranged.map_err(|e| e.to_string())?;
        let shown = shown(&arranged, arranger.judge(), request.limit);
        times.push(begun.elapsed().as_secs_f64() * 1e6);
        std::hint::black_box(shown);
    }
    let total = times.iter().sum::<f64>() / 1e3;
    let first = times.first().copied().unwrap_or(0.0);
    times.sort_by(f64::total_cmp);
    let at = |q: f64| {
        let place = ((times.len() as f64 * q).ceil() as usize).saturating_sub(1);
        times.get(place).copied().unwrap_or(0.0)
    };
    Ok(json!({
        "lists": requests.len(), "total_ms": total, "first_us": first,
        "p50_us": at(0.5), "p95_us": at(0.95), "max_us": at(1.0),
    }))
}
