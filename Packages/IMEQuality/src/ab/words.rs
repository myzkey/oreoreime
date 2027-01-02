//! A comparison, for people.
use super::conditions::{points, ENGINES, METRICS};
use super::text;
use crate::{evaluate::SHOWN, report::percent, sample::range, value::Value};

/// A count. Reports that were written before #141 have 0 and 1 as false and true.
fn number(value: &Value) -> String {
    let flag = value.as_bool().map(i64::from);
    value.as_int().or(flag).unwrap_or_default().to_string()
}

fn counts(group: &Value) -> String {
    let whole = group.get("expected").unwrap_or(&group["inputs"]);
    let mut parts: Vec<String> = METRICS
        .iter()
        .map(|metric| format!("{metric} {}/{}", number(&group[*metric]), number(whole)))
        .collect();
    let rest = ["empty", "short", "failed"];
    parts.extend(rest.map(|name| format!("{name} {}", number(&group[name]))));
    parts.join("  ")
}

fn time(value: &Value) -> String {
    let of = |name: &str| value[name].as_f64();
    let (Some(p50), Some(p95), Some(max)) = (of("p50"), of("p95"), of("max")) else {
        return "not measured".into();
    };
    let requests = number(&value["requests"]);
    format!("p50 {p50:.1}  p95 {p95:.1}  max {max:.1} ms ({requests})")
}

fn status(conditions: &Value) -> impl Iterator<Item = String> + '_ {
    conditions.items().map(|one| {
        let [status, name, detail] = ["status", "name", "detail"].map(|part| text(&one[part]));
        format!("  {status:8} {name}: {detail}")
    })
}

/// Three digits that count, as `%.3g` writes them.
fn short(value: f64) -> String {
    let scientific = format!("{value:.2e}");
    let (digits, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or_default();
    let trimmed = |text: &str| match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.').to_owned(),
        false => text.to_owned(),
    };
    if value == 0.0 || (-4..3).contains(&exponent) {
        let places = (2 - exponent).max(0) as usize;
        return trimmed(&format!("{value:.places$}"));
    }
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{}e{sign}{:02}", trimmed(digits), exponent.abs())
}

/// The four counts and the intervals. The p of McNemar decides nothing.
fn pairs(name: &str, found: &Value) -> String {
    let ends = |value: &Value| match value.as_list() {
        Some([low, high]) => format!("{} to {}", points(low.as_f64()), points(high.as_f64())),
        _ => "not known".into(),
    };
    let count = |name: &str| number(&found[name]);
    format!(
        "    {name:28} both {}  only v1 {}  only v2 {}  neither {}  difference {} points  score {}  families {}  (McNemar p {})",
        count("both"),
        count("onlyV1"),
        count("onlyV2"),
        count("neither"),
        points(found["difference"].as_f64()),
        ends(&found["interval"]),
        ends(&found["bootstrap"]),
        short(found["mcnemar"].as_f64().unwrap_or(1.0)),
    )
}

pub fn describe_fixed(result: &Value) -> String {
    let fixture = &result["fixture"];
    let mut lines = vec![format!(
        "v1 against v2, fixed: {} made-up readings of {}",
        number(&fixture["readings"]),
        text(&fixture["file"])
    )];
    for engine in ENGINES {
        let found = &result["metrics"][engine];
        let all = &found["groups"]["all"];
        let (instead, times) = (number(&all["fallbacks"]), time(&found["milliseconds"]));
        lines.push(format!(
            "  {engine}  {}  fallbacks {instead}  {times}",
            counts(all)
        ));
    }
    let answered = result["answeredBy"].pairs();
    let answered: Vec<String> = answered
        .map(|(name, count)| format!("{name} {}", number(count)))
        .collect();
    lines.push(format!("  answered by: {}", answered.join(", ")));
    let changed = &result["changed"];
    lines.push(format!(
        "  readings whose candidates changed: {}; answers that differ besides who gave them: {}",
        number(&changed["count"]),
        number(&result["answersThatDiffer"])
    ));
    for row in changed["listed"].items().take(20) {
        let list = |name: &str| {
            let words: Vec<&str> = row[name].items().map(text).collect();
            if words.is_empty() {
                "(none)".into()
            } else {
                words.join(" ")
            }
        };
        let (reading, v1, v2) = (text(&row["reading"]), list("v1"), list("v2"));
        lines.push(format!("    {reading}: {v1}  ->  {v2}"));
    }
    lines.extend(status(&result["conditions"]));
    lines.push(if result["passed"].as_bool() == Some(true) {
        "passed".into()
    } else {
        "FAILED: v2 may not replace v1 like this; the times are only reported".into()
    });
    lines.join("\n")
}

