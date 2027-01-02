//! `validity-next`: trains the next judge (`src/validity/next` of the engine).
//!
//!   validity-next --dictionary DIR --lexicon lexicon.bin --held-lexicon FILE
//!                 --known LISTS.jsonl --labelled LISTS.jsonl --labels FILE.json
//!                 --output NEW.json [--compare yes] [--doubtful NEW.json]
//!                 [--pieces NEW.json] [--words wordlm.bin --content wordlm.bin]
//!                 [--homophones NEW.json] [--latin NEW.json]
//!
//! What is right is known of the lists in `--known`; what is wrong is known only
//! from labels. Of the sentences that the word model learned from, every pair of
//! words was found. They are described with `--held-lexicon`, which `lexicon` makes
//! without pairs that were found once: what is left is what other sentences say.
//! The costs of the word models (`--words`, `--content`) count each pair of those
//! sentences once fewer, for the same reason.
use crate::{
    arguments::Arguments,
    calibration::Calibration,
    folds,
    layer::{self, Layer},
    lists::{self, List},
    logistic,
    manifest::{write_new, Manifest},
    measure::{auc, length_group, LENGTHS},
    standard::Standard,
    table::Table,
    Result,
};
use oreoreime_core::development::{
    next::{
        features::{COUNT, NAMES},
        Associations, Describer, FORMAT,
    },
    next_describer,
};
use serde_json::{json, Value};
use std::collections::HashMap;

/// This many deviations beyond all that training saw, the judge does not know.
const FAR: f64 = 3.0;
const FOLDS: usize = 5;
/// Rates of false rejection at which models are compared.
const SHARES: [f64; 2] = [0.05, 0.1];

/// Labels by reading and spelling. Only `invalid` is wrong. What is right in some
/// scene only, or could not be decided, trains nothing.
pub type Labels = HashMap<(String, String), String>;

pub fn labels(bytes: &[u8]) -> Result<Labels> {
    let rows: Vec<Value> = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let mut labels = Labels::new();
    for row in &rows {
        let text = |field: &str| row[field].as_str().map(str::to_owned);
        let (Some(reading), Some(surface), Some(label)) =
            (text("reading"), text("surface"), text("label"))
        else {
            return Err("A label without reading, surface or label".into());
        };
        if !["valid", "invalid", "context_dependent", "unsure"].contains(&label.as_str()) {
            return Err(format!("{label} is no label"));
        }
        if let Some(other) = labels.insert((reading, surface), label.clone()) {
            if other != label {
                return Err("Two labels for one candidate".into());
            }
        }
    }
    Ok(labels)
}

struct Examples {
    table: Table,
    /// Reading and spelling of each row.
    texts: Vec<(String, String)>,
}

impl Examples {
    fn add(&mut self, describer: &mut Describer, list: &List, labels: &Labels) -> Result<()> {
        let right = list.right();
        let reading = &list.item.reading;
        let entries = list.entries();
        for (at, row) in describer
            .rows(&entries, reading)
            .map_err(|e| e.to_string())?
        {
            let surface = &list.surfaces[at];
            let label = labels.get(&(reading.clone(), surface.clone()));
            let invalid = match label.map(String::as_str) {
                None if right.contains(&at) => false,
                Some("valid") => false,
                Some("invalid") => true,
                _ => continue,
            };
            self.table.push(&row, invalid, 1.0, &list.item.family)?;
            self.texts.push((reading.clone(), surface.clone()));
        }
        Ok(())
    }

    /// Right and wrong weigh the same within each length, and the lengths the same
    /// as each other: that a reading is long says nothing of its candidates.
    fn balance(&mut self) {
        let of = |at: usize, table: &Table| {
            2 * length_group(&self.texts[at].0) + usize::from(table.labels[at] > 0.5)
        };
        let mut counts = [0.0; 2 * LENGTHS.len()];
        for at in 0..self.table.len() {
            counts[of(at, &self.table)] += 1.0;
        }
        let kinds = counts.iter().filter(|count| **count > 0.0).count() as f64;
        for at in 0..self.table.len() {
            let same = counts[of(at, &self.table)];
            self.table.weights[at] = self.table.len() as f64 / (kinds * same);
        }
    }
}

