//! What the results of AppleLLMProbe show: the engine's order against the order after
//! Apple's on-device model, input by input on the same pool (docs/apple-llm.md).
//!
//! Every line of a result holds both lists, so the comparison is paired. Intervals
//! of differences draw whole families (`stats::bootstrap`); intervals of shares are
//! Wilson's.
use crate::{
    error::{refused, Result},
    object,
    sentences::{having, spellings, Variant},
    stats,
    value::{Map, Value},
};
use std::collections::{BTreeMap, HashMap, HashSet};

/// AppleLLMProbe's Contract.version.
pub const VERSION: i64 = 1;
pub const SEED: u64 = 247;
pub const RESAMPLES: usize = 1999;
pub const PAGE: usize = 8;

/// One line of a result.
struct Line {
    family: String,
    category: String,
    answers: Vec<String>,
    base: Vec<String>,
    reranked: Vec<String>,
    called: bool,
    outcome: String,
    error: Option<String>,
    model: Option<f64>,
    total: f64,
    engine: Option<f64>,
    first: bool,
    reading: String,
}

fn strings(value: &Value) -> Option<Vec<String>> {
    value
        .as_list()?
        .iter()
        .map(|item| item.as_str().map(str::to_owned))
        .collect()
}

fn lines(bytes: &[u8]) -> Result<Vec<Line>> {
    let text = String::from_utf8_lossy(bytes);
    let mut found = Vec::new();
    for (number, line) in text.lines().filter(|l| !l.trim().is_empty()).enumerate() {
        let wrong = || {
            refused(format!(
                "line {}: not a result of AppleLLMProbe version {VERSION}",
                number + 1
            ))
        };
        let Ok(value) = Value::parse(line.as_bytes()) else {
            return wrong();
        };
        let times = &value["milliseconds"];
        let (Some(base), Some(reranked), Some(answers)) = (
            strings(&value["base"]),
            strings(&value["reranked"]),
            strings(&value["answers"]),
        ) else {
            return wrong();
        };
        let same: HashSet<&String> = base.iter().collect();
        let kept = reranked.len() == base.len() && reranked.iter().all(|s| same.contains(s));
        if value["version"].as_int() != Some(VERSION) || !kept || times["total"].as_f64().is_none()
        {
            return wrong();
        }
        let text = |name: &str| value[name].as_str().map(str::to_owned);
        found.push(Line {
            family: text("family").or_else(|| text("id")).unwrap_or_default(),
            category: text("category").unwrap_or_else(|| "-".into()),
            answers,
            base,
            reranked,
            called: value["called"].as_bool() == Some(true),
            outcome: text("outcome").unwrap_or_default(),
            error: text("error"),
            model: times["model"].as_f64(),
            total: times["total"].as_f64().unwrap_or_default(),
            engine: times["engine"].as_f64(),
            first: times["first"].as_bool() == Some(true),
            reading: text("reading").unwrap_or_default(),
        });
    }
    if found.is_empty() {
        return refused("no results");
    }
    Ok(found)
}

/// Labels of candidates, `reading TAB surface TAB label`, the label being
/// `invalid`, `valid` or `split` (the judges did not agree).
pub fn labels(bytes: &[u8]) -> Result<HashMap<(String, String), String>> {
    let text = String::from_utf8_lossy(bytes);
    let mut found = HashMap::new();
    for (number, line) in text.lines().filter(|l| !l.is_empty()).enumerate() {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields[..] {
            [reading, surface, label @ ("invalid" | "valid" | "split")] => {
                found.insert((reading.to_owned(), surface.to_owned()), label.to_owned());
            }
            _ => {
                return refused(format!(
                    "labels, line {}: reading, surface and invalid, valid or split",
                    number + 1
                ))
            }
        }
    }
    Ok(found)
}

fn rate(part: usize, whole: usize) -> Value {
    let mut value = object! {"count": part, "total": whole};
    if whole > 0 {
        value.set("rate", part as f64 / whole as f64);
        if let Some((low, high)) = stats::wilson(part, whole) {
            value.set("interval", vec![Value::from(low), Value::from(high)]);
        }
    }
    value
}

/// The paired difference of after and before, over the inputs, by families.
fn difference(rows: &[(&str, i64)]) -> Value {
    let whole = rows.len();
    let sum: i64 = rows.iter().map(|(_, change)| change).sum();
    let drawn: Vec<(&str, i64, i64)> = rows
        .iter()
        .map(|(family, change)| (*family, *change, 1))
        .collect();
    let mut value = object! {"inputs": whole, "better": rows.iter().filter(|r| r.1 > 0).count(), "worse": rows.iter().filter(|r| r.1 < 0).count()};
    if whole > 0 {
        value.set("difference", sum as f64 / whole as f64);
    }
    match stats::bootstrap(&drawn, SEED, RESAMPLES, 0.95) {
        Some((low, high)) => value.set("interval", vec![Value::from(low), Value::from(high)]),
        None => value.set("interval", Value::Null),
    }
    value
}