fn benchmark(bench: &Value, lines: &mut Vec<String>) {
    if bench["metrics"].as_map().is_some() {
        for side in ["open", "holdout"] {
            for engine in ENGINES {
                let part = &bench["metrics"][engine][side];
                for mode in ["suggestion", "conversion"] {
                    let found = &part["places"][format!("{mode}/{SHOWN}").as_str()]["all"];
                    if found.as_map().is_none() {
                        continue;
                    }
                    let names = [&METRICS[..], &["invalid@8", "empty", "short", "errors"]].concat();
                    let rates = names.iter().map(|name| {
                        let rate = &found[*name];
                        format!("{name} {}/{}", number(&rate["part"]), number(&rate["of"]))
                    });
                    let rates = rates.collect::<Vec<_>>().join("  ");
                    lines.push(format!("  benchmark {side:7} {engine} {mode:10} {rates}"));
                }
                let times = time(&part["milliseconds"]);
                lines.push(format!("  benchmark {side:7} {engine} times {times}"));
            }
        }
        let changed = &bench["changed"];
        lines.push(format!(
            "  benchmark: changed lists {} ({} held out, only counted)",
            number(&changed["count"]),
            number(&changed["heldOut"])
        ));
        for (engine, value) in bench["invalid@8Estimate"].pairs() {
            let rate = range(value, "").unwrap_or("not known".into());
            lines.push(format!("  benchmark {engine} invalid@8 estimated {rate}"));
        }
    }
    for (mode, found) in bench["openPairs"].pairs() {
        lines.push(format!("  benchmark open {mode}, for information"));
        lines.extend(found.pairs().map(|(metric, one)| pairs(metric, one)));
    }
}

fn sentences(name: &str, part: &Value, lines: &mut Vec<String>) {
    for engine in ENGINES {
        let scores = &part["scores"][engine];
        let ways = ["exact", "approved"].map(|way| {
            let count =
                |metric: &&str| format!("{metric} {}", number(&scores[way][*metric]["count"]));
            let counts: Vec<String> = METRICS.iter().map(count).collect();
            format!("{way} {}", counts.join(" "))
        });
        lines.push(format!(
            "  sentences {name:11} {engine} {}  of {}, failed {}, empty {}  {}",
            ways.join("  "),
            number(&scores["sentences"]),
            number(&scores["failed"]),
            number(&scores["empty"]),
            time(&part["milliseconds"][engine])
        ));
    }
    for (way, found) in part["pairs"].pairs() {
        for (metric, one) in found.pairs() {
            lines.push(pairs(&format!("{way} {metric}"), one));
        }
    }
    for (category, found) in part["categories"].pairs() {
        lines.push(pairs(&format!("{category} top1"), &found["approved"]));
    }
    lines.push(pairs("right while typing", &part["rightWhileTyping"]));
    lines.push(pairs("full first page", &part["fullPage"]));
    let mean = ENGINES.map(|engine| {
        let mean = &part["candidates"]["mean"][engine];
        let of = |name: &str| mean[name].as_f64().unwrap_or_default();
        let (after, typing) = (of("conversion"), of("automatic"));
        format!("{engine} {after:.1} and {typing:.1} while typing")
    });
    lines.push(format!(
        "  sentences {name}: other candidates in {} lists; on average {}",
        number(&part["candidates"]["another"]),
        mean.join(", ")
    ));
    let counted = if name == "development" {
        ""
    } else {
        " (only counted)"
    };
    lines.push(format!(
        "  sentences {name}: changed {}{counted}",
        number(&part["changed"]["count"])
    ));
}

fn labels(result: &Value, lines: &mut Vec<String>) {
    let audit = &result["audit"];
    if audit.as_map().is_some() {
        let agreed = |part: &Value, turned: bool| {
            let one = |(name, one): &(String, Value)| {
                let share = format!("{}/{}", number(&one["agreed"]), number(&one["drawn"]));
                if turned {
                    format!("{name} {share}")
                } else {
                    format!("{share} {name}")
                }
            };
            part.pairs().map(one).collect::<Vec<_>>().join(", ")
        };
        lines.push(format!(
            "  labels by {}; a person agreed with {}; of candidates only one engine shows: {}; sets of labels tried: {}",
            text(&result["labels"]["by"]),
            agreed(&audit["labels"], false),
            agreed(&audit["engines"], true),
            audit["drawnHere"].items().len()
        ));
    }
    let found = &result["invalid"];
    if found.as_map().is_some() {
        for name in ["invalid@1", "invalid_hit@8"] {
            lines.push(pairs(&format!("{name}, only what differs"), &found[name]));
        }
        let level = found["level"].pairs().map(|(engine, share)| {
            let share = share.as_f64().map_or("?".into(), percent);
            format!("{engine} {share}")
        });
        let (level, gone) = (
            level.collect::<Vec<_>>().join(", "),
            &found["leftFirstPage"],
        );
        lines.push(format!(
            "  invalid@8 of what was judged: {level}; gone from the first page: {} right, {} wrong",
            number(&gone["right"]),
            number(&gone["invalid"])
        ));
    }
}