/// Candidates in pieces of scripts (`new_script_pieces`) that are neither right nor
/// labelled: for labels, which are what teaches that such words are wrong.
fn unlabelled_pieces(
    describer: &mut Describer,
    list: &List,
    labels: &Labels,
) -> Result<Vec<(String, String)>> {
    let pieces = NAMES.iter().position(|name| *name == "new_script_pieces");
    let pieces = pieces.ok_or("No feature new_script_pieces")?;
    let (right, reading) = (list.right(), &list.item.reading);
    let rows = describer.rows(&list.entries(), reading);
    let rows = rows.map_err(|e| e.to_string())?.into_iter();
    let found = rows.filter(|(at, row)| row[pieces] > 0.0 && !right.contains(at));
    let pairs = found.map(|(at, _)| (reading.clone(), list.surfaces[at].clone()));
    Ok(pairs.filter(|pair| !labels.contains_key(pair)).collect())
}

/// The word models of `--words` and `--content`, if both are given.
pub fn associations(given: &Arguments, manifest: &mut Manifest) -> Result<Option<Associations>> {
    let (Some(_), Some(_)) = (given.get("words"), given.get("content")) else {
        return Ok(None);
    };
    let (words, content) = (given.path("words")?, given.path("content")?);
    manifest.read("words", &words)?;
    manifest.read("content", &content)?;
    let opened = Associations::open(&words, &content).map_err(|e| e.to_string())?;
    Ok(Some(opened))
}

fn has_latin(text: &str) -> bool {
    text.chars().any(|c| c.is_ascii_alphabetic())
}

/// Candidates that are neither right nor labelled and differ from the first right
/// spelling by words of the same reading (#137): for labels, which are what
/// teaches which of those are wrong.
#[derive(Default)]
struct Substitutions {
    /// One run of changed words, at most two on each side, of another lemma and
    /// with kanji in this one: 要します for 用します.
    homophones: Vec<(String, String)>,
    /// Anything else that changes a word with Latin letters or the one beside it.
    latin: Vec<(String, String)>,
}

/// Whether the changed words make one run of at most `MOST`.
fn one_run(words: &[(String, String, bool)]) -> bool {
    const MOST: usize = 2;
    let changed: Vec<usize> = (0..words.len()).filter(|at| words[*at].2).collect();
    let run = changed.windows(2).all(|two| two[1] == two[0] + 1);
    (1..=MOST).contains(&changed.len()) && run
}

impl Substitutions {
    fn add(&mut self, describer: &mut Describer, list: &List, labels: &Labels) -> Result<()> {
        let Some(right) = list.item.right.first() else {
            return Ok(());
        };
        let reading = &list.item.reading;
        let rows = describer.rows(&list.entries(), reading);
        let rows = rows.map_err(|e| e.to_string())?;
        let places = list.right();
        for (at, _) in rows.iter().filter(|(at, _)| !places.contains(at)) {
            let surface = &list.surfaces[*at];
            let pair = (reading.clone(), surface.clone());
            if labels.contains_key(&pair) || list.item.right.contains(surface) {
                continue;
            }
            let Some(aligned) = describer
                .aligned(reading, surface, right)
                .map_err(|e| e.to_string())?
            else {
                continue;
            };
            let lemmas = |words: &[(String, String, bool)]| {
                let words = words.iter().filter(|w| w.2);
                words.map(|w| w.1.clone()).collect::<Vec<_>>()
            };
            let kanji = aligned
                .own
                .iter()
                .filter(|w| w.2)
                .any(|w| w.0.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)));
            let latin = |words: &[(String, String, bool)]| {
                (0..words.len()).any(|at| {
                    let near = at.saturating_sub(1)..(at + 2).min(words.len());
                    words[at].2 && words[near].iter().any(|w| has_latin(&w.0))
                })
            };
            if has_latin(right) && (latin(&aligned.own) || latin(&aligned.other)) {
                self.latin.push(pair);
            } else if aligned.fits
                && kanji
                && one_run(&aligned.own)
                && one_run(&aligned.other)
                && lemmas(&aligned.own) != lemmas(&aligned.other)
            {
                self.homophones.push(pair);
            }
        }
        Ok(())
    }
}

