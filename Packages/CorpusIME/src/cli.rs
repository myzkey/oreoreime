//! What the program does: answer requests line by line, or measure a corpus.
use crate::{
    options::{argument, open},
    protocol::{requests, respond, Asked},
    reference::Exactness,
    v2::EngineChoice,
};
use std::{
    fs,
    io::{self, Write},
    path::Path,
    time::Instant,
};

pub fn run(args: &[String]) -> Result<(), String> {
    if args.first().map(String::as_str) == Some("worker") {
        return crate::worker::server::run(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("score-texts") {
        return crate::inference::cli::run(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("morphemes") {
        return crate::morphology::cli::run(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("validity") {
        return crate::validity::cli::run(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("arrange") {
        return crate::arrange::cli::run(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("search-compare") {
        return crate::search_bench::compare(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("validity-lexicon") {
        return crate::validity::cli::make(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("typos") {
        return typos(&args[1..]);
    }
    let mut engine = open(args)?;
    if let Some(set) = argument(args, "--oracle") {
        // For development only: is each wanted spelling in the lattice at all?
        let items: Vec<(String, String)> =
            serde_json::from_slice(&fs::read(set).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        let output = argument(args, "--output").ok_or("--output required")?;
        if Path::new(&output).exists() {
            return Err("Refusing overwrite".into());
        }
        let found = crate::v2::adapter::oracle_set(&mut engine, &items)?;
        eprintln!("{} {}", found["counts"], found["edges"]);
        fs::write(output, serde_json::to_vec(&found).unwrap()).map_err(|e| e.to_string())?;
        return Ok(());
    }
    let chosen = EngineChoice::from_args(args)?;
    if let Some(corpus) = argument(args, "--search-bench") {
        return crate::search_bench::run(&mut engine, chosen, args, &corpus);
    }
    if let Some(corpus) = argument(args, "--corpus") {
        let items: Vec<serde_json::Value> =
            serde_json::from_slice(&fs::read(corpus).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        if items.is_empty() {
            return Err("Empty corpus".into());
        }
        let output = argument(args, "--output").ok_or("--output required")?;
        if Path::new(&output).exists() {
            return Err("Refusing overwrite".into());
        }
        let mut rows = Vec::new();
        let mut counts = [0; 3];
        for item in items {
            let reading = item["reading"].as_str().ok_or("Missing reading")?;
            let start = Instant::now();
            // Which engine answered, and why v1 did if v2 was asked for.
            let mut route = crate::v2::Route::new(chosen, None)?;
            // The reference may run out of room for one text; the rest still count.
            let searched = match chosen {
                EngineChoice::V1 => engine.candidates(reading, 100),
                EngineChoice::V2 => {
                    let fields = crate::v2::Fields::default();
                    crate::v2::search(&mut engine, reading, &fields, 100, &mut route)
                }
            };
            let (candidates, alternatives) = match searched {
                Err(e) if engine.exactness != Exactness::Beam => {
                    rows.push(serde_json::json!({"item":item,"error":e}));
                    continue;
                }
                found => found?,
            };
            let elapsed = start.elapsed().as_secs_f64() * 1000.0;
            let mut answered = serde_json::json!({});
            route.annotate(&mut answered);
            let accepted = item["accepted"].as_array().ok_or("Missing labels")?;
            for (i, k) in [1, 10, 100].iter().enumerate() {
                counts[i] += usize::from(
                    candidates
                        .iter()
                        .take(*k)
                        .any(|s| accepted.iter().any(|v| v.as_str() == Some(s.as_str()))),
                );
            }
            // What the search hands to the ranker, spellings only, to compare searches.
            let pool: Vec<&str> = if args.iter().any(|s| s == "--trace-pool") {
                alternatives.iter().map(|a| a.surface.as_str()).collect()
            } else {
                Vec::new()
            };
            rows.push(serde_json::json!({"item":item,"candidates":candidates,"milliseconds":elapsed,"pool":pool,"widened":engine.widened,"fallback":answered["fallback"],"alternatives":if args.iter().any(|s|s=="--trace"){alternatives}else{Vec::new()}}));
        }
        fs::write(output,serde_json::to_vec(&serde_json::json!({"results":rows,"counts":counts,"weights":engine.weights,"beam":engine.beam,"pool":engine.pool,"engine":"corpus-ime-v5","external_engine_assets_used":false})).unwrap()).map_err(|e|e.to_string())?;
        eprintln!("{} cases: {:?}", rows.len(), counts);
    } else {
        let trace = args.iter().any(|v| v == "--trace");
        let input = io::BufReader::new(io::stdin());
        for request in requests(input, engine.given_up.clone()) {
            let mut request = match request? {
                Asked::Answer(request) => request,
                Asked::Forget => {
                    engine.forget();
                    continue;
                }
            };
            request.engine.get_or_insert(chosen);
            let payload = respond(&mut engine, request, trace)?;
            println!("OREOREIME:{payload}");
            io::stdout().flush().map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// For development only: inputs with one typing slip each, made from a set of
/// [reading, spelling] pairs or objects with `reading`, `surface` and `id`,
/// in the form `--corpus` reads. The same set and seed give the same file.
/// Items of the category `typo` are slips already and are left out.
fn typos(args: &[String]) -> Result<(), String> {
    let set = argument(args, "--set").ok_or("--set required")?;
    let output = argument(args, "--output").ok_or("--output required")?;
    let seed: u64 = argument(args, "--seed")
        .ok_or("--seed required")?
        .parse()
        .map_err(|_| "Invalid seed")?;
    if Path::new(&output).exists() {
        return Err("Refusing overwrite".into());
    }
    let items: Vec<serde_json::Value> =
        serde_json::from_slice(&fs::read(set).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let made = crate::v2::typos(&items, seed)?;
    eprintln!("{} of {} items have a slip", made.len(), items.len());
    fs::write(output, serde_json::to_vec_pretty(&made).unwrap()).map_err(|e| e.to_string())
}
