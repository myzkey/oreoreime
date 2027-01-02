//! Measuring searches the way they are used, for development only: whole
//! texts with the word cache emptied first and then again with it warm, and
//! texts typed one character at a time, each prefix searched after the one
//! before it. `compare` puts such runs beside an exact reference run.
//!
//! The texts are those of a development set (readings with accepted
//! spellings), never a user's input. See `docs/search-comparison.md`.
use crate::{
    options::argument,
    reference::Exactness,
    v2::{self, EngineChoice},
    Alternative, Engine,
};
use serde_json::{json, Value};
use std::{collections::HashMap, fs, path::Path, time::Instant};

/// How texts are searched.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scenario {
    /// Each text whole: first with the word cache emptied (cold), then the
    /// same text again (warm).
    Whole,
    /// Each text whole, cold only: for the slow reference, whose times do not
    /// matter.
    Cold,
    /// Each text typed: the cache emptied, then every prefix in order, as the
    /// application asks after each key. Prefixes are incomplete input.
    Typing,
}

/// Texts of a corpus, `join` consecutive ones made into one long text, and of
/// those every `every`th.
pub fn texts(
    items: &[Value],
    join: usize,
    every: usize,
) -> Result<Vec<(String, Vec<String>)>, String> {
    if !(1..=8).contains(&join) || every == 0 {
        return Err("Invalid --join or --every".into());
    }
    let mut output = Vec::new();
    for group in items.chunks_exact(join) {
        let mut reading = String::new();
        // Each spelling of the long text: one accepted spelling of each part.
        // The first of each is always in; a few combinations more are enough.
        let mut accepted = vec![String::new()];
        for item in group {
            // `{"reading", "accepted": [...]}`, or a `[reading, spelling]` pair.
            let (part, parts): (_, Vec<&str>) = match item {
                Value::Array(pair) if pair.len() == 2 => {
                    (&pair[0], pair[1].as_str().into_iter().collect())
                }
                _ => (
                    &item["reading"],
                    item["accepted"]
                        .as_array()
                        .ok_or("Missing labels")?
                        .iter()
                        .filter_map(Value::as_str)
                        .collect(),
                ),
            };
            reading += part.as_str().ok_or("Missing reading")?;
            if parts.is_empty() {
                return Err("Missing labels".into());
            }
            accepted = accepted
                .iter()
                .flat_map(|a| parts.iter().map(move |p| format!("{a}{p}")))
                .take(64)
                .collect();
        }
        output.push((reading, accepted));
    }
    Ok(output.into_iter().step_by(every).collect())
}

/// One search, timed, with the room it took.
struct Searched {
    milliseconds: f64,
    nodes: usize,
    found: Result<(Vec<String>, Vec<Alternative>), String>,
    fallback: Option<String>,
}

fn search(engine: &mut Engine, chosen: EngineChoice, reading: &str) -> Result<Searched, String> {
    engine.peak_nodes = 0;
    let start = Instant::now();
    let mut route = v2::Route::new(chosen, None)?;
    let found = v2::search(engine, reading, &v2::Fields::default(), 100, &mut route);
    let milliseconds = start.elapsed().as_secs_f64() * 1000.0;
    // Whether v1 answered in place of v2; then it is not v2 that was measured.
    let mut noted = json!({});
    route.annotate(&mut noted);
    Ok(Searched {
        milliseconds,
        nodes: engine.peak_nodes,
        found,
        fallback: noted["fallback"].as_str().map(str::to_owned),
    })
}

fn hits(candidates: &[String], accepted: &[String]) -> [bool; 3] {
    [1, 10, 100].map(|k| {
        candidates
            .iter()
            .take(k)
            .any(|c| accepted.iter().any(|a| a == c))
    })
}

fn surfaces(alternatives: &[Alternative]) -> Vec<&str> {
    alternatives.iter().map(|a| a.surface.as_str()).collect()
}

