//! `long-weights`: the weights of long readings, from sentences with known answers.
//!
//! Each candidate of the search has nine numbers and the cost of the character
//! model; the ranking adds them with `long_weights`. Here the weights are fitted so
//! that the known answer gets the lowest cost (a softmax over the candidates), with a
//! pull back towards the present weights. The result is scaled to the size of the
//! present weights, because later steps use the costs themselves, and only a share of
//! the change is taken.
//!
//!   long-weights --sentences FILE.json [--profile build/engine/profile.json]
//!                [--strength 0.003] [--share 0.5] [--folds 5] [--output NEW.json]
//!
//! Use sentences that the models never saw: those they saw make their numbers look
//! better than they are. A held-out set is refused.
use crate::{
    arguments::Arguments,
    manifest::{self, write_new, Manifest},
    Result,
};
use oreoreime_core::development::Search;
use oreoreime_quality::{paths, random::Random};
use serde_json::{json, Value};

const COUNT: usize = 10;
type Weights = [f64; COUNT];
const STEPS: usize = 300;
const RATE: f64 = 0.05;
/// Which sentences are measured together.
const SEED: u32 = 0;

struct Sentence {
    candidates: Vec<(Weights, String)>,
    /// The places of the answer; none when the search did not find it.
    right: Vec<usize>,
}

fn cost(numbers: &Weights, weights: &Weights) -> f64 {
    numbers.iter().zip(weights).map(|(n, w)| n * w).sum()
}

/// How many sentences have the answer first; ties by spelling, as in the ranking.
fn first<'a>(weights: &Weights, sentences: impl Iterator<Item = &'a Sentence>) -> usize {
    let right = |sentence: &&Sentence| {
        let costs = sentence.candidates.iter().enumerate();
        let costs = costs.map(|(at, (numbers, surface))| (cost(numbers, weights), surface, at));
        let best = costs.min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(b.1)));
        best.is_some_and(|(_, _, at)| sentence.right.contains(&at))
    };
    sentences.filter(right).count()
}

/// How the loss of one sentence changes with the weights: the mean numbers of the
/// answer less those of all candidates, each as likely as the weights say.
fn slope(sentence: &Sentence, weights: &Weights, sum: &mut Weights) {
    let costs = sentence.candidates.iter().map(|(n, _)| cost(n, weights));
    let costs: Vec<f64> = costs.collect();
    let least = costs.iter().copied().fold(f64::INFINITY, f64::min);
    let mut likely: Vec<f64> = costs.iter().map(|cost| (least - cost).exp()).collect();
    let all: f64 = likely.iter().sum();
    likely.iter_mut().for_each(|p| *p /= all);
    let answer: f64 = sentence.right.iter().map(|at| likely[*at]).sum();
    for (at, sum) in sum.iter_mut().enumerate() {
        let mean = |places: &mut dyn Iterator<Item = usize>| -> f64 {
            places
                .map(|place| likely[place] * sentence.candidates[place].0[at])
                .sum()
        };
        *sum += mean(&mut sentence.right.iter().copied()) / answer - mean(&mut (0..likely.len()));
    }
}

fn size(weights: &Weights) -> f64 {
    weights.iter().map(|w| w * w).sum::<f64>().sqrt()
}

/// TOTAL is the number of all sentences, short ones included, as the weights were
/// first fitted.
fn fit(
    sentences: &[&Sentence],
    start: &Weights,
    strength: f64,
    total: f64,
    steps: usize,
) -> Weights {
    let mut weights = *start;
    for _ in 0..steps {
        let mut sum = [0.0; COUNT];
        for sentence in sentences.iter().filter(|s| !s.right.is_empty()) {
            slope(sentence, &weights, &mut sum);
        }
        for at in 0..COUNT {
            weights[at] -= RATE * (sum[at] / total + strength * (weights[at] - start[at]));
        }
    }
    let scale = size(start) / size(&weights);
    weights.map(|w| w * scale)
}

fn shared(start: &Weights, learned: &Weights, share: f64) -> Weights {
    std::array::from_fn(|at| (1.0 - share) * start[at] + share * learned[at])
}

