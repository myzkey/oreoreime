//! How many of the shown candidates are wrong, estimated from a random sample that a
//! person judged.
//!
//! The labels that judge a measurement are the same as the exclusions of the app, so
//! what the app shows is never wrong by them. Here a person judges candidates drawn at
//! random from those not known yet, and the share of wrong ones among them stands for
//! all that are not known. These judgements are for measuring only: they are kept in a
//! file of their own under build/quality, and nothing that makes the exclusions of the
//! app reads it.
use crate::{
    error::{refused, Error, Result},
    evaluate::{self, Judge, PAGE, SEEN_BY_PEOPLE},
    object,
    random::Random,
    report::percent,
    stats, table,
    value::Value,
};
use std::collections::{BTreeMap, HashSet};

pub const COLUMNS: [&str; 4] = ["reading", "surface", "label", "note"];
const LABELS: [&str; 3] = ["valid", "invalid", "unsure"];

/// A reading and a spelling.
pub type Key = (String, String);
/// What was judged.
pub type Labels = BTreeMap<Key, String>;

/// A candidate to judge.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: Key,
    pub label: String,
    pub note: String,
}

impl Row {
    /// One that nobody has judged yet.
    pub fn open(key: Key) -> Self {
        Self {
            key,
            label: String::new(),
            note: String::new(),
        }
    }
}

#[derive(Clone)]
struct Slot {
    key: Key,
    wrong: bool,
    known: bool,
}

/// Each place of the first page shown, with what the labels say of it.
fn slots(value: &Value, mode: &str) -> Result<Vec<Slot>> {
    if !SEEN_BY_PEOPLE.contains(&mode) {
        let all = SEEN_BY_PEOPLE.join(", ");
        return refused(format!("{mode}: not shown to people; one of {all}"));
    }
    let judge = Judge::new(&value["labels"]);
    let mut found = Vec::new();
    for item in value["inputs"].items() {
        let seen = evaluate::shown(item, mode).flatten().unwrap_or_default();
        let words = item["words"].as_list().unwrap_or_default();
        for word in seen.iter().take(PAGE).map(|at| &words[*at]) {
            let label = judge.of(item, word);
            let reading = evaluate::reading_of(item, word).to_owned();
            found.push(Slot {
                key: (reading, evaluate::surface(word).to_owned()),
                wrong: label == Some("wrong"),
                known: label.is_some(),
            });
        }
    }
    Ok(found)
}

/// Candidates to judge: places not known yet, each as likely as another, so that a word
/// shown often is drawn more often. Each candidate once.
pub fn draw(value: &Value, mode: &str, count: usize, seed: u64) -> Result<Vec<Row>> {
    let mut unknown = slots(value, mode)?;
    unknown.retain(|slot| !slot.known);
    Random::of_number(seed).shuffle(&mut unknown);
    let mut seen = HashSet::new();
    let keys = unknown.into_iter().map(|slot| slot.key);
    let once = keys.filter(|key| seen.insert(key.clone()));
    Ok(once.take(count).map(Row::open).collect())
}

/// A table to fill in.
pub fn text(rows: &[Row]) -> String {
    let lines = rows.iter().map(|row| {
        let (reading, surface) = &row.key;
        let fields = [reading, surface, &row.label, &row.note];
        table::line(fields.map(String::as_str), '\t')
    });
    table::line(COLUMNS, '\t') + &lines.collect::<String>()
}

/// What was judged, of a table that is called NAME; a row left empty was not judged.
pub fn read(bytes: Vec<u8>, name: &str) -> Result<Labels> {
    let text =
        String::from_utf8(bytes).map_err(|_| Error::Refused(format!("{name}: not UTF-8")))?;
    let rows = table::rows(&text, '\t', false).map_err(|e| Error::Refused(e.clone()))?;
    let mut rows = rows.into_iter();
    if rows.next().is_none_or(|head| head != COLUMNS) {
        let columns = COLUMNS.join(", ");
        return refused(format!("{name}: the columns are not {columns}"));
    }
    let mut judged = Labels::new();
    for (number, row) in rows.filter(|row| !row.is_empty()).enumerate() {
        let field = |at: usize| row.get(at).cloned().unwrap_or_default();
        let label = field(2).trim().to_owned();
        if label.is_empty() {
            continue;
        }
        if !LABELS.contains(&label.as_str()) {
            let (number, all) = (number + 2, LABELS.join(", "));
            return refused(format!(
                "{name}:{number}: label must be empty or one of {all}"
            ));
        }
        judged.insert((field(0), field(1)), label);
    }
    Ok(judged)
}

