//! `oreoreime-corpus score-texts`: the Rust character model on the command
//! line, for parity checks and measurements. Not used by the app.
//!
//!   score-texts --model DIR [--kernel cpu|portable|accelerate] [--threads N]
//!               [--timeout-ms N] [--bench POOLS.json] [--typing]
//!
//! Without `--bench`, each line of input is a JSON list of texts and each line
//! of output the list of their costs. With it, POOLS.json is a list of such
//! lists, scored in order, and one JSON report of times is written. `--typing`
//! scores each request with what the one before computed.
use super::{kernel::Kernel, Budget, CharacterModel, RustBackend};
use crate::options::argument;
use crate::v2::stages::InferenceBackend;
use std::{
    io::{self, BufRead, Write},
    path::Path,
    time::{Duration, Instant},
};

pub fn run(args: &[String]) -> Result<(), String> {
    let started = Instant::now();
    let directory = argument(args, "--model").ok_or("--model required")?;
    let kernel = Kernel::parse(&argument(args, "--kernel").unwrap_or("cpu".into()))?;
    let mut budget = Budget::default();
    if let Some(threads) = argument(args, "--threads") {
        budget.threads = threads.parse().map_err(|_| "Invalid --threads")?;
    }
    if let Some(timeout) = argument(args, "--timeout-ms") {
        budget.timeout = Some(Duration::from_millis(
            timeout.parse().map_err(|_| "Invalid --timeout-ms")?,
        ));
    }
    // Through v2's interface, as a stage would call it.
    let mut backend = RustBackend::new(
        CharacterModel::load(Path::new(&directory), kernel, budget).map_err(|e| e.to_string())?,
    );
    let loaded = started.elapsed();
    let never = || false;
    let typing = args.iter().any(|a| a == "--typing");
    let score = |backend: &mut RustBackend, texts: &[&str]| -> Result<Vec<f64>, String> {
        if typing {
            let model = backend.model_mut();
            return model.score_typing(texts, &never).map_err(|e| e.to_string());
        }
        backend.score(texts, &never).map_err(|e| format!("{e:?}"))
    };
    if let Some(pools) = argument(args, "--bench") {
        let pools: Vec<Vec<String>> =
            serde_json::from_slice(&std::fs::read(pools).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        let mut times = Vec::new();
        let (mut rows, mut scratch) = (0, 0);
        for pool in &pools {
            let texts: Vec<&str> = pool.iter().map(String::as_str).collect();
            let begun = Instant::now();
            score(&mut backend, &texts)?;
            times.push(begun.elapsed().as_secs_f64() * 1e3);
            rows += backend.model().last_rows();
            scratch = scratch.max(backend.model().last_scratch_bytes());
        }
        let mut sorted = times.clone();
        sorted.sort_by(f64::total_cmp);
        let at = |q: f64| {
            sorted
                .get(((sorted.len() as f64 * q).ceil() as usize).saturating_sub(1))
                .copied()
                .unwrap_or(0.0)
        };
        let model = backend.model();
        let report = serde_json::json!({
            "backend": backend.name(),
            "kernel": model.kernel().name(),
            "load_milliseconds": loaded.as_secs_f64() * 1e3,
            "pools": pools.len(),
            "p50": at(0.5), "p95": at(0.95), "max": at(1.0),
            "milliseconds": times,
            "weight_bytes": model.weight_bytes(),
            "scratch_bytes": scratch,
            "characters": pools.iter().flatten().map(|t| t.chars().count()).sum::<usize>(),
            "rows": rows,
            "memory_bytes": model.memory_bytes(),
            "manifest_sha256": model.manifest_sha256(),
        });
        println!("{report}");
        return Ok(());
    }
    let stdout = io::stdout();
    let mut out = stdout.lock();
    for line in io::stdin().lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let texts: Vec<String> =
            serde_json::from_str(&line).map_err(|_| "Expected a JSON list of texts")?;
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let costs = score(&mut backend, &texts)?;
        writeln!(out, "{}", serde_json::to_string(&costs).unwrap()).map_err(|e| e.to_string())?;
        out.flush().map_err(|e| e.to_string())?;
    }
    Ok(())
}