fn first_right(list: &[String], right: &HashSet<String>) -> Option<usize> {
    list.iter().position(|surface| right.contains(surface))
}

/// Nearest rank.
fn percentiles(values: &mut [f64]) -> Value {
    if values.is_empty() {
        return Value::Null;
    }
    values.sort_by(f64::total_cmp);
    let at = |share: f64| {
        values[((share * values.len() as f64).ceil() as usize).clamp(1, values.len()) - 1]
    };
    object! {"count": values.len(), "p50": at(0.5), "p95": at(0.95), "p99": at(0.99), "max": values[values.len() - 1]}
}

#[derive(Clone, Copy)]
struct Scored<'a> {
    line: &'a Line,
    /// Where the first right one stands, before and after; None when not in the list.
    before: Option<usize>,
    after: Option<usize>,
}

fn quality(scored: &[Scored]) -> Value {
    let top = |rank: Option<usize>| i64::from(rank == Some(0));
    let page = |rank: Option<usize>| i64::from(rank.is_some_and(|rank| rank < PAGE));
    let pairs = |f: &dyn Fn(Option<usize>) -> i64| -> Vec<(&str, i64)> {
        scored
            .iter()
            .map(|s| (s.line.family.as_str(), f(s.after) - f(s.before)))
            .collect()
    };
    let count = |f: &dyn Fn(Option<usize>) -> i64, after: bool| -> usize {
        scored
            .iter()
            .filter(|s| f(if after { s.after } else { s.before }) == 1)
            .count()
    };
    let right_before: Vec<&Scored> = scored.iter().filter(|s| s.before == Some(0)).collect();
    let kept = right_before.iter().filter(|s| s.after == Some(0)).count();
    let total = scored.len();
    object! {
        "inputs": total,
        "top1": object! {"before": rate(count(&top, false), total), "after": rate(count(&top, true), total), "paired": difference(&pairs(&top))},
        "recall@8": object! {"before": rate(count(&page, false), total), "after": rate(count(&page, true), total), "paired": difference(&pairs(&page))},
        "valid_kept": rate(kept, right_before.len()),
        "answer_not_in_list": scored.iter().filter(|s| s.before.is_none()).count(),
    }
}

/// Invalid@1 and Invalid@8 where the candidates are labelled. A candidate without a
/// label counts as invalid in `worst` and is left out of `known`.
fn invalid(lines: &[Line], labels: &HashMap<(String, String), String>) -> Value {
    let mut value = Value::map();
    for (name, after) in [("before", false), ("after", true)] {
        let (mut first, mut first_known, mut first_worst) = (0usize, 0usize, 0usize);
        let (mut page, mut page_known, mut page_worst, mut unlabelled, mut split) =
            (0usize, 0usize, 0usize, 0usize, 0usize);
        let mut inputs = 0usize;
        for line in lines {
            let list = if after { &line.reranked } else { &line.base };
            let label = |s: &String| {
                labels
                    .get(&(line.reading.clone(), s.clone()))
                    .map(String::as_str)
            };
            if !line.base.iter().take(PAGE).any(|s| label(s).is_some()) {
                continue;
            }
            inputs += 1;
            for (at, surface) in list.iter().take(PAGE).enumerate() {
                let (bad, known) = match label(surface) {
                    Some("invalid") => (true, true),
                    Some("valid") => (false, true),
                    Some(_) => {
                        split += 1;
                        (false, false)
                    }
                    None => {
                        unlabelled += 1;
                        (true, false)
                    }
                };
                let counted_bad = usize::from(bad && known);
                page += counted_bad;
                page_known += usize::from(known);
                page_worst += usize::from(bad);
                if at == 0 {
                    first += counted_bad;
                    first_known += usize::from(known);
                    first_worst += usize::from(bad);
                }
            }
        }
        value.set(
            name,
            object! {
                "inputs": inputs,
                "invalid@1": object! {"known": rate(first, first_known), "worst": rate(first_worst, inputs)},
                "invalid@8": object! {"known": rate(page, page_known), "worst_unlabelled_invalid": object! {"count": page_worst, "unlabelled": unlabelled, "split": split}},
            },
        );
    }
    value
}