/// A failure is kept in the row; only a beam search must not fail.
fn outcome(engine: &Engine, searched: &Searched, pools: bool) -> Result<Value, String> {
    let mut row = json!({"milliseconds": searched.milliseconds, "nodes": searched.nodes});
    if let Some(reason) = &searched.fallback {
        row["fallback"] = reason.as_str().into();
    }
    match &searched.found {
        Ok((candidates, alternatives)) => {
            row["candidates"] = json!(candidates);
            if pools {
                row["pool"] = json!(surfaces(alternatives));
            }
            row["reduced"] = engine.diagnosis.reduced.into();
            row["widened"] = engine.widened.into();
        }
        Err(e) if engine.exactness != Exactness::Beam => row["error"] = e.as_str().into(),
        Err(e) => return Err(e.clone()),
    }
    Ok(row)
}

/// Measures `texts` in `scenario`; the rows and what they add up to.
pub fn measure(
    engine: &mut Engine,
    chosen: EngineChoice,
    scenario: Scenario,
    texts: &[(String, Vec<String>)],
    pools: bool,
) -> Result<Value, String> {
    let mut rows = Vec::new();
    let mut counts = [0usize; 3];
    for (reading, accepted) in texts {
        let chars: Vec<char> = reading.chars().collect();
        engine.forget();
        let mut row = json!({"reading": reading, "accepted": accepted, "chars": chars.len()});
        let last = match scenario {
            Scenario::Cold => {
                let cold = search(engine, chosen, reading)?;
                outcome(engine, &cold, pools)?
            }
            Scenario::Whole => {
                let cold = search(engine, chosen, reading)?;
                let cold_row = outcome(engine, &cold, pools)?;
                let warm = search(engine, chosen, reading)?;
                let warm_row = outcome(engine, &warm, false)?;
                // The cache must change the time only, never the answer.
                row["same_when_warm"] = (cold_row["candidates"] == warm_row["candidates"]).into();
                row["warm_milliseconds"] = warm.milliseconds.into();
                cold_row
            }
            Scenario::Typing => {
                let mut prefixes = Vec::new();
                for end in 1..=chars.len() {
                    let prefix: String = chars[..end].iter().collect();
                    let searched = search(engine, chosen, &prefix)?;
                    let mut one = outcome(engine, &searched, pools)?;
                    one["chars"] = end.into();
                    if end < chars.len() {
                        // Only the pool is compared for a prefix, which has no answer.
                        one.as_object_mut().unwrap().remove("candidates");
                    }
                    prefixes.push(one);
                }
                let last = prefixes.pop().unwrap_or_default();
                row["prefixes"] = prefixes.into();
                last
            }
        };
        for (key, value) in last.as_object().into_iter().flatten() {
            row[key] = value.clone();
        }
        if let Some(candidates) = row["candidates"].as_array() {
            let candidates: Vec<String> = candidates
                .iter()
                .filter_map(|c| c.as_str().map(str::to_owned))
                .collect();
            for (i, hit) in hits(&candidates, accepted).iter().enumerate() {
                counts[i] += usize::from(*hit);
            }
        }
        rows.push(row);
    }
    Ok(json!({
        "scenario": match scenario { Scenario::Whole => "whole", Scenario::Cold => "cold", Scenario::Typing => "typing" },
        "engine": chosen.name(),
        "exactness": match engine.exactness {
            Exactness::Beam => "beam".to_owned(),
            Exactness::Reference(k) => format!("reference {k}"),
            #[cfg(test)]
            Exactness::Every(k) => format!("every {k}"),
        },
        "beam": engine.beam,
        "pool": engine.pool,
        "adaptive": {
            "margin": engine.adaptive.margin, "floor": engine.adaptive.floor,
            "pool_margin": engine.adaptive.pool_margin, "pool_floor": engine.adaptive.pool_floor,
            "cutoff": engine.adaptive.cutoff, "cutoff_floor": engine.adaptive.cutoff_floor,
        },
        "counts": counts,
        "texts": rows.len(),
        "results": rows,
    }))
}

