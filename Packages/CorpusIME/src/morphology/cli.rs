//! `oreoreime-corpus morphemes`: the analyser on the command line, to compare it
//! with fugashi and to measure it. Not used by the app.
//!
//!   morphemes --dictionary DIR [--matrix-from DIR] [--bench TEXTS.json [--passes N]]
//!
//! Without `--bench`, each line of input is a text as a JSON string, and each
//! line of output its words: `[[word, unknown, [feature, ...]], ...]`, or
//! `{"error": ...}` for a text over the budget. With it, TEXTS.json is a list of
//! texts, analysed in order, and one JSON report of times is written.
//! `--matrix-from` takes `matrix.bin` from another folder, whose manifest must
//! record the same file.
use super::{Analyser, Lattice, Matrix, MorphologyError};
use crate::options::argument;
use std::{
    io::{self, BufRead, Write},
    path::Path,
    sync::Arc,
    time::Instant,
};

pub fn run(args: &[String]) -> Result<(), String> {
    let started = Instant::now();
    let directory = argument(args, "--dictionary").ok_or("--dictionary required")?;
    let directory = Path::new(&directory);
    let analyser = match argument(args, "--matrix-from") {
        None => Analyser::open(directory),
        Some(other) => Matrix::open_same(directory, Path::new(&other))
            .and_then(|matrix| Analyser::with_matrix(directory, Arc::new(matrix))),
    }
    .map_err(|e| e.to_string())?;
    let opened = started.elapsed().as_secs_f64() * 1e3;
    let mut lattice = Lattice::default();
    if let Some(texts) = argument(args, "--bench") {
        let passes = argument(args, "--passes").map_or(Ok(1), |n| n.parse::<usize>());
        let passes = passes.map_err(|_| "Invalid --passes")?;
        let bytes = std::fs::read(texts).map_err(|e| e.to_string())?;
        let texts: Vec<String> = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let report: Result<Vec<_>, String> = (0..passes)
            .map(|_| pass(&analyser, &mut lattice, &texts))
            .collect();
        let report = serde_json::json!({ "open_ms": opened, "passes": report? });
        println!("{report}");
        return Ok(());
    }
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        let text: String = serde_json::from_str(&line).map_err(|_| "Expected a JSON string")?;
        let answer = match analyser.analyse(&text, &mut lattice) {
            Ok(tokens) => {
                let words = tokens.iter().map(|token| {
                    let features = analyser.features(token).map_err(|e| e.to_string())?;
                    Ok((&text[token.start..token.end], token.unknown, features))
                });
                serde_json::json!(words.collect::<Result<Vec<_>, String>>()?)
            }
            Err(e @ MorphologyError::Budget(_)) => serde_json::json!({ "error": e.to_string() }),
            Err(e) => return Err(e.to_string()),
        };
        writeln!(out, "{answer}").map_err(|e| e.to_string())?;
    }
    out.flush().map_err(|e| e.to_string())
}

/// Analyses each text once, with its features, as the callers would use it.
fn pass(
    analyser: &Analyser,
    lattice: &mut Lattice,
    texts: &[String],
) -> Result<serde_json::Value, String> {
    let mut times = Vec::with_capacity(texts.len());
    let mut words = 0;
    for text in texts {
        let begun = Instant::now();
        let tokens = analyser.analyse(text, lattice).map_err(|e| e.to_string())?;
        for token in &tokens {
            let features = analyser.features(token).map_err(|e| e.to_string())?;
            words += std::hint::black_box(features).len().min(1);
        }
        times.push(begun.elapsed().as_secs_f64() * 1e6);
    }
    let first = times.first().copied().unwrap_or(0.0);
    let total = times.iter().sum::<f64>() / 1e3;
    times.sort_by(f64::total_cmp);
    let at = |q: f64| {
        let place = ((times.len() as f64 * q).ceil() as usize).saturating_sub(1);
        times.get(place).copied().unwrap_or(0.0)
    };
    Ok(serde_json::json!({
        "texts": texts.len(), "words": words, "total_ms": total, "first_us": first,
        "p50_us": at(0.5), "p95_us": at(0.95), "max_us": at(1.0),
    }))
}
