//! Weights of the cost contract (`v2::cost`, #79), learned from fixed pools of
//! candidates with known answers, by three losses compared:
//!
//!   cost-pools --set FILE.json --output NEW.json.gz [--profile FILE.json]
//!              [--from 0] [--count 0] [--jobs 4] [--words true]
//!       what the search and the character model find for each item
//!   cost-fit --train POOLS --select POOLS --output NEW.json [--profile FILE.json]
//!            [--measure NAME=POOLS,NAME=POOLS] [--strengths 0.0003,0.001,0.003,0.01,0.03]
//!       learn on TRAIN, choose each loss's setting on SELECT, report MEASURE
//!   cost-unseen --pools POOLS --training FILE.json --count N --output NEW.json
//!       the items whose answer has a word no training sentence has
//!
//! The losses, over the ten ranking weights (the search's nine and the neural
//! cost; `corrections` is 0 on every candidate here, so its weight cannot be
//! learned from these pools):
//!
//! - `base`: the present tuning of `long-weights`: a softmax over the pool, pulled
//!   back to the present weights by 0.003, scaled to their size, half the change.
//! - `structured`: the same softmax (a CRF over the fixed pool), all of the change,
//!   with the pull chosen on SELECT.
//! - `pairwise`: a logistic loss of the cheapest right candidate against each of
//!   the 32 cheapest others, with the pull chosen on SELECT.
//! - `search`: the softmax over the search's nine numbers only, from the search's
//!   own weights: the weights the search itself could prune with.
//!
//! Every right spelling of an item (the answer and its approved variants) is a
//! right candidate, whichever path made it: the loss is of the best of them, or
//! of all of them together. The other candidates are only compared with the right
//! ones; none is called wrong. Items whose answer is not in the pool teach nothing.
//! No chance is involved: the same pools give the same weights.
use crate::{arguments::Arguments, manifest, Result};
use oreoreime_core::development::{cost_contract, Search};
use oreoreime_quality::{
    gzip, hash, paths,
    sentences::{having, read_items, spellings, variants, VARIANTS},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex,
    },
};

const COUNT: usize = 10;
pub type Numbers = [f64; COUNT];
/// Candidates kept for each item, cheapest first; the right ones are always kept.
const KEPT: usize = 128;
/// The others a right candidate is compared with in the pairwise loss.
const RIVALS: usize = 32;
const STEPS: usize = 300;
const RATE: f64 = 0.05;
/// The pull and the share of `long-weights`.
const BASE_STRENGTH: f64 = 0.003;
const BASE_SHARE: f64 = 0.5;
const LARGEST: usize = 8 << 30;
const PROFILE: &str = "build/engine/profile.json";