fn ms(value: &Value) -> String {
    value.as_f64().map_or("?".into(), |v| format!("{v:.1}"))
}

/// How the engines behave while used, side by side: development sentences only.
pub fn behaviour(found: &Value, lines: &mut Vec<String>) {
    if let Some(error) = found["error"].as_str() {
        lines.push(format!("  behaviour: not measured: {error}"));
        return;
    }
    if found.as_map().is_none() {
        return;
    }
    let plan = &found["plan"];
    lines.push(format!(
        "  behaviour through the worker, development only, for information: {} sentences, {} typed, {} rounds interleaved",
        number(&found["sentences"]),
        number(&found["typed"]),
        number(&plan["rounds"])
    ));
    for name in found["sides"].items().map(text) {
        let side = &found["measured"][name];
        let (whole, typing, answers) = (&side["whole"], &side["typing"], &side["answers"]);
        let (start, give_up) = (&side["start"], &side["giveUp"]);
        lines.push(format!(
            "    {name:22} top1 {} recall@8 {} listed {} of {}  p50 {} p95 {} ms",
            number(&whole["top1"]),
            number(&whole["recall@8"]),
            number(&whole["listed"]),
            number(&whole["inputs"]),
            ms(&whole["p50"]),
            ms(&whole["p95"])
        ));
        let share = typing["share"].as_f64().map_or("?".into(), percent);
        lines.push(format!(
            "    {:22} typing: first candidate changed at {} of {} key presses ({share}); unchanged by the last key in {} of {}, the last change at {} of a text on average; p50 {} p95 {} ms",
            "",
            number(&typing["changed"]),
            number(&typing["presses"]),
            number(&typing["steadyAtEnd"]),
            number(&typing["texts"]),
            typing["lastChange"].as_f64().map_or("?".into(), percent),
            ms(&typing["p50"]),
            ms(&typing["p95"])
        ));
        lines.push(format!(
            "    {:22} start {} ms to the first answer, {} ms to a ranked one; peak footprint {} MB",
            "",
            ms(&start["firstMedian"]),
            ms(&start["rankedMedian"]),
            ms(&side["peakFootprintMedianMB"])
        ));
        lines.push(format!(
            "    {:22} fallbacks {} (answers that say who answered: {}), late for the app {}, unanswered {}, restarts {}, lists unlike in another round {}",
            "",
            number(&answers["fallbacks"]),
            number(&answers["searchedSaid"]),
            number(&answers["lateForTheApp"]),
            number(&answers["unanswered"]),
            number(&answers["restarts"]),
            number(&answers["listsDifferingInAnotherRound"])
        ));
        lines.push(format!(
            "    {:22} given up {}: free after p50 {} p95 {} ms, answered anyway {}, wrong after {}",
            "",
            number(&give_up["asked"]),
            ms(&give_up["p50"]),
            ms(&give_up["p95"]),
            number(&give_up["finishedAnyway"]),
            number(&give_up["wrongAfter"])
        ));
    }
    let baseline = text(&found["baseline"]);
    for (name, pairs_of) in found["against"].pairs() {
        lines.push(format!(
            "  behaviour {name} against {baseline}: lists that differ {}",
            number(&pairs_of["listsDiffering"])
        ));
        for (metric, one) in pairs_of.pairs().filter(|(_, v)| v.as_map().is_some()) {
            lines.push(pairs(metric, one));
        }
    }
}

/// `ab --behaviour` alone.
pub fn describe_behaviour(result: &Value) -> String {
    let manifest = &result["manifest"];
    let commit: String = text(&manifest["commit"]).chars().take(12).collect();
    let mut lines = vec![format!(
        "how the workers behave at {commit}; nothing personal; load {} before, {} after",
        manifest["loadBefore"].line(),
        manifest["loadAfter"].line()
    )];
    for (name, side) in manifest["sides"].pairs() {
        lines.push(format!("  {name:22} {}", text(&side["about"])));
    }
    behaviour(&result["behaviour"], &mut lines);
    lines.join("\n")
}

