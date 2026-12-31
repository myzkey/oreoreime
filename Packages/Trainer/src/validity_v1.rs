//! `validity-v1`: the weights of `Data/candidate-validity.json` as
//! `Packages/CorpusIME/Python/train_validity.py` fits them, to know that what is
//! trained here is what was trained there.
//!
//!   validity-v1 --labels FILE.tsv --dictionary DIR --lexicon lexicon.bin
//!               [--against WEIGHTS.json] [--output NEW.json]
use crate::{
    arguments::Arguments,
    logistic::{self, sigmoid, Linear, Settings},
    manifest::{write_new, Manifest},
    standard::Standard,
    table::Table,
    Result,
};
use oreoreime_core::development::{Describer, COUNT, NAMES};
use serde_json::{json, Value};

/// How far each number of the weights may be from Python's. Fixed before the first
/// comparison. Both are written with six decimals, so what is the same may still be
/// rounded to neighbours; more than that is not the same.
const TOLERANCE: f64 = 1.5e-6;
/// How far the doubt of any row of the training table may be from what Python's
/// weights say of it. With 25 weights off by half a step each, on features of a few
/// standard deviations, nothing should come near this.
const DOUBT_TOLERANCE: f64 = 2e-5;

struct Labelled {
    reading: String,
    surface: String,
    rank: usize,
    first: String,
    invalid: bool,
}

/// The rows that were decided. `unsure` ones are left out.
fn labels(bytes: &[u8]) -> Result<Vec<Labelled>> {
    let text = std::str::from_utf8(bytes).map_err(|_| "The labels are not UTF-8")?;
    let mut lines = text.lines();
    if lines.next() != Some("reading\tsurface\trank\tfirst\tlabel") {
        return Err("The labels have other columns".into());
    }
    let mut rows = Vec::new();
    for (line, at) in lines.zip(2..) {
        let wrong = || format!("Line {at} of the labels");
        // Python would read quotes in its own way.
        let fields: Vec<&str> = line.split('\t').collect();
        let [reading, surface, rank, first, label] = fields[..] else {
            return Err(wrong());
        };
        if line.contains('"') {
            return Err(wrong());
        }
        let invalid = match label {
            "valid" => false,
            "invalid" => true,
            "unsure" => continue,
            _ => return Err(wrong()),
        };
        rows.push(Labelled {
            reading: reading.into(),
            surface: surface.into(),
            rank: rank.parse().map_err(|_| wrong())?,
            first: first.into(),
            invalid,
        });
    }
    Ok(rows)
}

fn rounded(value: f64) -> f64 {
    format!("{value:.6}").parse().unwrap_or(value)
}

struct Model {
    standard: Standard,
    linear: Linear,
}

