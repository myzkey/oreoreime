//! `oreoreime-corpus validity` and `validity-lexicon`: the judge on the command
//! line, to compare it, to measure it, and to give training
//! its features. Not used by the app.
//!
//!   validity --profile PROFILE.json --lexicon FILE [--matrix-from DIR] [--bench LISTS.json [--passes N]]
//!   validity-lexicon --vocabulary FILE --word-model FILE --output FILE
//!
//! The profile is the engine's (`Data/engine-profile.json`): its `validity` part
//! gives the weights, the dictionary and the thresholds. Each line of input is
//! one of
//!
//!   {"reading": ..., "surfaces": [...]}     a list as the ranking gives it
//!   {"reading": ..., "surface": ..., "rank": N, "first": ...}   one row of training
//!
//! For a list the answer has `features` (of each of the first WINDOW, the first
//! too), `doubts` (`[surface, probability]` of each that was judged), `order`,
//! and `doubted`, the places in that order. For a row it has `features` and
//! `doubt`. Features are null for a text too long to be analysed. With
//! `--bench`, LISTS.json is a list of `[reading, surfaces]`, and one JSON report
//! of times is written.
use super::{apply, lexicon, Settings, Validity};
use crate::{
    morphology::{Analyser, Matrix},
    options::argument,
};
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, Write},
    path::Path,
    sync::Arc,
    time::Instant,
};

pub fn make(args: &[String]) -> Result<(), String> {
    let path = |flag: &str| argument(args, flag).ok_or(format!("{flag} required"));
    let (vocabulary, model) = (path("--vocabulary")?, path("--word-model")?);
    let output = path("--output")?;
    lexicon::make(
        Path::new(&vocabulary),
        Path::new(&model),
        Path::new(&output),
    )
}

pub(crate) fn profile(args: &[String]) -> Result<Value, String> {
    let path = argument(args, "--profile").ok_or("--profile required")?;
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

fn file<'a>(profile: &'a Value, field: &str) -> Result<&'a Path, String> {
    let found = profile[field].as_str().map(Path::new);
    found.ok_or(format!("The profile has no {field}"))
}

/// The dictionary that a field of the profile names.
pub(crate) fn analyser(
    profile: &Value,
    field: &str,
    args: &[String],
) -> Result<Arc<Analyser>, String> {
    let directory = file(profile, field)?;
    match argument(args, "--matrix-from") {
        None => Analyser::open(directory),
        Some(other) => Matrix::open_same(directory, Path::new(&other))
            .and_then(|matrix| Analyser::with_matrix(directory, Arc::new(matrix))),
    }
    .map(Arc::new)
    .map_err(|e| e.to_string())
}

/// PROFILE is the `validity` part.
pub(crate) fn judge(
    profile: &Value,
    analyser: Arc<Analyser>,
    args: &[String],
) -> Result<Validity, String> {
    let lexicon = argument(args, "--lexicon").ok_or("--lexicon required")?;
    let settings = Settings::parse(profile).map_err(|e| e.to_string())?;
    let weights = file(profile, "weights")?;
    Validity::open(weights, Path::new(&lexicon), analyser, settings).map_err(|e| e.to_string())
}

/// The next judge, when PROFILE (the `validity` part) asks for it with
/// `"next": {"model": FILE}`, and `"words"` and `"content"` for a model that needs
/// the word models. It shares the lexicon of v1's.
pub(crate) fn next(
    profile: &Value,
    analyser: &Arc<Analyser>,
    args: &[String],
) -> Result<Option<super::next::Judge>, String> {
    let Some(part) = profile.get("next").filter(|part| !part.is_null()) else {
        return Ok(None);
    };
    let lexicon = argument(args, "--lexicon").ok_or("--lexicon required")?;
    let model = file(part, "model")?;
    let judge = super::next::Judge::open(model, Path::new(&lexicon), analyser.clone());
    let judge = judge.map_err(|e| e.to_string())?;
    // The word models of a model with `d_local_words` (#137).
    if part.get("words").is_none() {
        return Ok(Some(judge));
    }
    let (words, content) = (file(part, "words")?, file(part, "content")?);
    let words = super::next::Associations::open(words, content).map_err(|e| e.to_string())?;
    Ok(Some(judge.with(words)))
}