/// The least and the largest of each column.
fn ranges(table: &Table) -> (Vec<f64>, Vec<f64>) {
    let edge = |pick: fn(f64, f64) -> f64, from: f64| {
        let mut edge = vec![from; table.columns()];
        for row in table.rows() {
            edge.iter_mut()
                .zip(row)
                .for_each(|(e, x)| *e = pick(*e, *x));
        }
        edge
    };
    (
        edge(f64::min, f64::INFINITY),
        edge(f64::max, f64::NEG_INFINITY),
    )
}

#[derive(Clone, Copy)]
enum Kind {
    Linear(f64),
    Layer(layer::Settings),
}

type Scorer = Box<dyn Fn(&[f64]) -> f64>;

fn scores(table: &Table, folds: &[usize], kind: Kind) -> Vec<f64> {
    folds::cross(table, folds, |part| {
        let standard = Standard::of(part);
        let ready = standard.apply(part);
        let (low, high) = ranges(part);
        let score: Scorer = match kind {
            Kind::Linear(strength) => {
                let settings = logistic::Settings {
                    strength,
                    steps: 1000,
                    ..Default::default()
                };
                let model = logistic::fit(&ready, settings);
                Box::new(move |row| model.score(row))
            }
            Kind::Layer(settings) => {
                let model = layer::fit(&ready, settings);
                Box::new(move |row| model.score(row))
            }
        };
        move |row: &[f64]| {
            let edges = low.iter().zip(&high);
            let held: Vec<f64> = (row.iter().zip(edges))
                .map(|(x, (low, high))| x.clamp(*low, *high))
                .collect();
            score(&standard.row(&held).collect::<Vec<_>>())
        }
    })
}

/// How well scores tell wrong from right, for each length and over all: AUC, and
/// the share of the wrong above what SHARES of the right reach.
fn described(examples: &Examples, scores: &[f64]) -> String {
    let labels = &examples.table.labels;
    let mut text = String::new();
    for group in 0..=LENGTHS.len() {
        let within =
            |at: &usize| group == LENGTHS.len() || length_group(&examples.texts[*at].0) == group;
        let places: Vec<usize> = (0..scores.len()).filter(within).collect();
        let of = |list: &[f64]| places.iter().map(|at| list[*at]).collect::<Vec<f64>>();
        let (scores, labels) = (of(scores), of(labels));
        let side = |wrong: bool| {
            let rows = scores.iter().zip(&labels);
            let rows = rows.filter(move |(_, label)| (**label > 0.5) == wrong);
            rows.map(|(score, _)| *score).collect::<Vec<f64>>()
        };
        let (right, wrong) = (side(false), side(true));
        let caught = SHARES.map(|share| {
            let from = crate::measure::threshold_for(&right, share);
            let caught = wrong.iter().filter(|s| **s >= from).count();
            format!("{:.0}%", 100.0 * caught as f64 / wrong.len().max(1) as f64)
        });
        let name = LENGTHS.get(group).map_or("all", |(name, ..)| name);
        text += &format!(
            "  {name}: {:.3} {}",
            auc(&scores, &labels),
            caught.join("/")
        );
    }
    text
}

/// Kinds of features, to see what each is good for.
const PARTS: [(&str, &[&str]); 6] = [
    ("same words", &["same_first", "same_higher"]),
    ("changed words", &["new_", "d_new_"]),
    ("neural", &["neural"]),
    ("cuts", &["cut_", "new_phrases", "lost_phrases"]),
    (
        "search costs",
        &[
            "lexical",
            "connection",
            "spelling",
            "characters",
            "words_lm",
            "search_",
            "content_lm",
        ],
    ),
    ("rank", &["logrank"]),
];

fn compare(examples: &Examples, folds: &[usize], chosen: layer::Settings) {
    let layer = |hidden, strength| {
        Kind::Layer(layer::Settings {
            hidden,
            strength,
            ..chosen
        })
    };
    let kinds = [
        ("linear 0.01", Kind::Linear(0.01)),
        ("8 units, 0.003", layer(8, 0.003)),
        ("8 units, 0.01", layer(8, 0.01)),
        ("16 units, 0.003", layer(16, 0.003)),
        ("16 units, 0.01", layer(16, 0.01)),
        ("16 units, 0.03", layer(16, 0.03)),
    ];
    for (name, kind) in kinds {
        let found = scores(&examples.table, folds, kind);
        println!("{name}:{}", described(examples, &found));
    }
    for (name, starts) in PARTS {
        let gone = NAMES.map(|name| starts.iter().any(|start| name.starts_with(start)));
        let mut table = examples.table.clone();
        table = table.mapped(COUNT, |row, out| {
            let row = row.iter().zip(gone);
            out.extend(row.map(|(x, gone)| if gone { 0.0 } else { *x }));
        });
        let found = scores(&table, folds, Kind::Layer(chosen));
        println!("without {name}:{}", described(examples, &found));
    }
}