impl Model {
    fn fit(table: &Table, settings: Settings) -> Self {
        let standard = Standard::of(table);
        let linear = logistic::fit(&standard.apply(table), settings);
        Self { standard, linear }
    }
    /// As it is stored.
    fn numbers(&self) -> [(&'static str, Vec<f64>); 4] {
        let all = |list: &[f64]| list.iter().copied().map(rounded).collect();
        [
            ("weights", all(&self.linear.weights)),
            ("bias", all(&[self.linear.bias])),
            ("mean", all(&self.standard.mean)),
            ("scale", all(&self.standard.scale)),
        ]
    }
    fn parse(bytes: &[u8]) -> Result<Self> {
        let found: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if found["names"] != json!(NAMES) {
            return Err("The weights are for other features".into());
        }
        let list = |field: &str| -> Result<Vec<f64>> {
            let list = found[field].as_array().into_iter().flatten();
            let list: Option<Vec<f64>> = list.map(Value::as_f64).collect();
            list.filter(|list| list.len() == COUNT)
                .ok_or(format!("The weights have no {field}"))
        };
        Ok(Self {
            standard: Standard {
                mean: list("mean")?,
                scale: list("scale")?,
            },
            linear: Linear {
                weights: list("weights")?,
                bias: found["bias"].as_f64().ok_or("The weights have no bias")?,
            },
        })
    }
    fn doubt(&self, row: &[f64]) -> f64 {
        let row: Vec<f64> = self.standard.row(row).collect();
        sigmoid(self.linear.score(&row))
    }
}

/// How far two models are apart: the largest difference of each kind of number, and
/// of what they say of the rows.
fn apart(a: &Model, b: &Model, table: &Table) -> ([(&'static str, f64); 4], f64) {
    let (a_numbers, b_numbers) = (a.numbers(), b.numbers());
    let largest = std::array::from_fn(|at| {
        let ((name, a), (_, b)) = (&a_numbers[at], &b_numbers[at]);
        let off = a.iter().zip(b).map(|(a, b)| (a - b).abs());
        (*name, off.fold(0.0, f64::max))
    });
    let doubts = table.rows().map(|row| (a.doubt(row) - b.doubt(row)).abs());
    (largest, doubts.fold(0.0, f64::max))
}

pub fn run(words: &[String]) -> Result<()> {
    let known = ["labels", "dictionary", "lexicon", "against", "output"];
    let given = Arguments::parse(words, &known)?;
    let mut manifest = Manifest::default();
    let rows = labels(&manifest.read("labels", &given.path("labels")?)?)?;
    let lexicon = given.path("lexicon")?;
    manifest.read("lexicon", &lexicon)?;
    let dictionary = given.path("dictionary")?;
    // It has the hashes of the files beside it.
    manifest.read("dictionary", &dictionary.join("manifest.json"))?;
    let mut describer = Describer::open(&dictionary, &lexicon)?;
    let mut table = Table::new(COUNT);
    for row in &rows {
        let features = describer.features(&row.reading, &row.surface, row.rank, &row.first)?;
        table.push(&features, row.invalid, 1.0, &row.reading)?;
    }
    let settings = Settings::default();
    let model = Model::fit(&table, settings);
    let invalid = rows.iter().filter(|row| row.invalid).count();
    println!("{} candidates, {invalid} invalid", rows.len());
    if given.get("output").is_some() {
        let [weights, bias, mean, scale] = model.numbers().map(|(_, numbers)| numbers);
        let trained = manifest.written(json!({
            "strength": settings.strength, "steps": settings.steps, "rate": settings.rate,
        }));
        let written = json!({
            "names": NAMES, "weights": weights, "bias": bias[0], "mean": mean, "scale": scale,
            "trained": {
                "candidates": rows.len(), "invalid": invalid,
                "labels_sha256": manifest.sha256("labels"), "manifest": trained,
            },
        });
        write_new(&given.path("output")?, &written)?;
    }
    let Some(_) = given.get("against") else {
        return Ok(());
    };
    let other = Model::parse(&manifest.read("against", &given.path("against")?)?)?;
    let (numbers, doubt) = apart(&model, &other, &table);
    for (name, off) in numbers {
        println!("{name}: at most {off:.1e} apart (allowed {TOLERANCE:.1e})");
    }
    println!("doubt: at most {doubt:.1e} apart (allowed {DOUBT_TOLERANCE:.1e})");
    if numbers.iter().any(|(_, off)| *off > TOLERANCE) || doubt > DOUBT_TOLERANCE {
        return Err("Not the same weights".into());
    }
    println!("The same weights");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_that_python_would_read_otherwise_are_refused() {
        let head = "reading\tsurface\trank\tfirst\tlabel\n";
        let read = |rows: &str| labels(format!("{head}{rows}").as_bytes());
        let rows = read("か\t蚊\t2\t課\tinvalid\nか\t可\t3\t課\tunsure\n").unwrap();
        assert_eq!((rows.len(), rows[0].rank, rows[0].invalid), (1, 2, true));
        for wrong in [
            "か\t蚊\t2\t課\n",
            "か\t蚊\tx\t課\tvalid\n",
            "か\t\"蚊\"\t2\t課\tvalid\n",
            "か\t蚊\t2\t課\twrong\n",
        ] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
        assert!(labels(b"reading\n").is_err());
    }

    /// What Python's `fit` says of a small table of made-up numbers.
    #[test]
    fn a_fit_is_that_of_train_validity_py() {
        let found = include_str!("../../../Tests/Fixtures/trainer/logistic.json");
        let found: Value = serde_json::from_str(found).unwrap();
        let list = |value: &Value| -> Vec<f64> {
            let list = value.as_array().unwrap().iter();
            list.map(|x| x.as_f64().unwrap()).collect()
        };
        let mut table = Table::new(4);
        for (row, label) in found["values"]
            .as_array()
            .unwrap()
            .iter()
            .zip(list(&found["labels"]))
        {
            table.push(&list(row), label > 0.0, 1.0, "").unwrap();
        }
        assert_eq!(table.len(), 40);
        let model = Model::fit(&table, Settings::default());
        for (name, got) in [
            ("weights", &model.linear.weights),
            ("mean", &model.standard.mean),
            ("scale", &model.standard.scale),
        ] {
            for (got, wanted) in got.iter().zip(list(&found[name])) {
                assert!((got - wanted).abs() < 1e-12, "{name}: {got} {wanted}");
            }
        }
        assert!((model.linear.bias - found["bias"].as_f64().unwrap()).abs() < 1e-12);
    }
}