fn said(error: impl std::fmt::Display) -> String {
    error.to_string()
}
fn digest(path: &Path) -> Result<String> {
    hash::file(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// What the search found for one item.
#[derive(Clone, Serialize, Deserialize)]
pub struct Pool {
    pub reading: String,
    pub sentence: String,
    /// Whether it is ranked with `long_weights`.
    pub long: bool,
    pub candidates: Vec<(Numbers, String)>,
    pub right: Vec<usize>,
    /// The dictionary words of the cheapest right candidate, when asked for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<String>,
}

fn cost(numbers: &Numbers, weights: &Numbers, dims: usize) -> f64 {
    numbers[..dims]
        .iter()
        .zip(&weights[..dims])
        .map(|(n, w)| n * w)
        .sum()
}

/// The place of the first right candidate in the order of WEIGHTS (ties by
/// spelling, as in the ranking), if the pool has one.
pub fn place(pool: &Pool, weights: &Numbers, dims: usize) -> Option<usize> {
    let costs: Vec<f64> = pool
        .candidates
        .iter()
        .map(|(n, _)| cost(n, weights, dims))
        .collect();
    let mut order: Vec<usize> = (0..costs.len()).collect();
    order.sort_by(|a, b| {
        costs[*a]
            .total_cmp(&costs[*b])
            .then_with(|| pool.candidates[*a].1.cmp(&pool.candidates[*b].1))
    });
    order.iter().position(|at| pool.right.contains(at))
}

/// How many items have a right candidate first, among the first 8, and at all.
pub fn measure(pools: &[Pool], weights: &Numbers, dims: usize) -> [usize; 3] {
    let mut counts = [0; 3];
    for pool in pools {
        if let Some(at) = place(pool, weights, dims) {
            counts[0] += usize::from(at == 0);
            counts[1] += usize::from(at < 8);
            counts[2] += 1;
        }
    }
    counts
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Loss {
    Softmax,
    Pairwise,
}

/// The loss of one pool and its slope, added to SUM.
pub fn slope(pool: &Pool, weights: &Numbers, dims: usize, loss: Loss, sum: &mut Numbers) -> f64 {
    let costs: Vec<f64> = pool
        .candidates
        .iter()
        .map(|(n, _)| cost(n, weights, dims))
        .collect();
    match loss {
        Loss::Softmax => {
            let least = costs.iter().copied().fold(f64::INFINITY, f64::min);
            let likely: Vec<f64> = costs.iter().map(|c| (least - c).exp()).collect();
            let all: f64 = likely.iter().sum();
            let answer: f64 = pool.right.iter().map(|at| likely[*at]).sum();
            for (d, s) in sum.iter_mut().enumerate().take(dims) {
                let mean = |places: &mut dyn Iterator<Item = usize>| -> f64 {
                    places
                        .map(|p| likely[p] * pool.candidates[p].0[d])
                        .sum::<f64>()
                };
                *s += mean(&mut pool.right.iter().copied()) / answer
                    - mean(&mut (0..likely.len())) / all;
            }
            -(answer / all).ln()
        }
        Loss::Pairwise => {
            let best = *pool
                .right
                .iter()
                .min_by(|a, b| costs[**a].total_cmp(&costs[**b]).then(a.cmp(b)))
                .expect("a pool with a right candidate");
            let rivals = rivals(pool, &costs);
            let count = rivals.len().max(1) as f64;
            let mut total = 0.0;
            for rival in rivals {
                let margin = costs[best] - costs[rival];
                // softplus(margin) and its slope, the sigmoid, without overflow.
                let (value, sigmoid) = if margin > 0.0 {
                    (
                        margin + (-margin).exp().ln_1p(),
                        1.0 / (1.0 + (-margin).exp()),
                    )
                } else {
                    (margin.exp().ln_1p(), margin.exp() / (1.0 + margin.exp()))
                };
                total += value / count;
                for (d, s) in sum.iter_mut().enumerate().take(dims) {
                    *s += sigmoid * (pool.candidates[best].0[d] - pool.candidates[rival].0[d])
                        / count;
                }
            }
            total
        }
    }
}

/// The cheapest candidates that are not right, by COSTS.
fn rivals(pool: &Pool, costs: &[f64]) -> Vec<usize> {
    let mut others: Vec<usize> = (0..costs.len())
        .filter(|at| !pool.right.contains(at))
        .collect();
    others.sort_by(|a, b| costs[*a].total_cmp(&costs[*b]).then(a.cmp(b)));
    others.truncate(RIVALS);
    others
}

fn size(weights: &Numbers, dims: usize) -> f64 {
    weights[..dims].iter().map(|w| w * w).sum::<f64>().sqrt()
}

/// Gradient steps from START, pulled back to it by STRENGTH, then scaled to its
/// size: later steps of the ranking use the costs themselves.
pub fn fit(pools: &[&Pool], start: &Numbers, dims: usize, loss: Loss, strength: f64) -> Numbers {
    let mut weights = *start;
    let usable: Vec<&&Pool> = pools.iter().filter(|p| !p.right.is_empty()).collect();
    let count = usable.len().max(1) as f64;
    for _ in 0..STEPS {
        let mut sum = [0.0; COUNT];
        for pool in &usable {
            slope(pool, &weights, dims, loss, &mut sum);
        }
        for d in 0..dims {
            weights[d] -= RATE * (sum[d] / count + strength * (weights[d] - start[d]));
        }
    }
    let scale = size(start, dims) / size(&weights, dims);
    let mut scaled = *start;
    for d in 0..dims {
        scaled[d] = weights[d] * scale;
    }
    scaled
}

fn shared(start: &Numbers, learned: &Numbers, share: f64) -> Numbers {
    std::array::from_fn(|d| (1.0 - share) * start[d] + share * learned[d])
}

fn rounded(weights: &Numbers) -> Numbers {
    weights.map(|w| format!("{w:.3}").parse().unwrap_or(w))
}

fn vector(value: &Value, name: &str) -> Result<Vec<f64>> {
    let list = value.as_array().ok_or(format!("{name}: not a list"))?;
    list.iter()
        .map(|v| v.as_f64().ok_or(format!("{name}: not numbers")))
        .collect()
}

/// The ranking weights of PROFILE, short and long, and the search's own.
fn weights_of(profile: &Value) -> Result<[Numbers; 4]> {
    let ten = |name: &str| -> Result<Numbers> {
        let found = vector(&profile[name], name)?;
        found
            .try_into()
            .map_err(|_| format!("{name}: not ten numbers"))
    };
    let arguments = profile["base_arguments"]
        .as_array()
        .ok_or("base_arguments")?;
    let search = |flag: &str| -> Result<Numbers> {
        let at = arguments
            .iter()
            .position(|a| a.as_str() == Some(flag))
            .ok_or(format!("{flag} is not in base_arguments"))?;
        let text = arguments
            .get(at + 1)
            .and_then(Value::as_str)
            .ok_or(flag.to_owned())?;
        let nine: Vec<f64> = serde_json::from_str(text).map_err(said)?;
        let mut numbers = [0.0; COUNT];
        if nine.len() != 9 {
            return Err(format!("{flag}: not nine numbers"));
        }
        numbers[..9].copy_from_slice(&nine);
        Ok(numbers)
    };
    Ok([
        ten("short_weights")?,
        ten("long_weights")?,
        search("--short-weights")?,
        search("--weights")?,
    ])
}

pub fn pools(words: &[String]) -> Result<()> {
    let known = ["set", "output", "profile", "from", "count", "jobs", "words"];
    let given = Arguments::parse(words, &known)?;
    let root = paths::root().map_err(said)?;
    let output = paths::new(&root, &given.path("output")?).map_err(said)?;
    let set = paths::readable(&root, &given.path("set")?).map_err(said)?;
    let mut items = read_items(&set).map_err(said)?;
    let from: usize = given.number("from", 0)?;
    let count: usize = given.number("count", 0)?;
    items = items.into_iter().skip(from).collect();
    if count > 0 {
        items.truncate(count);
    }
    let with_words = given.get("words") == Some("true");
    let table = variants(&root, &root.join(VARIANTS)).map_err(said)?;
    let approved = having(&table, &["approved"]);
    let profile_path = root.join(given.get("profile").unwrap_or(PROFILE));
    let read =
        std::fs::read(&profile_path).map_err(|e| format!("{}: {e}", profile_path.display()))?;
    let profile: Value = serde_json::from_slice(&read).map_err(said)?;
    let long = weights_of(&profile)?[1];
    let (next, failed) = (AtomicUsize::new(0), AtomicBool::new(false));
    let found = Mutex::new(vec![None; items.len()]);
    let job = || -> Result<()> {
        let mut search = Search::open(&profile, &[])?;
        while !failed.load(Ordering::Relaxed) {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(at) else { break };
            let right: HashSet<String> = spellings(&item.surface, &approved);
            let weights = search.weights(&item.reading);
            let mut scored: Vec<_> = search
                .candidates(&item.reading, with_words)?
                .into_iter()
                .map(|c| (cost(&c.numbers, &weights, COUNT), c))
                .collect();
            scored.sort_by(|a, b| {
                a.0.total_cmp(&b.0)
                    .then_with(|| a.1.surface.cmp(&b.1.surface))
            });
            let mut kept = 0;
            scored.retain(|(_, c)| {
                kept += 1;
                kept <= KEPT || right.contains(&c.surface)
            });
            let places: Vec<usize> = (0..scored.len())
                .filter(|at| right.contains(&scored[*at].1.surface))
                .collect();
            let words = match places.first() {
                Some(first) if with_words => {
                    scored[*first].1.words.iter().map(|w| w.1.clone()).collect()
                }
                _ => Vec::new(),
            };
            let pool = Pool {
                reading: item.reading.clone(),
                sentence: item.surface.clone(),
                long: weights == long,
                candidates: scored
                    .into_iter()
                    .map(|(_, c)| (c.numbers, c.surface))
                    .collect(),
                right: places,
                words,
            };
            found.lock().map_err(said)?[at] = Some(pool);
            if at % 1000 == 0 {
                eprintln!("{at}/{}", items.len());
            }
        }
        Ok(())
    };
    std::thread::scope(|scope| {
        let watched = || job().inspect_err(|_| failed.store(true, Ordering::Relaxed));
        let jobs = given.number("jobs", 4)?.clamp(1, 64);
        let running: Vec<_> = (0..jobs).map(|_| scope.spawn(watched)).collect();
        running
            .into_iter()
            .map(|job| job.join().unwrap_or(Err("A search failed".into())))
            .collect::<Result<Vec<()>>>()
    })?;
    let found: Option<Vec<Pool>> = found.into_inner().map_err(said)?.into_iter().collect();
    let found = found.ok_or("An item was not searched")?;
    let missing = found.iter().filter(|p| p.right.is_empty()).count();
    let (contract, fingerprint) = cost_contract();
    let file = json!({
        "set": set.file_name().unwrap_or_default().to_string_lossy(),
        "set_sha256": digest(&set)?, "from": from, "count": found.len(),
        "profile_sha256": digest(&profile_path)?, "program_sha256": manifest::program()?,
        "contract": contract, "contract_fingerprint": fingerprint, "kept": KEPT,
        "pools": found,
    });
    let packed = gzip::packed(&serde_json::to_vec(&file).map_err(said)?).map_err(said)?;
    paths::put(&output, &packed).map_err(said)?;
    println!(
        "{}",
        json!({"items": file["count"], "right_not_in_pool": missing, "sha256": digest(&output)?})
    );
    Ok(())
}

#[derive(Deserialize)]
struct File {
    set: String,
    set_sha256: String,
    contract_fingerprint: String,
    pools: Vec<Pool>,
}

fn load(path: &Path) -> Result<(File, String)> {
    let wrong = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let packed = std::fs::read(path).map_err(|e| wrong(&e))?;
    let text = gzip::unpacked(&packed, LARGEST).map_err(|e| wrong(&e))?;
    let file: File = serde_json::from_slice(&text).map_err(|e| wrong(&e))?;
    let whole = |p: &Pool| {
        p.candidates
            .iter()
            .all(|(n, _)| n.iter().all(|v| v.is_finite()))
            && p.right.iter().all(|at| *at < p.candidates.len())
    };
    if !file.pools.iter().all(whole) {
        return Err(wrong(&"a pool is damaged"));
    }
    if file.contract_fingerprint != cost_contract().1 {
        return Err(wrong(&"made under another cost contract"));
    }
    Ok((file, digest(path)?))
}

fn report(counts: [usize; 3], all: usize) -> Value {
    json!({"items": all, "top1": counts[0], "top8": counts[1], "in_pool": counts[2]})
}

pub fn learn(words: &[String]) -> Result<()> {
    let known = [
        "train",
        "select",
        "output",
        "profile",
        "measure",
        "strengths",
    ];
    let given = Arguments::parse(words, &known)?;
    let root = paths::root().map_err(said)?;
    let output = paths::new(&root, &given.path("output")?).map_err(said)?;
    let profile_path = root.join(given.get("profile").unwrap_or(PROFILE));
    let read =
        std::fs::read(&profile_path).map_err(|e| format!("{}: {e}", profile_path.display()))?;
    let profile: Value = serde_json::from_slice(&read).map_err(said)?;
    let [short, long, search_short, search_long] = weights_of(&profile)?;
    let strengths: Vec<f64> = given
        .get("strengths")
        .unwrap_or("0.0003,0.001,0.003,0.01,0.03")
        .split(',')
        .map(|s| s.parse().map_err(|_| "--strengths: not numbers"))
        .collect::<std::result::Result<_, _>>()?;
    if strengths.iter().any(|s| !(s.is_finite() && *s >= 0.0)) {
        return Err("--strengths: out of bounds".into());
    }
    let (train, train_sha) = load(&given.path("train")?)?;
    let (select, select_sha) = load(&given.path("select")?)?;
    if train.set_sha256 == select.set_sha256 {
        // Parts of one set: they must not share an item.
        let seen: HashSet<&str> = train.pools.iter().map(|p| p.reading.as_str()).collect();
        if select
            .pools
            .iter()
            .any(|p| seen.contains(p.reading.as_str()))
        {
            return Err("TRAIN and SELECT share an item".into());
        }
    }
    let mut measured = Vec::new();
    for pair in given
        .get("measure")
        .unwrap_or_default()
        .split(',')
        .filter(|s| !s.is_empty())
    {
        let (name, path) = pair.split_once('=').ok_or("--measure: NAME=POOLS")?;
        let (file, sha) = load(Path::new(path))?;
        measured.push((name.to_owned(), file, sha));
    }
    let class = |pools: &[Pool], long: bool| -> Vec<Pool> {
        pools.iter().filter(|p| p.long == long).cloned().collect()
    };
    let mut methods = serde_json::Map::new();
    let all = |weights: &[Numbers; 2], dims: usize, pools: &[Pool]| -> Value {
        let (s, l) = (class(pools, false), class(pools, true));
        let (a, b) = (
            measure(&s, &weights[0], dims),
            measure(&l, &weights[1], dims),
        );
        report(std::array::from_fn(|i| a[i] + b[i]), pools.len())
    };
    let trials: [(&str, Loss, usize, bool); 4] = [
        ("base", Loss::Softmax, COUNT, false),
        ("structured", Loss::Softmax, COUNT, true),
        ("pairwise", Loss::Pairwise, COUNT, true),
        ("search", Loss::Softmax, 9, true),
    ];
    let present = |dims: usize| {
        if dims == 9 {
            [search_short, search_long]
        } else {
            [short, long]
        }
    };
    for (dims, name) in [(COUNT, "present"), (9, "present-search")] {
        let weights = present(dims);
        let mut entry = json!({
            "short": weights[0][..dims], "long": weights[1][..dims],
            "train": all(&weights, dims, &train.pools), "select": all(&weights, dims, &select.pools),
        });
        for (set, file, _) in &measured {
            entry[set] = all(&weights, dims, &file.pools);
        }
        methods.insert(name.into(), entry);
    }
    for (name, loss, dims, choose) in trials {
        let start = present(dims);
        let mut chosen = start;
        let mut settings = Vec::new();
        for (c, is_long) in [(0, false), (1, true)] {
            let fitted = class(&train.pools, is_long);
            let refs: Vec<&Pool> = fitted.iter().collect();
            let held = class(&select.pools, is_long);
            let tried = if choose {
                strengths.clone()
            } else {
                vec![BASE_STRENGTH]
            };
            let mut best: Option<(usize, f64, Numbers)> = None;
            let mut seen = Vec::new();
            for strength in tried {
                let mut learned = fit(&refs, &start[c], dims, loss, strength);
                if !choose {
                    learned = shared(&start[c], &learned, BASE_SHARE);
                }
                let learned = rounded(&learned);
                let first = measure(&held, &learned, dims)[0];
                seen.push(json!({"strength": strength, "select_top1": first}));
                // The most right first; of equals, the strongest pull, nearest the present.
                if best
                    .as_ref()
                    .is_none_or(|(f, s, _)| first > *f || (first == *f && strength > *s))
                {
                    best = Some((first, strength, learned));
                }
            }
            let (_, strength, learned) = best.ok_or("No strength to try")?;
            chosen[c] = learned;
            settings.push(json!({
                "class": if is_long { "long" } else { "short" }, "strength": strength,
                "tried": seen, "train_items": fitted.len(),
                "train_usable": fitted.iter().filter(|p| !p.right.is_empty()).count(),
            }));
        }
        let mut entry = json!({
            "loss": format!("{loss:?}"), "dimensions": dims, "settings": settings,
            "share": if choose { 1.0 } else { BASE_SHARE },
            "short": chosen[0][..dims], "long": chosen[1][..dims],
            "train": all(&chosen, dims, &train.pools), "select": all(&chosen, dims, &select.pools),
        });
        for (set, file, _) in &measured {
            entry[set] = all(&chosen, dims, &file.pools);
        }
        eprintln!("{name}: {}", entry["select"]);
        methods.insert(name.into(), entry);
    }
    let (contract, fingerprint) = cost_contract();
    let result = json!({
        "format": "oreoreime-cost-weights-1",
        "contract": contract, "contract_fingerprint": fingerprint,
        "data": {
            "train": {"set": train.set, "set_sha256": train.set_sha256, "pools_sha256": train_sha},
            "select": {"set": select.set, "set_sha256": select.set_sha256, "pools_sha256": select_sha},
            "measured": measured.iter().map(|(n, f, s)| json!({"name": n, "set": f.set, "set_sha256": f.set_sha256, "pools_sha256": s})).collect::<Vec<_>>(),
            "profile_sha256": digest(&profile_path)?,
        },
        "settings": {"steps": STEPS, "rate": RATE, "rivals": RIVALS, "kept": KEPT,
            "base": {"strength": BASE_STRENGTH, "share": BASE_SHARE}, "strengths": strengths},
        "code_sha256": manifest::code(), "program_sha256": manifest::program()?,
        "methods": methods,
    });
    manifest::write_new(&output, &result)?;
    println!(
        "{}",
        serde_json::to_string(&result["methods"]).map_err(said)?
    );
    Ok(())
}

/// Items whose answer has a dictionary word with kanji that none of the first
/// COUNT sentences of TRAINING contains: words the weights never saw in training.
pub fn unseen(words: &[String]) -> Result<()> {
    let known = ["pools", "training", "count", "output"];
    let given = Arguments::parse(words, &known)?;
    let root = paths::root().map_err(said)?;
    let output = paths::new(&root, &given.path("output")?).map_err(said)?;
    let training = paths::readable(&root, &given.path("training")?).map_err(said)?;
    let count: usize = given.number("count", 0)?;
    let mut sentences = read_items(&training).map_err(said)?;
    if count > 0 {
        sentences.truncate(count);
    }
    let (file, sha) = load(&given.path("pools")?)?;
    let chosen = chosen_unseen(&file.pools, sentences.iter().map(|s| s.surface.as_str()));
    let rows: Vec<Value> = chosen
        .iter()
        .map(|p| json!([p.reading, p.sentence]))
        .collect();
    paths::put(
        &output,
        (serde_json::to_string(&rows).map_err(said)? + "\n").as_bytes(),
    )
    .map_err(said)?;
    println!(
        "{}",
        json!({"items": file.pools.len(), "unseen": rows.len(), "pools_sha256": sha,
               "training_sha256": digest(&training)?, "training_count": sentences.len(),
               "output_sha256": digest(&output)?})
    );
    Ok(())
}

pub fn chosen_unseen<'a, 'b>(
    pools: &'a [Pool],
    training: impl Iterator<Item = &'b str>,
) -> Vec<&'a Pool> {
    let text: String = training.collect::<Vec<_>>().join("\n");
    let kanji = |c: char| ('\u{3400}'..='\u{9fff}').contains(&c);
    pools
        .iter()
        .filter(|p| {
            p.words
                .iter()
                .any(|w| w.chars().any(kanji) && !text.contains(w.as_str()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool(candidates: &[([f64; 2], &str)], right: &[usize]) -> Pool {
        Pool {
            reading: "よみ".into(),
            sentence: "読み".into(),
            long: false,
            candidates: candidates
                .iter()
                .map(|(n, s)| {
                    let mut numbers = [0.0; COUNT];
                    numbers[..2].copy_from_slice(n);
                    (numbers, s.to_string())
                })
                .collect(),
            right: right.to_vec(),
            words: Vec::new(),
        }
    }
    fn start() -> Numbers {
        let mut w = [0.0; COUNT];
        w[0] = 1.0;
        w[1] = 1.0;
        w
    }

    #[test]
    fn the_slope_is_that_of_the_loss() {
        let p = pool(
            &[
                ([1.0, 3.0], "あ"),
                ([2.0, 1.0], "い"),
                ([0.5, 2.5], "う"),
                ([3.0, 0.2], "え"),
            ],
            &[1, 2],
        );
        let w = {
            let mut w = start();
            w[0] = 0.7;
            w[1] = 1.3;
            w
        };
        for loss in [Loss::Softmax, Loss::Pairwise] {
            let mut sum = [0.0; COUNT];
            let value = slope(&p, &w, COUNT, loss, &mut sum);
            for d in 0..2 {
                let mut moved = w;
                moved[d] += 1e-6;
                let mut ignored = [0.0; COUNT];
                let numeric = (slope(&p, &moved, COUNT, loss, &mut ignored) - value) / 1e-6;
                assert!(
                    (numeric - sum[d]).abs() < 1e-4,
                    "{loss:?} {d} {numeric} {}",
                    sum[d]
                );
            }
        }
    }

    #[test]
    fn every_right_spelling_counts_and_others_are_only_compared() {
        // Two right spellings: the softmax loss is of both together.
        let p = pool(
            &[([1.0, 0.0], "あ"), ([1.0, 0.0], "い"), ([1.0, 0.0], "う")],
            &[0, 1],
        );
        let mut sum = [0.0; COUNT];
        let value = slope(&p, &start(), COUNT, Loss::Softmax, &mut sum);
        assert!((value - (1.5f64).ln()).abs() < 1e-12);
        // The answer gets cheaper by learning; a pool without one teaches nothing.
        let p = pool(&[([1.0, 3.0], "あ"), ([2.0, 1.0], "い")], &[0]);
        let none = pool(&[([5.0, 0.0], "か"), ([0.0, 5.0], "き")], &[]);
        for loss in [Loss::Softmax, Loss::Pairwise] {
            let learned = fit(&[&p, &none], &start(), COUNT, loss, 0.0);
            assert_eq!(place(&p, &learned, COUNT), Some(0), "{loss:?}");
            assert!((size(&learned, COUNT) - size(&start(), COUNT)).abs() < 1e-9);
            let alone = fit(&[&none], &start(), COUNT, loss, 0.0);
            assert_eq!(alone, start());
        }
    }

    #[test]
    fn places_and_counts_break_ties_by_spelling() {
        let p = pool(
            &[([1.0, 0.0], "い"), ([1.0, 0.0], "あ"), ([2.0, 0.0], "う")],
            &[0],
        );
        assert_eq!(place(&p, &start(), COUNT), Some(1));
        let q = pool(&[([1.0, 0.0], "い")], &[]);
        assert_eq!(measure(&[p, q], &start(), COUNT), [0, 1, 1]);
    }

    #[test]
    fn the_search_dimensions_leave_the_neural_cost_out() {
        let mut p = pool(&[([1.0, 0.0], "あ"), ([2.0, 0.0], "い")], &[1]);
        p.candidates[0].0[9] = 10.0;
        let mut w = start();
        w[9] = 1.0;
        assert_eq!(place(&p, &w, COUNT), Some(0));
        assert_eq!(place(&p, &w, 9), Some(1));
        let learned = fit(&[&p], &w, 9, Loss::Softmax, 0.0);
        assert_eq!(learned[9], 1.0);
    }

    #[test]
    fn unseen_items_have_a_kanji_word_no_training_sentence_has() {
        let mut a = pool(&[([1.0, 0.0], "猫が鳴く")], &[0]);
        a.words = vec!["猫".into(), "が".into(), "鳴く".into()];
        let mut b = pool(&[([1.0, 0.0], "犬")], &[0]);
        b.words = vec!["犬".into(), "へ".into()];
        let pools = [a, b];
        let training = ["猫が好き", "ねこ"];
        let chosen = chosen_unseen(&pools, training.into_iter());
        assert_eq!(chosen.len(), 2);
        let training = ["猫が鳴く犬"];
        assert!(chosen_unseen(&pools, training.into_iter()).is_empty());
    }

    #[test]
    fn the_same_pools_give_the_same_weights() {
        let p = pool(
            &[([1.0, 3.0], "あ"), ([2.0, 1.0], "い"), ([0.3, 4.0], "う")],
            &[0],
        );
        let a = fit(&[&p], &start(), COUNT, Loss::Pairwise, 0.01);
        let b = fit(&[&p], &start(), COUNT, Loss::Pairwise, 0.01);
        assert_eq!(a.map(f64::to_bits), b.map(f64::to_bits));
    }
}