fn written(table: &Table, model: &Layer, calibration: Calibration) -> Value {
    let standard = Standard::of(table);
    let (low, high) = ranges(table);
    let units = (0..model.hidden).map(|unit| {
        let mut all = model.numbers[unit * model.inputs..][..model.inputs].to_vec();
        all.push(model.biases()[unit]);
        rounded(&all)
    });
    let units: Vec<_> = units.collect();
    json!({
        "format": FORMAT, "names": NAMES.to_vec(),
        "mean": rounded(&standard.mean), "scale": rounded(&standard.scale),
        "low": rounded(&low), "high": rounded(&high), "far": FAR,
        "units": units, "output": rounded(model.output()), "bias": model.bias(),
        "slope": calibration.slope, "shift": calibration.shift,
        // Until `thresholds` finds them, only what is certain is doubted.
        "typing": 1.0, "conversion": 1.0,
    })
}

fn rounded(list: &[f64]) -> Vec<f64> {
    let short = |x: &f64| format!("{x:.6}").parse().unwrap_or(*x);
    list.iter().map(short).collect()
}

pub fn run(words: &[String]) -> Result<()> {
    let known = [
        "dictionary",
        "lexicon",
        "held-lexicon",
        "known",
        "labelled",
        "labels",
        "output",
        "compare",
        "doubtful",
        "pieces",
        "words",
        "content",
        "homophones",
        "latin",
        "seed",
        "hidden",
        "strength",
    ];
    let given = Arguments::parse(words, &known)?;
    let settings = layer::Settings {
        seed: given.number("seed", 137)?,
        hidden: given.number("hidden", 16)?,
        strength: given.number("strength", 0.01)?,
        ..Default::default()
    };
    let mut manifest = Manifest::default();
    let dictionary = given.path("dictionary")?;
    manifest.read("dictionary", &dictionary.join("manifest.json"))?;
    let mut describer = |part: &str| {
        let lexicon = given.path(part)?;
        manifest.read(part, &lexicon)?;
        next_describer(&dictionary, &lexicon)
    };
    let mut whole = describer("lexicon")?;
    let mut held = describer("held-lexicon")?;
    if let Some(words) = associations(&given, &mut manifest)? {
        whole = whole.with(words);
        let held_words = associations(&given, &mut Manifest::default())?;
        held = held.with(held_words.ok_or("No word models")?.held());
    }
    let mut substitutions = Substitutions::default();
    let labels = labels(&manifest.read("labels", &given.path("labels")?)?)?;
    let mut examples = Examples {
        table: Table::new(COUNT),
        texts: Vec::new(),
    };
    let mut pieces = Vec::new();
    for part in ["known", "labelled"] {
        for list in lists::noted(&mut manifest, part, &given.path(part)?)? {
            let learned = list.item.id.starts_with("tatoeba/");
            let describer = if learned { &mut held } else { &mut whole };
            examples.add(describer, &list, &labels)?;
            if part == "known" {
                pieces.extend(unlabelled_pieces(describer, &list, &labels)?);
                substitutions.add(describer, &list, &labels)?;
            }
        }
    }
    if let Some(path) = given.get("pieces") {
        let rows = pieces
            .iter()
            .map(|(reading, surface)| json!([reading, surface]));
        write_new(path.as_ref(), &json!(rows.collect::<Vec<_>>()))?;
        println!("{} candidates in pieces without labels", pieces.len());
    }
    for (part, found) in [
        ("homophones", &substitutions.homophones),
        ("latin", &substitutions.latin),
    ] {
        if let Some(path) = given.get(part) {
            let rows = found
                .iter()
                .map(|(reading, surface)| json!([reading, surface]));
            write_new(path.as_ref(), &json!(rows.collect::<Vec<_>>()))?;
            println!("{} {part} without labels", found.len());
        }
    }
    examples.balance();
    let table = &examples.table;
    for (group, (name, ..)) in LENGTHS.iter().enumerate() {
        let within = |at: &usize| length_group(&examples.texts[*at].0) == group;
        let of = (0..table.len()).filter(within);
        let wrong = of.clone().filter(|at| table.labels[*at] > 0.5).count();
        println!("{name}: {} right, {wrong} wrong", of.count() - wrong);
    }
    let folds = folds::by_family(&table.families, FOLDS, settings.seed);
    if given.get("compare").is_some() {
        compare(&examples, &folds, settings);
    }
    let found = scores(table, &folds, Kind::Layer(settings));
    println!("chosen:{}", described(&examples, &found));
    let calibration = folds::calibrated(table, &found);
    if let Some(path) = given.get("doubtful") {
        // Labels that a model trained without them says the opposite of, strongly.
        let rows = (0..table.len()).filter_map(|at| {
            let said = calibration.apply(found[at]);
            let apart = (said - table.labels[at]).abs();
            let (reading, surface) = &examples.texts[at];
            (apart > 0.7).then(|| json!([reading, surface]))
        });
        write_new(path.as_ref(), &json!(rows.collect::<Vec<_>>()))?;
    }
    let model = layer::fit(&Standard::of(table).apply(table), settings);
    let output = given.path("output")?;
    let settings = json!({
        "seed": settings.seed, "hidden": settings.hidden, "strength": settings.strength,
        "steps": settings.steps, "rate": settings.rate, "folds": FOLDS, "far": FAR,
        "rows": table.len(), "wrong": table.labels.iter().sum::<f64>(),
    });
    let mut made = written(table, &model, calibration);
    made["trained"] = manifest.written(settings);
    write_new(&output, &made)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chance::Chance;
    use oreoreime_core::development::next::Model;

    #[test]
    fn what_is_written_judges_as_what_was_trained() {
        let (mut chance, mut table) = (Chance::new(1), Table::new(COUNT));
        for at in 0..60 {
            let row: Vec<f64> = (0..COUNT)
                .map(|i| chance.normal() * (1.0 + i as f64) + f64::from(at % 2 == i as i32 % 2))
                .collect();
            table.push(&row, at % 2 == 0, 1.0, &at.to_string()).unwrap();
        }
        let ready = Standard::of(&table).apply(&table);
        let settings = layer::Settings {
            hidden: 3,
            steps: 50,
            ..Default::default()
        };
        let model = layer::fit(&ready, settings);
        let calibration = Calibration {
            slope: 1.5,
            shift: -0.2,
        };
        let bytes = written(&table, &model, calibration).to_string();
        let judge = Model::parse(bytes.as_bytes()).unwrap();
        for at in 0..table.len() {
            let row: [f64; COUNT] = table.row(at).try_into().unwrap();
            let wanted = calibration.apply(model.score(ready.row(at)));
            assert!((judge.doubt(&row) - wanted).abs() < 1e-4);
            assert!(!judge.is_far(&row));
        }
    }

    #[test]
    fn lengths_and_labels_weigh_the_same() {
        let mut examples = Examples {
            table: Table::new(1),
            texts: Vec::new(),
        };
        for (length, wrong, count) in [(5, true, 6), (5, false, 2), (30, true, 1), (30, false, 7)] {
            for _ in 0..count {
                examples.table.push(&[0.0], wrong, 1.0, "").unwrap();
                examples.texts.push(("か".repeat(length), String::new()));
            }
        }
        examples.balance();
        let weights = &examples.table.weights;
        for (from, to) in [(0, 6), (6, 8), (8, 9), (9, 16)] {
            assert!((weights[from..to].iter().sum::<f64>() - 4.0).abs() < 1e-9);
        }
    }

    #[test]
    fn a_label_is_one_of_four_and_never_two() {
        let row = |label: &str| format!(r#"{{"reading":"か","surface":"蚊","label":"{label}"}}"#);
        assert_eq!(
            labels(format!("[{}]", row("valid")).as_bytes())
                .unwrap()
                .len(),
            1
        );
        assert!(labels(format!("[{}]", row("fine")).as_bytes()).is_err());
        let two = format!("[{},{}]", row("valid"), row("invalid"));
        assert!(labels(two.as_bytes()).is_err());
    }
}
