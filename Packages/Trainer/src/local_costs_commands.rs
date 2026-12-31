//! The steps to a table of local costs (`local_costs.rs`):
//!
//!   local-costs-sentences --output NEW.json [--archive TATOEBA.tsv.bz2]
//!                [--sets DIRECTORY] [--count 0] [--seed 79]
//!       the training sentences
//!   local-costs-pools --set FILE.json --output NEW.json.gz [--profile FILE.json]
//!                [--search "--local-costs FILE"] [--limit 0] [--jobs 4]
//!       what the search finds for each
//!   local-costs-fit --train POOLS[,POOLS] --dev POOLS --output NEW.json
//!                [--temperature 1,3] [--l1 0,0.01] [--l2 1e-5,1e-4] [--cap 1.5,3]
//!                [--support 2,4] [--steps 200] [--rate 0.05]
//!       learn on TRAIN, choose the settings on DEV, write the table
//!
//! The training sentences are from Tatoeba, but none of the one in twenty that the
//! models never saw, so none of the development or hold-out sentences, and no reading
//! of those. The models saw these sentences, so their numbers look better here than on
//! new text; that makes the table smaller, not the measurement wrong. The hold-out set
//! is opened to keep its readings out, and for nothing else.
use crate::{
    arguments::Arguments,
    local_costs::{fit, Pools, Sentence, Settings, Vocabulary},
    manifest, Result,
};
use oreoreime_core::development::Search;
use oreoreime_quality::{
    bzip2, gzip, hash, object, paths,
    random::Random,
    sentences::{bare, having, is_kanji, is_left_out, read_items, spellings, variants},
    sentences::{Reader, VARIANTS},
    value::Value,
};
use serde::Deserialize;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    str::FromStr,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex,
    },
};

const ARCHIVE: &str = "build/data/raw/tatoeba-jpn-20261230.tsv.bz2";
const SETS: &str = "build/quality/sentences";
const DICTIONARY: &str = "build/data/engine/dictionary/manifest.json";
/// Candidates kept for each sentence, cheapest first; the right ones are always kept.
const KEPT: usize = 128;
/// The most that a file of pools may hold when it is unpacked.
const LARGEST: usize = 8 << 30;