pub fn measure(
    bytes: &[u8],
    rows: &[Variant],
    labels: Option<&HashMap<(String, String), String>>,
) -> Result<Value> {
    let lines = lines(bytes)?;
    let approved = having(rows, &["approved"]);
    let mut known: HashMap<&str, HashSet<String>> = HashMap::new();
    let mut scored = Vec::new();
    for line in lines.iter().filter(|line| !line.answers.is_empty()) {
        let mut right = HashSet::new();
        for answer in &line.answers {
            right.extend(
                known
                    .entry(answer)
                    .or_insert_with(|| spellings(answer, &approved))
                    .iter()
                    .cloned(),
            );
        }
        scored.push(Scored {
            line,
            before: first_right(&line.base, &right),
            after: first_right(&line.reranked, &right),
        });
    }
    let mut categories: BTreeMap<&str, Vec<Scored>> = BTreeMap::new();
    for s in &scored {
        categories
            .entry(s.line.category.as_str())
            .or_default()
            .push(*s);
    }
    let by_category: Map = categories
        .iter()
        .map(|(name, s)| ((*name).to_owned(), quality(s)))
        .collect();
    let called: Vec<&Line> = lines.iter().filter(|l| l.called).collect();
    let mut errors: BTreeMap<String, usize> = BTreeMap::new();
    for line in &lines {
        if let Some(error) = &line.error {
            *errors.entry(error.clone()).or_default() += 1;
        }
    }
    let failed = called.iter().filter(|l| l.error.is_some()).count();
    let abstained = called.iter().filter(|l| l.outcome == "abstained").count();
    let chosen = called.iter().filter(|l| l.outcome == "chosen").count();
    let mut warm: Vec<f64> = called
        .iter()
        .filter(|l| !l.first)
        .filter_map(|l| l.model)
        .collect();
    let mut cold: Vec<f64> = called
        .iter()
        .filter(|l| l.first)
        .filter_map(|l| l.model)
        .collect();
    let mut whole: Vec<f64> = lines
        .iter()
        .filter(|l| !l.first)
        .map(|l| l.total + l.engine.unwrap_or_default())
        .collect();
    let mut engine: Vec<f64> = lines.iter().filter_map(|l| l.engine).collect();
    let mut value = object! {
        "version": VERSION,
        "inputs": lines.len(),
        "with_answers": scored.len(),
        "all": quality(&scored),
        "categories": by_category,
        "calls": object! {
            "called": rate(called.len(), lines.len()),
            "chosen": rate(chosen, called.len()),
            "moved": lines.iter().filter(|l| l.reranked != l.base).count(),
            "abstained": rate(abstained, called.len()),
            "failed": rate(failed, called.len()),
            "errors": errors.into_iter().map(|(name, count)| (name, Value::from(count))).collect::<Map>(),
        },
        "milliseconds": object! {
            "model_warm": percentiles(&mut warm),
            "model_first": percentiles(&mut cold),
            "engine": percentiles(&mut engine),
            "engine_and_model": percentiles(&mut whole),
        },
    };
    if let Some(labels) = labels {
        value.set("invalid", invalid(&lines, labels));
    }
    Ok(value)
}