/// Wrong places among the first page shown: those the labels know, and for the rest the
/// share found in the sample. Unsure ones are left out of the share and said apart.
pub fn estimate(value: &Value, mode: &str, judged: &Labels) -> Result<Value> {
    let places = slots(value, mode)?;
    let known_wrong = places.iter().filter(|slot| slot.wrong).count();
    let unknown: Vec<&Slot> = places.iter().filter(|slot| !slot.known).collect();
    // Counted by place, as the sample was drawn.
    let labels = unknown.iter().filter_map(|slot| judged.get(&slot.key));
    let labels: Vec<&String> = labels.collect();
    let count = |name: &str| labels.iter().filter(|label| **label == name).count();
    let (wrong, right, unsure) = (count("invalid"), count("valid"), count("unsure"));
    let share = (wrong + right > 0).then(|| wrong as f64 / (wrong + right) as f64);
    let bounds = stats::wilson(wrong, wrong + right);
    let total = places.len();
    let estimated = |part: Option<f64>| {
        let part = part.filter(|_| total > 0)?;
        Some((known_wrong as f64 + part * unknown.len() as f64) / total as f64)
    };
    Ok(object! {
        "mode": mode,
        "places": total,
        "knownWrong": known_wrong,
        "unknown": unknown.len(),
        "sample": object! {
            "places": labels.len(), "invalid": wrong, "valid": right, "unsure": unsure,
            "candidates": judged.len(),
        },
        "invalidShareOfUnknown": share,
        "interval": ends(bounds),
        "invalid@8": object! {
            "estimate": estimated(share),
            "low": estimated(bounds.map(|ends| ends.0)),
            "high": estimated(bounds.map(|ends| ends.1)),
        },
    })
}

pub fn ends(value: Option<stats::Ends>) -> Value {
    value.map(|(low, high)| vec![low, high]).into()
}

/// An estimate with its range, as percent; None when nothing is known.
pub fn range(rate: &Value, between: &str) -> Option<String> {
    let of = |name: &str| rate[name].as_f64().map(percent);
    let (low, high) = (of("low")?, of("high")?);
    Some(format!("{} ({between}{low} to {high})", of("estimate")?))
}

pub fn describe(found: &Value) -> String {
    let sample = &found["sample"];
    let count = |value: &Value| value.line();
    let rate = range(&found["invalid@8"], "95%: ").map_or(
        "not known; judge some of the sample first".into(),
        |range| format!("estimated {range}"),
    );
    let colon = if rate.starts_with("not") { ":" } else { "" };
    format!(
        "{}: {} places in the first {PAGE}; {} known to be wrong, {} not known\n\
         sample: {} candidates judged, at {} places: {} invalid, {} valid, {} unsure\n\
         invalid@8{colon} {rate}",
        found["mode"].as_str().unwrap_or_default(),
        count(&found["places"]),
        count(&found["knownWrong"]),
        count(&found["unknown"]),
        count(&sample["candidates"]),
        count(&sample["places"]),
        count(&sample["invalid"]),
        count(&sample["valid"]),
        count(&sample["unsure"]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value() -> Value {
        // 橋 is the answer, 葉し known wrong, 箸 known right; the rest not known.
        let item = |id: &str, words: Vec<&str>| {
            let list: Vec<usize> = (0..words.len()).collect();
            object! {
                "id": id, "reading": "はし", "answers": vec!["橋"], "words": words,
                "lists": object! {"conversion/presented": list}, "failed": false,
            }
        };
        let pair = |surface: &str| vec![Value::from(vec!["はし", surface])];
        object! {
            "labels": object! {"right": pair("箸"), "wrong": pair("葉し"), "contains": Value::from(Vec::<i64>::new()), "other": Value::from(Vec::<i64>::new())},
            "inputs": vec![item("1", vec!["橋", "葉し", "x", "y"]), item("2", vec!["x", "箸", "z"])],
        }
    }

    fn surfaces(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|row| row.key.1.as_str()).collect()
    }

    #[test]
    fn only_what_is_not_known_is_drawn_each_once() {
        let rows = draw(&value(), "conversion", 10, 1).unwrap();
        // The order that Python draws for this seed.
        assert_eq!(surfaces(&rows), ["z", "x", "y"]);
        assert_eq!(draw(&value(), "conversion", 2, 1).unwrap(), rows[..2]);
        assert!(draw(&value(), "diagnostic", 3, 1).is_err());
    }

    #[test]
    fn the_estimate_counts_places() {
        let judged = [("x", "invalid"), ("y", "valid"), ("z", "unsure")]
            .map(|(surface, label)| (("はし".to_owned(), surface.to_owned()), label.to_owned()));
        let found = estimate(&value(), "conversion", &judged.into()).unwrap();
        // x is at two places, y at one; z is left out of the share.
        assert_eq!(
            found["sample"].line(),
            r#"{"places": 4, "invalid": 2, "valid": 1, "unsure": 1, "candidates": 3}"#
        );
        let rate = |name: &str| found["invalid@8"][name].as_f64().unwrap();
        let wanted = (1.0 + 2.0 / 3.0 * 4.0) / 7.0;
        assert!((rate("estimate") - wanted).abs() < 1e-12);
        assert!(rate("low") < wanted && wanted < rate("high"));
        let nothing = estimate(&value(), "conversion", &Labels::new()).unwrap();
        assert!(nothing["invalid@8"]["estimate"].is_null());
        assert!(describe(&nothing).contains("not known"));
    }

    #[test]
    fn the_file_goes_both_ways_and_refuses_other_labels() {
        let rows = draw(&value(), "conversion", 3, 1).unwrap();
        let written = text(&rows);
        let read = |text: String| read(text.into_bytes(), "s.tsv");
        assert!(read(written.clone()).unwrap().is_empty());
        let filled = written.replacen("\t\t\n", "\t invalid\t\n", 1);
        let labels = read(filled.clone()).unwrap();
        assert_eq!(labels.values().collect::<Vec<_>>(), ["invalid"]);
        assert!(read(filled.replace("invalid", "bad")).is_err());
        assert!(read(filled.replace("note", "notes")).is_err());
        assert!(read(String::new()).is_err());
    }
}