/// Preference, when PROFILE asks for it with `"preference": {"model": FILE}`. It
/// uses the lexicon and dictionary of the judges.
pub(crate) fn preference(
    profile: &Value,
    args: &[String],
) -> Result<Option<crate::arrange::preference::Preference>, String> {
    let Some(part) = profile.get("preference").filter(|part| !part.is_null()) else {
        return Ok(None);
    };
    let lexicon = argument(args, "--lexicon").ok_or("--lexicon required")?;
    let analyser = analyser(&profile["validity"], "morphology", args)?;
    let opened =
        crate::arrange::preference::Preference::open(file(part, "model")?, part["sha256"].as_str());
    let opened = opened.and_then(|p| p.describing(Path::new(&lexicon), analyser));
    opened.map(Some).map_err(|e| e.to_string())
}

fn open(args: &[String]) -> Result<Validity, String> {
    let profile = &profile(args)?["validity"];
    judge(profile, analyser(profile, "morphology", args)?, args)
}

pub fn run(args: &[String]) -> Result<(), String> {
    let started = Instant::now();
    let mut judge = open(args)?;
    let opened = started.elapsed().as_secs_f64() * 1e3;
    if let Some(lists) = argument(args, "--bench") {
        let passes = argument(args, "--passes").map_or(Ok(1), |n| n.parse::<usize>());
        let passes = passes.map_err(|_| "Invalid --passes")?;
        let bytes = std::fs::read(lists).map_err(|e| e.to_string())?;
        let lists: Vec<(String, Vec<String>)> =
            serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let report: Result<Vec<_>, String> =
            (0..passes).map(|_| pass(&mut judge, &lists)).collect();
        println!("{}", json!({ "open_ms": opened, "passes": report? }));
        return Ok(());
    }
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        let request: Value = serde_json::from_str(&line).map_err(|_| "Expected a JSON object")?;
        writeln!(out, "{}", answer(&mut judge, &request)?).map_err(|e| e.to_string())?;
    }
    out.flush().map_err(|e| e.to_string())
}

pub(super) fn answer(judge: &mut Validity, request: &Value) -> Result<Value, String> {
    let text = |field: &str| request[field].as_str().ok_or(format!("No {field}"));
    let reading = text("reading")?;
    if request.get("surfaces").is_none() {
        let rank = request["rank"].as_u64().filter(|rank| *rank > 0);
        let rank = rank.ok_or("Invalid rank")? as usize;
        let (surface, first) = (text("surface")?, text("first")?);
        let first = judge.describe(reading, first);
        let found = first.and_then(|first| judge.examine(reading, surface, rank, &first));
        let found = found.map_err(|e| e.to_string())?;
        return Ok(json!({
            "features": found.map(|(values, _)| values.to_vec()),
            "doubt": found.map_or(0.0, |(_, doubt)| doubt),
        }));
    }
    let surfaces: Vec<String> = serde_json::from_value(request["surfaces"].clone())
        .map_err(|_| "The surfaces are not a list of strings")?;
    let mut features = Vec::new();
    if let Some(first) = surfaces.first() {
        let first = judge.describe(reading, first).map_err(|e| e.to_string())?;
        for (surface, rank) in surfaces.iter().zip(1..=judge.settings.window) {
            let found = judge
                .examine(reading, surface, rank, &first)
                .map_err(|e| e.to_string())?;
            features.push(found.map(|(values, _)| values.to_vec()));
        }
    }
    let judged = apply(Some(judge), surfaces, reading);
    if let Some(error) = judged.failed {
        return Err(error.to_string());
    }
    let doubted = judge.doubted(&judged.surfaces, &judged.doubts);
    let doubts: Vec<_> = judged.doubts.iter().collect();
    Ok(json!({
        "features": features, "doubts": doubts, "order": judged.surfaces, "doubted": doubted,
    }))
}

/// Judges and orders each list once, as the worker does.
fn pass(judge: &mut Validity, lists: &[(String, Vec<String>)]) -> Result<Value, String> {
    let mut times = Vec::with_capacity(lists.len());
    for (reading, surfaces) in lists {
        let surfaces = surfaces.clone();
        let begun = Instant::now();
        let judged = apply(Some(judge), surfaces, reading);
        let doubted = judge.doubted(&judged.surfaces, &judged.doubts);
        times.push(begun.elapsed().as_secs_f64() * 1e6);
        std::hint::black_box(doubted);
        if let Some(error) = judged.failed {
            return Err(error.to_string());
        }
    }
    let first = times.first().copied().unwrap_or(0.0);
    let total = times.iter().sum::<f64>() / 1e3;
    times.sort_by(f64::total_cmp);
    let at = |q: f64| {
        let place = ((times.len() as f64 * q).ceil() as usize).saturating_sub(1);
        times.get(place).copied().unwrap_or(0.0)
    };
    Ok(json!({
        "lists": lists.len(), "total_ms": total, "first_us": first,
        "p50_us": at(0.5), "p95_us": at(0.95), "max_us": at(1.0),
    }))
}