fn said(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn digest(path: &Path) -> Result<String> {
    hash::file(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The readings of the sentences that the models saw, in an order by chance.
fn training(
    lines: &str,
    read: &mut dyn FnMut(&str) -> Result<String>,
    used: &HashSet<String>,
    seed: u64,
) -> Result<Vec<(String, String)>> {
    let mut held = BTreeMap::new();
    for line in lines.lines() {
        let text = line
            .split('\t')
            .nth(2)
            .ok_or("A line is no sentence of Tatoeba")?;
        let bare = bare(text);
        if is_left_out(&bare) || !bare.contains(is_kanji) {
            continue;
        }
        let reading = read(&bare)?;
        let typed = |c: char| matches!(c, 'ぁ'..='ゖ' | 'ー');
        if (4..=16).contains(&reading.chars().count())
            && reading.chars().all(typed)
            && !used.contains(&reading)
        {
            // Of sentences that are read alike, the first.
            held.entry(reading).or_insert(bare);
        }
    }
    let mut pairs: Vec<_> = held.into_iter().collect();
    Random::of_number(seed).shuffle(&mut pairs);
    Ok(pairs)
}

pub fn sentences(words: &[String]) -> Result<()> {
    let known = ["archive", "sets", "count", "seed", "output"];
    let given = Arguments::parse(words, &known)?;
    let (count, seed) = (given.number("count", 0)?, given.number("seed", 79)?);
    let root = paths::root().map_err(said)?;
    let output = paths::new(&root, &given.path("output")?).map_err(said)?;
    let archive = root.join(given.get("archive").unwrap_or(ARCHIVE));
    let sets = root.join(given.get("sets").unwrap_or(SETS));
    let (mut used, mut written) = (HashSet::new(), HashSet::new());
    for name in ["development.json", "holdout.json"] {
        let place = paths::compared(&sets.join(name)).map_err(said)?;
        for item in read_items(&place).map_err(said)? {
            used.insert(item.reading);
            written.insert(item.surface);
        }
    }
    let packed = std::fs::read(&archive).map_err(|e| format!("{}: {e}", archive.display()))?;
    let lines = String::from_utf8(bzip2::unpacked(&packed).map_err(said)?);
    let lines = lines.map_err(|_| "The archive is not UTF-8")?;
    let mut reader = Reader::open(&root).map_err(said)?;
    let mut read = |text: &str| reader.read(text).map_err(said);
    let mut pairs = training(&lines, &mut read, &used, seed)?;
    if count > 0 {
        pairs.truncate(count);
    }
    if pairs.iter().any(|(_, sentence)| written.contains(sentence)) {
        return Err("A training sentence is among the left-out ones".into());
    }
    let rows = pairs.iter().map(|(r, s)| vec![r.as_str(), s.as_str()]);
    let rows = rows.collect::<Value>().line() + "\n";
    paths::put(&output, rows.as_bytes()).map_err(said)?;
    let report = object! {
        "sentences": pairs.len(), "output": output.display().to_string(),
        "archive_sha256": digest(&archive)?, "seed": seed as i64, "sha256": digest(&output)?,
    };
    println!("{}", report.line());
    Ok(())
}

fn rounded(value: f64, digits: usize) -> f64 {
    format!("{value:.digits$}").parse().unwrap_or(value)
}

/// The cheapest candidates of a sentence, their cost before any correction, and their
/// words.
fn pool(
    search: &mut Search,
    reading: &str,
    sentence: &str,
    right: &HashSet<String>,
) -> Result<Value> {
    let weights = search.weights(reading);
    let found = search.candidates(reading, true)?.into_iter();
    let mut scored: Vec<_> = found
        .map(|c| {
            let cost: f64 = c.numbers.iter().zip(weights).map(|(n, w)| n * w).sum();
            (cost, c.surface, c.words)
        })
        .collect();
    scored.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut place = 0;
    scored.retain(|(_, surface, _)| {
        place += 1;
        place <= KEPT || right.contains(surface)
    });
    let places = scored.iter().zip(0usize..);
    let places = places.filter(|((_, surface, _), _)| right.contains(surface));
    let places: Vec<usize> = places.map(|(_, at)| at).collect();
    let word = |(reading, surface, left): &(String, String, u16)| {
        Value::from(vec![
            reading.into(),
            surface.into(),
            Value::from(usize::from(*left)),
        ])
    };
    let candidate = |(cost, surface, words): &(f64, String, Vec<_>)| {
        let words: Value = words.iter().map(word).collect();
        Value::from(vec![rounded(*cost, 4).into(), Value::from(surface), words])
    };
    Ok(object! {
        "reading": reading, "sentence": sentence, "w0": weights[0],
        "candidates": scored.iter().map(candidate).collect::<Value>(),
        "right": places,
    })
}

pub fn pools(words: &[String]) -> Result<()> {
    let known = ["set", "output", "profile", "search", "limit", "jobs"];
    let given = Arguments::parse(words, &known)?;
    let root = paths::root().map_err(said)?;
    let output = paths::new(&root, &given.path("output")?).map_err(said)?;
    let set = paths::readable(&root, &given.path("set")?).map_err(said)?;
    let mut items = read_items(&set).map_err(said)?;
    if let limit @ 1.. = given.number("limit", 0)? {
        items.truncate(limit);
    }
    let table = variants(&root, &root.join(VARIANTS)).map_err(said)?;
    let approved = having(&table, &["approved"]);
    let profile = root.join(given.get("profile").unwrap_or("build/engine/profile.json"));
    let read = std::fs::read(&profile).map_err(|e| format!("{}: {e}", profile.display()))?;
    let profile = serde_json::from_slice(&read).map_err(said)?;
    let more = given.get("search").unwrap_or_default().split_whitespace();
    let more: Vec<String> = more.map(str::to_owned).collect();
    let (next, failed) = (AtomicUsize::new(0), AtomicBool::new(false));
    let found = Mutex::new(vec![None; items.len()]);
    let job = || -> Result<()> {
        let mut search = Search::open(&profile, &more)?;
        while !failed.load(Ordering::Relaxed) {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(at) else { break };
            let right = spellings(&item.surface, &approved);
            let pool = pool(&mut search, &item.reading, &item.surface, &right)?;
            found.lock().map_err(said)?[at] = Some((pool["right"].items().len() == 0, pool.line()));
            if at % 500 == 0 {
                eprintln!("{at}/{}", items.len());
            }
        }
        Ok(())
    };
    std::thread::scope(|scope| {
        let watched = || job().inspect_err(|_| failed.store(true, Ordering::Relaxed));
        let jobs = given.number("jobs", 4)?.clamp(1, 64);
        let running: Vec<_> = (0..jobs).map(|_| scope.spawn(watched)).collect();
        let ended = running.into_iter().map(|job| job.join());
        ended
            .map(|job| job.unwrap_or(Err("A search failed".into())))
            .collect::<Result<Vec<()>>>()
    })?;
    let found: Option<Vec<(bool, String)>> =
        found.into_inner().map_err(said)?.into_iter().collect();
    let found = found.ok_or("A sentence was not searched")?;
    let missing = found.iter().filter(|(missing, _)| *missing).count();
    let head = object! {
        "set": set.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        "set_sha256": digest(&set)?, "search": more,
        "program_sha256": manifest::program()?,
    };
    let mut text = head.line();
    // The sentences are many: they are not made one value first.
    text.truncate(text.len() - 1);
    text += ", \"sentences\": [";
    for (at, (_, line)) in found.iter().enumerate() {
        text += if at == 0 { "" } else { ", " };
        text += line;
    }
    text += "]}";
    let packed = gzip::packed(text.as_bytes()).map_err(said)?;
    paths::put(&output, &packed).map_err(said)?;
    let report = object! {
        "sentences": found.len(), "right_not_in_pool": missing,
        "output": output.display().to_string(),
    };
    println!("{}", report.line());
    Ok(())
}

#[derive(Deserialize)]
struct File {
    set_sha256: String,
    sentences: Vec<Sentence>,
}

fn load(path: &Path) -> Result<File> {
    let wrong = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let packed = std::fs::read(path).map_err(|e| wrong(&e))?;
    let text = gzip::unpacked(&packed, LARGEST).map_err(|e| wrong(&e))?;
    let file: File = serde_json::from_slice(&text).map_err(|e| wrong(&e))?;
    let whole = |s: &Sentence| {
        s.w0.is_finite()
            && s.candidates.iter().all(|(cost, ..)| cost.is_finite())
            && s.right.iter().all(|at| *at < s.candidates.len())
    };
    if !file.sentences.iter().all(whole) {
        return Err(wrong(&"a sentence is damaged"));
    }
    Ok(file)
}

fn list<T: FromStr>(given: &Arguments, name: &str, otherwise: &str) -> Result<Vec<T>> {
    let words = given.get(name).unwrap_or(otherwise).split(',');
    let numbers: Option<Vec<T>> = words.map(|word| word.parse().ok()).collect();
    numbers.ok_or(format!("--{name}: not numbers with commas between"))
}

/// All settings to try, the last ones changing first.
fn trials(given: &Arguments) -> Result<Vec<Settings>> {
    let (steps, rate) = (given.number("steps", 200)?, given.number("rate", 0.05)?);
    let mut found = Vec::new();
    let caps: Vec<f64> = list(given, "cap", "1.5,3")?;
    let supports: Vec<usize> = list(given, "support", "2,4")?;
    let l1s: Vec<f64> = list(given, "l1", "0,0.01")?;
    let l2s: Vec<f64> = list(given, "l2", "1e-5,1e-4")?;
    for temperature in list::<f64>(given, "temperature", "1,3")? {
        for &l1 in &l1s {
            for &l2 in &l2s {
                for &cap in &caps {
                    found.extend(supports.iter().map(|&support| Settings {
                        temperature,
                        l1,
                        l2,
                        cap,
                        support,
                        steps,
                        rate,
                    }));
                }
            }
        }
    }
    let sound = |s: &Settings| {
        s.temperature > 0.0 && s.l1 >= 0.0 && s.l2 >= 0.0 && s.cap > 0.0 && s.cap <= 10.0
    };
    match found.iter().all(sound) && rate > 0.0 {
        true => Ok(found),
        false => Err("A setting is out of bounds".into()),
    }
}

pub fn learn(words: &[String]) -> Result<()> {
    let known = [
        "train",
        "dev",
        "output",
        "temperature",
        "l1",
        "l2",
        "cap",
        "support",
        "steps",
        "rate",
    ];
    let given = Arguments::parse(words, &known)?;
    let settings = trials(&given)?;
    let root = paths::root().map_err(said)?;
    let output = paths::new(&root, &given.path("output")?).map_err(said)?;
    let (mut sentences, mut hashes) = (Vec::new(), Vec::new());
    for path in given.need("train")?.split(',').map(PathBuf::from) {
        let file = load(&path)?;
        sentences.extend(file.sentences);
        hashes.push(file.set_sha256);
    }
    let held = load(&given.path("dev")?)?;
    let mut vocabulary = Vocabulary::default();
    let counts = (sentences.len(), held.sentences.len());
    let train = Pools::new(sentences, &mut vocabulary, true);
    let dev = Pools::new(held.sentences, &mut vocabulary, false);
    if train.sentences() == 0 || dev.sentences() == 0 {
        return Err("No sentence has its answer among the candidates".into());
    }
    let support = train.support(vocabulary.len());
    let nothing = vec![0.0; vocabulary.len()];
    let before = |all: usize, pools: &Pools| {
        object! { "sentences": all, "usable": pools.sentences(), "first_before": pools.first(&nothing) }
    };
    let mut result = object! { "train": before(counts.0, &train), "dev": before(counts.1, &dev) };
    let mut tried = Vec::new();
    // The fewest words of the best on the development sentences.
    let (mut highest, mut best) = (None, None);
    for settings in settings {
        let costs = fit(&train, &support, settings)?;
        let words = costs.iter().filter(|cost| **cost != 0.0).count();
        let first = dev.first(&costs);
        let trial = object! {
            "temperature": settings.temperature, "l1": settings.l1, "l2": settings.l2,
            "cap": settings.cap, "support": settings.support, "words": words,
            "train_first": train.first(&costs), "dev_first": first,
        };
        eprintln!("{}", trial.line());
        tried.push(trial.clone());
        let order = Some((first, Reverse(words)));
        if order > highest {
            (highest, best) = (order, Some((settings, costs, trial)));
        }
    }
    let (settings, costs, trial) = best.ok_or("Nothing to try")?;
    result.set("chosen", trial);
    let mut words: Vec<_> = vocabulary.words().collect();
    words.sort();
    let words = words
        .into_iter()
        .filter_map(|((reading, surface, left), number)| {
            let cost = rounded(costs[number], 3);
            let row = vec![
                reading.into(),
                surface.into(),
                usize::from(*left).into(),
                Value::from(cost),
            ];
            (cost != 0.0).then_some(row)
        });
    let table = object! {
        "format": "oreoreime-local-costs-1",
        "description": "Corrections to the lexical cost of single dictionary words, added by the search (src/local_costs.rs).",
        "provenance": object! {
            "sentences": "Tatoeba Japanese sentences (CC BY 2.0 FR), none of the one in twenty left out for measuring; readings from the UniDic morphology dictionary in build/data/engine/orthography",
            "candidates": "the search and ranking of build/engine/profile.json over the dictionary in build/data/engine/dictionary",
            "dictionary_manifest_sha256": digest(&root.join(DICTIONARY))?,
            "training_set_sha256": hashes, "development_set_sha256": held.set_sha256,
            "holdout_used": false, "program": "Packages/Trainer local-costs-fit",
            "program_sha256": manifest::code(),
        },
        "settings": object! {
            "temperature": settings.temperature, "l1": settings.l1, "l2": settings.l2,
            "cap": settings.cap, "support": settings.support, "steps": settings.steps,
            "rate": settings.rate, "kept_candidates": KEPT,
        },
        "result": &result,
        "words": words.collect::<Value>(),
    };
    paths::put(&output, (table.pretty(1) + "\n").as_bytes()).map_err(said)?;
    result.set("trials", tried);
    result.set("output", output.display().to_string());
    result.set("sha256", digest(&output)?);
    println!("{}", result.line());
    Ok(())
}