/// The first COUNT numbers in COUNT parts by chance, as even as they can be.
fn parts(count: usize, folds: usize) -> Vec<Vec<usize>> {
    let mut order: Vec<usize> = (0..count).collect();
    Random::of_numpy(SEED).mix(&mut order);
    let mut order = order.into_iter();
    let part = |at| {
        order
            .by_ref()
            .take(count / folds + usize::from(at < count % folds))
            .collect()
    };
    (0..folds).map(part).collect()
}

pub fn run(words: &[String]) -> Result<()> {
    let known = [
        "sentences",
        "profile",
        "strength",
        "share",
        "folds",
        "output",
    ];
    let given = Arguments::parse(words, &known)?;
    let strength: f64 = given.number("strength", 0.003)?;
    let share: f64 = given.number("share", 0.5)?;
    let folds: usize = given.number("folds", 5)?;
    if !(strength >= 0.0 && (0.0..=1.0).contains(&share) && folds >= 2) {
        return Err("--strength, --share or --folds: out of bounds".into());
    }
    let root = paths::root().map_err(|e| e.to_string())?;
    let mut manifest = Manifest::default();
    let set = paths::readable(&root, &given.path("sentences")?).map_err(|e| e.to_string())?;
    let items = oreoreime_quality::sentences::read_items(&set).map_err(|e| e.to_string())?;
    manifest.read("sentences", &set)?;
    let profile = given.get("profile").unwrap_or("build/engine/profile.json");
    let profile = manifest.read("profile", &root.join(profile))?;
    let profile: Value = serde_json::from_slice(&profile).map_err(|e| e.to_string())?;
    let mut search = Search::open(&profile, &[])?;
    let start: Weights = serde_json::from_value(profile["long_weights"].clone())
        .map_err(|_| "The profile has no long_weights")?;
    let short: Weights = serde_json::from_value(profile["short_weights"].clone())
        .map_err(|_| "The profile has no short_weights")?;
    if start == short {
        return Err("Long and short readings have the same weights".into());
    }
    let mut found = Vec::new();
    for item in &items {
        if search.weights(&item.reading) != start {
            continue;
        }
        let candidates = search.candidates(&item.reading, false)?.into_iter();
        let candidates: Vec<_> = candidates.map(|c| (c.numbers, c.surface)).collect();
        let right = (0..candidates.len()).filter(|at| candidates[*at].1 == item.surface);
        found.push(Sentence {
            right: right.collect(),
            candidates,
        });
    }
    if found.len() < folds {
        return Err("Fewer long sentences than folds".into());
    }
    let (mut before, mut after) = (0, 0);
    for part in parts(found.len(), folds) {
        let others = (0..found.len()).filter(|at| !part.contains(at));
        let others: Vec<&Sentence> = others.map(|at| &found[at]).collect();
        let total = (items.len() * others.len()) as f64 / found.len() as f64;
        let learned = fit(&others, &start, strength, total, STEPS);
        let held = || part.iter().map(|at| &found[*at]);
        before += first(&start, held());
        after += first(&shared(&start, &learned, share), held());
    }
    let all: Vec<&Sentence> = found.iter().collect();
    let learned = fit(&all, &start, strength, items.len() as f64, STEPS);
    let weights = shared(&start, &learned, share).map(|w| {
        let written = format!("{w:.3}");
        written.parse::<f64>().unwrap_or(w)
    });
    let mut report = json!({
        "sentences": found.len(), "first_before": before,
        "first_after_cross_validated": after, "long_weights": weights,
    });
    println!("{report}");
    if given.get("output").is_some() {
        report["trained"] = manifest.written(json!({
            "strength": strength, "share": share, "folds": folds, "seed": SEED,
            "steps": STEPS, "rate": RATE,
        }));
        report["trained"]["program_sha256"] = manifest::program()?.into();
        write_new(&given.path("output")?, &report)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sentence(numbers: &[Weights], right: &[usize]) -> Sentence {
        let names = ["a", "b", "c", "d"];
        let candidates = numbers.iter().zip(names);
        Sentence {
            candidates: candidates.map(|(n, name)| (*n, name.to_owned())).collect(),
            right: right.to_vec(),
        }
    }

    #[test]
    fn the_answer_gets_cheaper_and_the_size_is_kept() {
        let start = [1.0; COUNT];
        let (mut one, mut other) = ([0.0; COUNT], [0.0; COUNT]);
        // The answer costs more at first: it has more of the last number.
        (one[0], other[9]) = (1.0, 2.0);
        let found = sentence(&[one, other], &[1]);
        assert_eq!(first(&start, [&found].into_iter()), 0);
        let learned = fit(&[&found], &start, 0.0, 1.0, 200);
        assert!((size(&learned) - size(&start)).abs() < 1e-12);
        assert_eq!(first(&learned, [&found].into_iter()), 1);
    }

    #[test]
    fn without_an_answer_nothing_moves() {
        let start = std::array::from_fn(|at| at as f64 + 1.0);
        let found = sentence(&[[1.0; COUNT]; 2], &[]);
        let learned = fit(&[&found], &start, 0.1, 1.0, 10);
        assert!(learned
            .iter()
            .zip(start)
            .all(|(a, b)| (a - b).abs() < 1e-12));
    }

    /// What `train_ranking.py` learned from made-up numbers.
    #[test]
    fn a_fit_is_that_of_python() {
        let found = include_str!("../../../Tests/Fixtures/trainer/ranking.json");
        let found: Value = serde_json::from_str(found).unwrap();
        let found = &found["long weights"];
        let weights =
            |name: &str| -> Weights { serde_json::from_value(found[name].clone()).unwrap() };
        let sentences = found["sentences"].as_array().unwrap().iter().map(|row| {
            let numbers: Vec<Weights> = serde_json::from_value(row["numbers"].clone()).unwrap();
            let named = numbers.into_iter().enumerate();
            Sentence {
                candidates: named.map(|(at, n)| (n, format!("文{at}"))).collect(),
                right: serde_json::from_value(row["right"].clone()).unwrap(),
            }
        });
        let sentences: Vec<Sentence> = sentences.collect();
        let start = weights("start");
        let number = |name: &str| found[name].as_f64().unwrap();
        let (strength, total) = (number("strength"), number("total"));
        let all: Vec<&Sentence> = sentences.iter().collect();
        let learned = fit(&all, &start, strength, total, number("steps") as usize);
        for (got, wanted) in learned.iter().zip(weights("learned")) {
            assert!((got - wanted).abs() < 1e-9, "{got} {wanted}");
        }
        let right = [&start, &learned].map(|weights| first(weights, sentences.iter()));
        assert_eq!(json!(right), found["first"]);
    }

    #[test]
    fn ties_are_broken_by_spelling() {
        let same = [[1.0; COUNT]; 3];
        let weights = [1.0; COUNT];
        assert_eq!(first(&weights, [&sentence(&same, &[0])].into_iter()), 1);
        assert_eq!(first(&weights, [&sentence(&same, &[1, 2])].into_iter()), 0);
    }

    #[test]
    fn the_slope_is_that_of_the_loss() {
        let row = |seed: usize| -> Weights {
            std::array::from_fn(|at| ((seed * 7 + at * at * 3) % 11) as f64 / 5.0)
        };
        let found = sentence(&[row(1), row(2), row(3), row(4)], &[1, 3]);
        let loss = |weights: &Weights| {
            let share = |numbers: &Weights| (-cost(numbers, weights)).exp();
            let all: f64 = found.candidates.iter().map(|(n, _)| share(n)).sum();
            let right: f64 = found
                .right
                .iter()
                .map(|at| share(&found.candidates[*at].0))
                .sum();
            (all / right).ln()
        };
        let weights = [0.3; COUNT];
        let mut sum = [0.0; COUNT];
        slope(&found, &weights, &mut sum);
        for at in 0..COUNT {
            let moved = |by: f64| {
                let mut weights = weights;
                weights[at] += by;
                loss(&weights)
            };
            let measured = (moved(1e-5) - moved(-1e-5)) / 2e-5;
            assert!(
                (sum[at] - measured).abs() < 1e-8,
                "{at}: {} {measured}",
                sum[at]
            );
        }
    }

    #[test]
    fn every_sentence_is_measured_once() {
        // np.array_split(np.random.RandomState(0).permutation(10), 3)
        assert_eq!(
            parts(10, 3),
            [vec![2, 8, 4, 9], vec![1, 6, 7], vec![3, 0, 5]]
        );
    }
}