pub fn describe(result: &Value) -> String {
    let manifest = &result["manifest"];
    let commit: String = text(&manifest["commit"]).chars().take(12).collect();
    let change = manifest["change"].as_str().unwrap_or("not said");
    let mut lines = vec![format!("v1 against v2 at {commit}; engine, model and dictionary alike, profile alike but for \"engine\"; nothing personal; change: {change}")];
    if let Some(worker) = manifest["worker"].as_str() {
        lines.push(format!("  both with the worker in {worker}"));
    }
    benchmark(&result["benchmark"], &mut lines);
    for (name, part) in result["sentences"].pairs() {
        sentences(name, part, &mut lines);
    }
    labels(result, &mut lines);
    let diagnosis = &result["diagnosis"];
    if let Some(error) = diagnosis["error"].as_str() {
        lines.push(format!("  diagnosis: not done: {error}"));
    } else if diagnosis.pairs().len() > 0 {
        for engine in ENGINES {
            let stages = diagnosis[engine]["stages"].pairs();
            let stages: Vec<String> = stages
                .map(|(stage, count)| format!("{stage} {}", number(count)))
                .collect();
            let stages = stages.join(", ");
            lines.push(format!("  diagnosis {engine}: lost at {stages}"));
        }
        lines.push(format!(
            "  diagnosis: stage changed for {} of {}",
            diagnosis["stageChanged"].items().len(),
            number(&diagnosis["count"])
        ));
    }
    behaviour(&result["behaviour"], &mut lines);
    for (engine, value) in result["latency"].pairs() {
        let is = |name: &str| value[name].as_bool() == Some(true);
        let problems: Vec<&str> = value["problems"].items().map(text).collect();
        let found = if is("withinBudgets") {
            "within budgets".into()
        } else if !is("measured") {
            "not measured".into()
        } else {
            format!("over budgets: {}", problems.join("; "))
        };
        lines.push(format!("  engine benchmark {engine}: {found}"));
        let scenario = |id: &str| &value["scenarios"][id];
        let (cold, given_up) = (scenario("first-conversion"), scenario("give-up"));
        let failed: i64 = value["scenarios"]
            .pairs()
            .filter_map(|(_, one)| one["failures"].as_int())
            .sum();
        let timeouts: i64 = value["scenarios"]
            .pairs()
            .filter_map(|(_, one)| one["timeouts"].as_int())
            .sum();
        let peak = value["peakFootprintBytes"]
            .pairs()
            .filter_map(|(_, bytes)| bytes.as_int())
            .max();
        if cold.as_map().is_some() {
            lines.push(format!(
                "    start to first conversion p50 {} ms; given up: free after p50 {} p95 {} ms, finished anyway {}; failures {failed}, time-outs {timeouts}; peak footprint {} MB",
                ms(&cold["p50"]),
                ms(&given_up["p50"]),
                ms(&given_up["p95"]),
                number(&given_up["counts"]["finished"]),
                peak.map_or("?".into(), |b| (b >> 20).to_string())
            ));
        }
    }
    lines.extend(status(&result["conditions"]));
    let external = &result["external"];
    if external.as_map().is_some() {
        lines.push("  the external holdout, for information: it decides nothing".into());
        match external["error"].as_str() {
            Some(error) => lines.push(format!("  sentences external: not measured: {error}")),
            None => sentences("external", external, &mut lines),
        }
    }
    let reasons = result["reasons"].items();
    let reasons: String = reasons.map(|r| format!("\n  {}", text(r))).collect();
    lines.push(format!("{}{reasons}", text(&result["decision"])));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_of_older_reports_are_read() {
        let old = Value::parse(br#"[true, false, 7]"#).unwrap();
        let read: Vec<String> = old.items().map(number).collect();
        assert_eq!(read, ["1", "0", "7"]);
    }

    #[test]
    fn three_digits_as_python_writes_them() {
        for (value, wanted) in [
            (1.0, "1"),
            (0.0, "0"),
            (0.5, "0.5"),
            (0.03125, "0.0312"),
            (0.00012345, "0.000123"),
            (0.0000999999, "0.0001"),
            (0.0000123456, "1.23e-05"),
            (7.5231e-37, "7.52e-37"),
            (0.99999, "1"),
            (1e-120, "1e-120"),
        ] {
            assert_eq!(short(value), wanted);
        }
    }
}