/// The most memory the process has held, in bytes, where the system says so.
fn peak_resident_bytes() -> Option<u64> {
    #[cfg(unix)]
    {
        #[repr(C)]
        struct Usage {
            times: [i64; 4],
            most_resident: i64,
            rest: [i64; 13],
        }
        extern "C" {
            fn getrusage(who: i32, usage: *mut Usage) -> i32;
        }
        let mut usage = Usage {
            times: [0; 4],
            most_resident: 0,
            rest: [0; 13],
        };
        // SAFETY: `Usage` has the size and layout of `struct rusage` on 64-bit
        // Unix: two `timeval`s of 16 bytes, then 14 `long`s. 0 is RUSAGE_SELF.
        if unsafe { getrusage(0, &mut usage) } != 0 {
            return None;
        }
        // macOS counts bytes, Linux kilobytes.
        let unit = if cfg!(target_os = "macos") { 1 } else { 1024 };
        u64::try_from(usage.most_resident).ok().map(|v| v * unit)
    }
    #[cfg(not(unix))]
    None
}

/// `--search-bench <corpus>`: measures and writes one run.
pub fn run(
    engine: &mut Engine,
    chosen: EngineChoice,
    args: &[String],
    corpus: &str,
) -> Result<(), String> {
    let number = |flag: &str, default: usize| -> Result<usize, String> {
        argument(args, flag).map_or(Ok(default), |v| {
            v.parse().map_err(|_| format!("Invalid {flag}"))
        })
    };
    let scenario = match argument(args, "--scenario").as_deref() {
        None | Some("whole") => Scenario::Whole,
        Some("typing") => Scenario::Typing,
        Some("cold") => Scenario::Cold,
        Some(_) => return Err("--scenario is whole, cold or typing".into()),
    };
    let items: Vec<Value> = serde_json::from_slice(&fs::read(corpus).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let texts = texts(&items, number("--join", 1)?, number("--every", 1)?)?;
    if texts.is_empty() {
        return Err("Empty corpus".into());
    }
    let output = argument(args, "--output").ok_or("--output required")?;
    if Path::new(&output).exists() {
        return Err("Refusing overwrite".into());
    }
    let pools = args.iter().any(|a| a == "--trace-pool");
    let mut report = measure(engine, chosen, scenario, &texts, pools)?;
    report["peak_resident_bytes"] = peak_resident_bytes().into();
    report["node_bytes"] = std::mem::size_of::<crate::Node>().into();
    eprintln!("{} texts: {}", texts.len(), report["counts"]);
    fs::write(output, serde_json::to_vec(&report).unwrap()).map_err(|e| e.to_string())
}

/// The value at `share` of sorted values, the nearest rank above.
pub fn percentile(sorted: &[f64], share: f64) -> f64 {
    sorted
        .get(((sorted.len() as f64 * share).ceil() as usize).saturating_sub(1))
        .copied()
        .unwrap_or(0.0)
}

fn strings(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// What a run lost against the reference, over the texts both answered.
#[derive(Debug, Default, PartialEq)]
pub struct Loss {
    /// Searches compared, and those the reference had no room for.
    pub compared: usize,
    pub unanswered: usize,
    /// Accepted spellings in the reference's best `depth` but not in the pool.
    pub answers: usize,
    /// Any spelling in the reference's best `depth` but not in the pool.
    pub spellings: usize,
    pub of_spellings: usize,
    /// Searches whose best spelling is not the reference's best.
    pub other_best: usize,
}

/// Compares the pools of one text or prefix; `accepted` is empty for a prefix.
pub fn lose(loss: &mut Loss, reference: &Value, run: &Value, accepted: &[&str], depth: usize) {
    if reference.get("error").is_some() || run.get("error").is_some() {
        loss.unanswered += 1;
        return;
    }
    let exact = strings(&reference["pool"]);
    let pool = strings(&run["pool"]);
    loss.compared += 1;
    loss.other_best += usize::from(exact.first() != pool.first());
    for spelling in exact.iter().take(depth) {
        let missing = !pool.contains(spelling);
        loss.of_spellings += 1;
        loss.spellings += usize::from(missing);
        loss.answers += usize::from(missing && accepted.contains(spelling));
    }
}

fn bucket(chars: usize) -> &'static str {
    match chars {
        0..=8 => "1-8",
        9..=12 => "9-12",
        13..=16 => "13-16",
        17..=32 => "17-32",
        _ => "33+",
    }
}

/// p50 and p95 of each group of times, groups in order.
fn spread(groups: &[(&str, Vec<f64>)]) -> Value {
    let mut output = serde_json::Map::new();
    for (name, times) in groups {
        let mut sorted = times.clone();
        sorted.sort_by(f64::total_cmp);
        output.insert(
            (*name).into(),
            json!({"n": sorted.len(), "p50": percentile(&sorted, 0.5), "p95": percentile(&sorted, 0.95), "max": percentile(&sorted, 1.0)}),
        );
    }
    output.into()
}

fn grouped(times: Vec<(usize, f64)>) -> Vec<(&'static str, Vec<f64>)> {
    let mut groups: Vec<(&str, Vec<f64>)> = ["1-8", "9-12", "13-16", "17-32", "33+"]
        .iter()
        .map(|n| (*n, Vec::new()))
        .collect();
    let mut all = Vec::new();
    for (chars, ms) in times {
        let name = bucket(chars);
        groups.iter_mut().find(|g| g.0 == name).unwrap().1.push(ms);
        all.push(ms);
    }
    groups.retain(|g| !g.1.is_empty());
    groups.insert(0, ("all", all));
    groups
}

/// Sums up one run, and against `reference` when given.
pub fn summarize(run: &Value, reference: Option<&Value>, depth: usize) -> Value {
    let rows = run["results"].as_array().cloned().unwrap_or_default();
    let by_reading: HashMap<&str, &Value> = reference
        .and_then(|r| r["results"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|r| Some((r["reading"].as_str()?, r)))
        .collect();
    let (mut first, mut later, mut nodes) = (Vec::new(), Vec::new(), Vec::new());
    let (mut whole, mut prefix) = (Loss::default(), Loss::default());
    let (mut errors, mut fallbacks, mut reduced, mut widened, mut changed) = (0, 0, 0, 0, 0);
    let mut counts = [0usize; 3];
    let mut note = |row: &Value| {
        errors += usize::from(row.get("error").is_some());
        fallbacks += usize::from(row.get("fallback").is_some());
        reduced += usize::from(row["reduced"] == true);
        widened += usize::from(row["widened"] == true);
    };
    for row in &rows {
        let chars = row["chars"].as_u64().unwrap_or(0) as usize;
        let accepted = strings(&row["accepted"]);
        note(row);
        let candidates: Vec<String> = strings(&row["candidates"])
            .into_iter()
            .map(str::to_owned)
            .collect();
        let accepted_owned: Vec<String> = accepted.iter().map(|a| (*a).to_owned()).collect();
        for (i, hit) in hits(&candidates, &accepted_owned).iter().enumerate() {
            counts[i] += usize::from(*hit);
        }
        changed += usize::from(row["same_when_warm"] == false);
        nodes.push(row["nodes"].as_f64().unwrap_or(0.0));
        let ms = row["milliseconds"].as_f64().unwrap_or(0.0);
        if row.get("prefixes").is_none() {
            first.push((chars, ms));
        }
        if let Some(warm) = row["warm_milliseconds"].as_f64() {
            later.push((chars, warm));
        }
        let own = by_reading.get(row["reading"].as_str().unwrap_or(""));
        if let Some(exact) = own {
            lose(&mut whole, exact, row, &accepted, depth);
        }
        if let Some(prefixes) = row["prefixes"].as_array() {
            // Typing: each key's search, the last one being the whole text.
            let exact_prefixes = own.and_then(|r| r["prefixes"].as_array());
            for (i, p) in prefixes.iter().enumerate() {
                note(p);
                nodes.push(p["nodes"].as_f64().unwrap_or(0.0));
                later.push((i + 1, p["milliseconds"].as_f64().unwrap_or(0.0)));
                if let Some(exact) = exact_prefixes.and_then(|e| e.get(i)) {
                    lose(&mut prefix, exact, p, &[], depth);
                }
            }
            later.push((chars, ms));
        }
    }
    nodes.sort_by(f64::total_cmp);
    let loss = |l: &Loss| {
        json!({"compared": l.compared, "unanswered": l.unanswered, "answers_lost": l.answers,
               "spellings_lost": l.spellings, "of_spellings": l.of_spellings, "other_best": l.other_best})
    };
    let typing = run["scenario"] == "typing";
    json!({
        "scenario": run["scenario"], "engine": run["engine"], "exactness": run["exactness"],
        "adaptive": run["adaptive"], "texts": rows.len(), "counts": counts,
        "errors": errors, "fallbacks": fallbacks, "reduced": reduced, "widened": widened,
        "changed_when_warm": changed,
        "cold": spread(&grouped(first)),
        (if typing { "per_key" } else { "warm" }): spread(&grouped(later)),
        "nodes": {"p50": percentile(&nodes, 0.5), "p95": percentile(&nodes, 0.95), "max": percentile(&nodes, 1.0)},
        "node_bytes": run["node_bytes"],
        "peak_resident_bytes": run["peak_resident_bytes"],
        "against_reference": reference.map(|_| json!({"depth": depth, "texts": loss(&whole), "prefixes": loss(&prefix)})),
    })
}

/// `search-compare [--reference <run>] [--depth N] <run>...`: prints the summary
/// of each run as JSON lines.
pub fn compare(args: &[String]) -> Result<(), String> {
    let read = |path: &str| -> Result<Value, String> {
        serde_json::from_slice(&fs::read(path).map_err(|e| format!("{path}: {e}"))?)
            .map_err(|e| e.to_string())
    };
    let reference = argument(args, "--reference")
        .map(|p| read(&p))
        .transpose()?;
    let depth =
        argument(args, "--depth").map_or(Ok(10), |v| v.parse().map_err(|_| "Invalid --depth"))?;
    let mut skip = false;
    let mut any = false;
    for arg in args {
        if std::mem::take(&mut skip) {
            continue;
        }
        if arg == "--reference" || arg == "--depth" {
            skip = true;
            continue;
        }
        let summary = summarize(&read(arg)?, reference.as_ref(), depth);
        println!("{}", json!({"run": arg, "summary": summary}));
        any = true;
    }
    if !any {
        return Err("search-compare [--reference <run>] [--depth N] <run>...".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reference::{tests::lattice, Adaptive};

    fn open() -> (crate::tests::Fixture, Engine) {
        let f = lattice();
        let e = Engine::open(
            &f.path,
            [1.0, 1.0, 1.0, 0.0, 0.0, 0.3, -0.8, 0.0, 0.0],
            32,
            100,
        )
        .unwrap();
        (f, e)
    }
    fn corpus() -> Vec<Value> {
        serde_json::from_str(
            r#"[{"reading":"かんじ","accepted":["漢字","感じ"]},{"reading":"じかん","accepted":["時間"]},
                {"reading":"かんじかん","accepted":["漢字間"]}]"#,
        )
        .unwrap()
    }

    #[test]
    fn long_texts_join_readings_and_spellings() {
        let texts = texts(&corpus(), 2, 1).unwrap();
        // The third text has no partner and is left out.
        assert_eq!(texts.len(), 1);
        assert_eq!(texts[0].0, "かんじじかん");
        assert_eq!(texts[0].1, ["漢字時間", "感じ時間"]);
        assert_eq!(super::texts(&corpus(), 1, 2).unwrap().len(), 2);
        assert!(super::texts(&corpus(), 0, 1).is_err());
        let pairs: Vec<Value> =
            serde_json::from_str(r#"[["かんじ","漢字"],["じかん","時間"]]"#).unwrap();
        assert_eq!(super::texts(&pairs, 2, 1).unwrap()[0].1, ["漢字時間"]);
    }

    #[test]
    fn whole_texts_answer_the_same_cold_and_warm() {
        let (_f, mut e) = open();
        let texts = texts(&corpus(), 1, 1).unwrap();
        let run = measure(&mut e, EngineChoice::V1, Scenario::Whole, &texts, true).unwrap();
        for row in run["results"].as_array().unwrap() {
            assert_eq!(row["same_when_warm"], true, "{row}");
            assert!(row["nodes"].as_u64().unwrap() > 1);
            assert!(!row["pool"].as_array().unwrap().is_empty());
        }
        let summary = summarize(&run, None, 10);
        assert_eq!(summary["counts"], run["counts"]);
        assert_eq!(summary["changed_when_warm"], 0);
        assert_eq!(summary["cold"]["all"]["n"], 3);
    }

    #[test]
    fn typing_searches_every_prefix_and_ends_with_the_whole_text() {
        let (_f, mut e) = open();
        let texts = texts(&corpus(), 1, 1).unwrap();
        let typed = measure(&mut e, EngineChoice::V1, Scenario::Typing, &texts, true).unwrap();
        let whole = measure(&mut e, EngineChoice::V1, Scenario::Whole, &texts, true).unwrap();
        let (typed_rows, whole_rows) = (
            typed["results"].as_array().unwrap(),
            whole["results"].as_array().unwrap(),
        );
        for (t, w) in typed_rows.iter().zip(whole_rows) {
            let n = t["chars"].as_u64().unwrap() as usize;
            let prefixes = t["prefixes"].as_array().unwrap();
            assert_eq!(prefixes.len(), n - 1);
            assert!(prefixes
                .iter()
                .enumerate()
                .all(|(i, p)| p["chars"] == i + 1));
            // What was typed before changes nothing of the answer.
            assert_eq!(t["candidates"], w["candidates"]);
            assert_eq!(t["pool"], w["pool"]);
        }
        assert_eq!(typed["counts"], whole["counts"]);
        assert_eq!(
            summarize(&typed, None, 10)["per_key"]["all"]["n"],
            3 + 3 + 5
        );
        // v2 answers the same, by itself.
        let v2 = measure(&mut e, EngineChoice::V2, Scenario::Typing, &texts, true).unwrap();
        for (a, b) in v2["results"].as_array().unwrap().iter().zip(typed_rows) {
            assert_eq!(a["pool"], b["pool"]);
            assert!(a.get("fallback").is_none());
        }
    }

    #[test]
    fn the_reference_loses_nothing_and_a_narrow_beam_is_caught() {
        let (_f, mut e) = open();
        let texts = vec![(
            "かんかんじかんかんじかんか".to_owned(),
            vec!["x".to_owned()],
        )];
        e.exactness = Exactness::Reference(100);
        let reference = measure(&mut e, EngineChoice::V1, Scenario::Typing, &texts, true).unwrap();
        let itself = summarize(&reference, Some(&reference), 100);
        assert_eq!(itself["against_reference"]["prefixes"]["spellings_lost"], 0);
        assert_eq!(itself["against_reference"]["texts"]["compared"], 1);
        e.exactness = Exactness::Beam;
        e.adaptive = Adaptive {
            margin: Some(1.0),
            floor: 2,
            pool_margin: None,
            pool_floor: 100,
            ..Adaptive::default()
        };
        let narrow = measure(&mut e, EngineChoice::V1, Scenario::Typing, &texts, true).unwrap();
        let against = summarize(&narrow, Some(&reference), 100);
        let lost = &against["against_reference"];
        assert!(
            lost["texts"]["spellings_lost"].as_u64().unwrap() > 0,
            "{lost}"
        );
        assert!(lost["prefixes"]["compared"].as_u64().unwrap() == 12);
    }

    #[test]
    fn losses_count_answers_among_spellings() {
        let mut loss = Loss::default();
        let exact = json!({"pool": ["a", "b", "c"]});
        lose(&mut loss, &exact, &json!({"pool": ["a", "c"]}), &["b"], 10);
        lose(
            &mut loss,
            &exact,
            &json!({"pool": ["c", "b", "a"]}),
            &["b"],
            2,
        );
        lose(
            &mut loss,
            &json!({"error": "Search resource limit"}),
            &json!({"pool": []}),
            &[],
            10,
        );
        assert_eq!(
            loss,
            Loss {
                compared: 2,
                unanswered: 1,
                answers: 1,
                spellings: 1,
                of_spellings: 5,
                other_best: 1
            }
        );
        assert_eq!(percentile(&[1.0, 2.0, 3.0, 4.0], 0.5), 2.0);
        assert_eq!(percentile(&[1.0, 2.0, 3.0, 4.0], 0.95), 4.0);
        assert_eq!(percentile(&[], 0.5), 0.0);
    }

    #[test]
    fn the_process_reports_its_peak_memory() {
        if cfg!(unix) {
            assert!(peak_resident_bytes().unwrap() > 1 << 20);
        }
    }
}