pub fn describe(value: &Value) -> String {
    let share = |v: &Value| match (v["rate"].as_f64(), v["count"].as_int(), v["total"].as_int()) {
        (Some(rate), Some(count), Some(total)) => format!("{:.1}% ({count}/{total})", rate * 100.0),
        _ => "-".into(),
    };
    let paired = |v: &Value| {
        let ends = v["interval"].as_list().map_or("-".into(), |ends| {
            format!(
                "{:+.1} to {:+.1}",
                ends[0].as_f64().unwrap_or_default() * 100.0,
                ends[1].as_f64().unwrap_or_default() * 100.0
            )
        });
        format!(
            "{:+.1} points ({ends}), {} better, {} worse",
            v["difference"].as_f64().unwrap_or_default() * 100.0,
            v["better"].line(),
            v["worse"].line()
        )
    };
    let all = &value["all"];
    let mut text = format!(
        "{} inputs, {} with answers\ntop1: {} -> {}, {}\nrecall@8: {} -> {}, {}\nvalid kept: {}\n",
        value["inputs"].line(),
        value["with_answers"].line(),
        share(&all["top1"]["before"]),
        share(&all["top1"]["after"]),
        paired(&all["top1"]["paired"]),
        share(&all["recall@8"]["before"]),
        share(&all["recall@8"]["after"]),
        paired(&all["recall@8"]["paired"]),
        share(&all["valid_kept"]),
    );
    for (name, part) in value["categories"].pairs() {
        text += &format!("  {name}: top1 {}\n", paired(&part["top1"]["paired"]));
    }
    let calls = &value["calls"];
    text += &format!(
        "called {}, abstained {}, failed {}\n",
        share(&calls["called"]),
        share(&calls["abstained"]),
        share(&calls["failed"])
    );
    let times = &value["milliseconds"]["model_warm"];
    text += &format!(
        "model (warm): p50 {} p95 {} p99 {} ms",
        times["p50"].line(),
        times["p95"].line(),
        times["p99"].line()
    );
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(
        family: &str,
        category: &str,
        base: &[&str],
        reranked: &[&str],
        outcome: &str,
        model: f64,
        first: bool,
    ) -> String {
        object! {
            "version": VERSION, "id": family, "reading": "よみ", "family": family, "category": category,
            "answers": vec!["今日"], "base": base.to_vec(), "reranked": reranked.to_vec(), "called": true,
            "outcome": outcome, "milliseconds": object! {"total": model + 1.0, "model": model, "engine": 2.0, "first": first},
        }
        .line()
    }

    #[test]
    fn differences_are_paired_and_counted_by_category() {
        let text = [
            line(
                "a",
                "word",
                &["京", "今日"],
                &["今日", "京"],
                "chosen",
                100.0,
                true,
            ),
            line(
                "b",
                "word",
                &["今日", "京"],
                &["京", "今日"],
                "chosen",
                200.0,
                false,
            ),
            line(
                "c",
                "long",
                &["今日", "京"],
                &["今日", "京"],
                "abstained",
                300.0,
                false,
            ),
        ]
        .join("\n");
        let found = measure(text.as_bytes(), &[], None).unwrap();
        let all = &found["all"];
        assert_eq!(all["top1"]["before"]["count"].as_int(), Some(2));
        assert_eq!(all["top1"]["after"]["count"].as_int(), Some(2));
        assert_eq!(all["top1"]["paired"]["better"].as_int(), Some(1));
        assert_eq!(all["top1"]["paired"]["worse"].as_int(), Some(1));
        assert_eq!(all["valid_kept"]["count"].as_int(), Some(1));
        assert_eq!(found["categories"]["long"]["inputs"].as_int(), Some(1));
        assert_eq!(found["calls"]["abstained"]["count"].as_int(), Some(1));
        assert_eq!(
            found["milliseconds"]["model_warm"]["count"].as_int(),
            Some(2)
        );
        assert_eq!(
            found["milliseconds"]["model_first"]["max"].as_f64(),
            Some(100.0)
        );
        assert!(describe(&found).contains("top1"));
    }

    #[test]
    fn a_list_that_gained_or_lost_a_candidate_is_refused() {
        let text = line(
            "a",
            "word",
            &["京", "今日"],
            &["今日", "強"],
            "chosen",
            1.0,
            false,
        );
        assert!(measure(text.as_bytes(), &[], None).is_err());
        assert!(measure(b"{}", &[], None).is_err());
        assert!(measure(b"", &[], None).is_err());
    }

    #[test]
    fn unlabelled_candidates_are_the_worst_case() {
        let text = line(
            "a",
            "word",
            &["京", "今日", "x"],
            &["x", "京", "今日"],
            "chosen",
            1.0,
            false,
        );
        let labels = labels("よみ\t京\tinvalid\nよみ\t今日\tvalid\n".as_bytes()).unwrap();
        let found = measure(text.as_bytes(), &[], Some(&labels)).unwrap();
        let before = &found["invalid"]["before"];
        let after = &found["invalid"]["after"];
        assert_eq!(before["invalid@1"]["known"]["count"].as_int(), Some(1));
        assert_eq!(after["invalid@1"]["known"]["total"].as_int(), Some(0));
        assert_eq!(after["invalid@1"]["worst"]["count"].as_int(), Some(1));
        assert_eq!(
            after["invalid@8"]["worst_unlabelled_invalid"]["unlabelled"].as_int(),
            Some(1)
        );
        assert!(super::labels(b"a\tb\tmaybe\n").is_err());
    }

    #[test]
    fn percentiles_are_of_the_nearest_rank() {
        let mut values: Vec<f64> = (1..=100).map(f64::from).collect();
        let found = percentiles(&mut values);
        assert_eq!(found["p50"].as_f64(), Some(50.0));
        assert_eq!(found["p95"].as_f64(), Some(95.0));
        assert_eq!(found["p99"].as_f64(), Some(99.0));
        assert!(percentiles(&mut []).is_null());
    }
}
