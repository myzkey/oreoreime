//! When v2 may replace v1: reads Data/quality/v2-adoption.json and judges by it (#135).
//!
//! A condition has passed, has failed or was not run, and only the first counts. Where
//! it is about shares of many inputs, the whole interval has to be on the right side:
//! "better" means above zero, "not worse" above the margin that was fixed beforehand.
//! The interval is the wider way out of two: the score interval, which has a width even
//! when nothing differs, and the bootstrap over families, which knows that sentences of
//! one family go together.
use crate::{
    error::{refused, Error, Result},
    evaluate::PAGE,
    object, paths,
    sample::ends,
    sentences::{first, Seen},
    stats::{self, Ends, Plan},
    value::Value,
};
use serde::Deserialize;
use std::{collections::HashSet, path::Path};

pub const ADOPTION: &str = "Data/quality/v2-adoption.json";
pub const ENGINES: [&str; 2] = ["v1", "v2"];
pub const METRICS: [&str; 3] = ["top1", "recall@8", "recall@100"];
pub const CHANGES: [&str; 2] = ["ranking", "search"];
/// What may be required to pass. Fixed here, so that the file only chooses among them.
/// {output} is a file of its own; with it goes the configuration that chooses v2.
pub const CONTRACTS: [(&str, &str); 5] = [
    ("engine-choice", "cargo test --locked --manifest-path Packages/IMEQuality/Cargo.toml engine_choice"),
    ("v2-rust", "cargo test --locked --manifest-path Packages/CorpusIME/Cargo.toml v2"),
    ("security", "Scripts/test-security.sh"),
    ("conversion-corpus", "swift run -c release EngineContractTests --corpus Tests/Fixtures/conversion-corpus.json --output {output}"),
    ("symbol-corpus", "swift run -c release EngineContractTests --corpus Tests/Fixtures/symbol-corpus.json --output {output}"),
];
/// No margin may be so wide that it means nothing.
const WIDEST: f64 = 0.05;

// The file -------------------------------------------------------------------

/// What the file has to say, no more and no less.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    version: u32,
    #[serde(rename = "written")]
    _written: String,
    #[serde(rename = "about")]
    _about: String,
    baseline: String,
    candidate: String,
    pub default: String,
    primary: Vec<String>,
    #[serde(rename = "multiplicity")]
    _multiplicity: String,
    pub confidence: f64,
    bootstrap: Bootstrap,
    pub development: Development,
    pub regression: Regression,
    pub release: Release,
    pub hard: Hard,
    superiority: Superiority,
    pub non_inferiority: NonInferiority,
    pub guardrail: Guardrail,
    pub purpose: Purpose,
    pub safety: Safety,
    pub latency: Latency,
    planning: Planning,
    pub ci: Ci,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bootstrap {
    seed: u64,
    resamples: usize,
    minimum_families: usize,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Development {
    pub file: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Regression {
    pub file: String,
    pub sha256: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub file: String,
    pub sha256: Option<String>,
    pub way: String,
    pub categories: Vec<String>,
    pub minimum: Minimum,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Minimum {
    pub sentences: u64,
    pub per_category: u64,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hard {
    pub contracts: Vec<String>,
    pub regression: Vec<String>,
    pub benchmark: Benchmark,
    pub release: Vec<String>,
    same_candidates: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Benchmark {
    pub dataset: String,
    pub modes: Vec<String>,
    pub no_more: Vec<String>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Why {
    why: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Superiority {
    top1: Why,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Margin {
    pub margin: f64,
    why: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarginWhen {
    pub margin: f64,
    when: String,
    why: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Limit {
    limit: f64,
    why: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NonInferiority {
    #[serde(rename = "recall@8")]
    pub page: Margin,
    pub listed: Margin,
    #[serde(rename = "recall@100")]
    pub all: MarginWhen,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Guardrail {
    #[serde(rename = "category:top1")]
    pub category: Margin,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Purpose {
    pub inputs: usize,
    pub seed: u64,
    pub judged_share: f64,
    pub audit: Audit,
    /// Has no margin: it has to fall.
    #[serde(rename = "invalid@8")]
    invalid: Why,
    #[serde(rename = "invalid_shown@8")]
    pub shown: Margin,
    #[serde(rename = "invalid@1")]
    pub first: Margin,
    #[serde(rename = "invalid_hit@8")]
    pub hit: Margin,
    pub right_removed: Margin,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Audit {
    pub per_label: usize,
    pub agreement: f64,
    pub seed: u64,
    why: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Safety {
    pub full_page: Margin,
    prefix_stability: Margin,
    fallbacks: Limit,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Latency {
    pub budgets: String,
    pub set: String,
    pub relative: Relative,
}

/// A share of the time of v1, and milliseconds more; both have to be passed.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relative {
    pub p50: (f64, f64),
    pub p95: (f64, f64),
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Planning {
    #[serde(rename = "why")]
    _why: String,
    power: f64,
    design_effect: f64,
    smallest_gain: Gain,
    category_drop: f64,
    discordance: Discordance,
    deviation: Deviation,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Gain {
    top1: f64,
    #[serde(rename = "invalid@8")]
    invalid: f64,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Discordance {
    top1: f64,
    #[serde(rename = "category:top1")]
    category: f64,
    #[serde(rename = "recall@8")]
    page: f64,
    listed: f64,
    #[serde(rename = "recall@100")]
    all: f64,
    #[serde(rename = "invalid@1")]
    first: f64,
    #[serde(rename = "invalid_hit@8")]
    hit: f64,
    right_removed: f64,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Deviation {
    #[serde(rename = "invalid@8")]
    invalid: f64,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ci {
    pub fixture: String,
    pub no_worse: Vec<String>,
    pub no_more: Vec<String>,
    pub timeout_seconds: f64,
}

type Check<T> = std::result::Result<T, String>;

fn expect(fine: bool, what: impl Into<String>) -> Check<()> {
    if fine {
        Ok(())
    } else {
        Err(what.into())
    }
}

/// Some of what is allowed, each once.
fn some(value: &[String], allowed: &[&str], place: &str) -> Check<()> {
    let once: HashSet<&String> = value.iter().collect();
    let known = value.iter().all(|item| allowed.contains(&item.as_str()));
    let fine = !value.is_empty() && known && once.len() == value.len();
    expect(fine, format!("{place}: a list of {}", allowed.join(", ")))
}

fn all(value: &[String], allowed: &[&str], place: &str) -> Check<()> {
    some(value, allowed, place)?;
    let whole = value.len() == allowed.len();
    expect(whole, format!("{place}: all of {}", allowed.join(", ")))
}

fn margin(value: f64, why: &str, place: &str) -> Check<()> {
    let fine = value > 0.0 && value <= WIDEST && !why.is_empty();
    expect(
        fine,
        format!("{place}: above 0 and at most {WIDEST}, and why"),
    )
}

/// Inputs that the margins need.
pub struct Planned {
    pub sentences: u64,
    pub per_category: u64,
    pub judged: u64,
}

impl Rules {
    fn check(&self, root: &Path) -> Check<()> {
        let sides = (self.baseline.as_str(), self.candidate.as_str());
        let fine = self.version == 2 && sides == ("v1", "v2");
        let default = ENGINES.contains(&self.default.as_str());
        expect(fine && default, "version 2, from v1 to v2")?;
        all(&self.primary, &["top1", "recall@8", "invalid@8"], "primary")?;
        let sure = (0.9..1.0).contains(&self.confidence);
        expect(sure, "confidence: from 0.9")?;
        let drawn = &self.bootstrap;
        let fine = (999..=99999).contains(&drawn.resamples) && drawn.minimum_families >= 2;
        expect(fine, "bootstrap")?;
        let files = [
            &self.development.file,
            &self.regression.file,
            &self.release.file,
        ];
        let small = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        let named = |file: &str| {
            file.strip_suffix(".json")
                .is_some_and(|name| !name.is_empty() && name.chars().all(small))
        };
        let apart = files.iter().collect::<HashSet<_>>().len() == 3;
        let fine = apart && files.iter().all(|file| named(file));
        expect(fine, "three files, each a name of its own")?;
        let hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
        for hash in [&self.regression.sha256, &self.release.sha256]
            .into_iter()
            .flatten()
        {
            let fine = hash.len() == 64 && hash.chars().all(hex);
            expect(fine, "sha256: null until the set is made")?;
        }
        let release = &self.release;
        let ways = ["exact", "approved"].contains(&release.way.as_str());
        expect(ways && !release.categories.is_empty(), "release")?;
        let hard = &self.hard;
        let contracts = CONTRACTS.map(|(name, _)| name);
        all(&hard.contracts, &contracts, "hard.contracts")?;
        all(&hard.regression, &METRICS, "hard.regression")?;
        let bench = &hard.benchmark;
        let modes = ["suggestion", "conversion", "handover"];
        some(&bench.modes, &modes, "hard.benchmark.modes")?;
        let more = ["errors", "empty"];
        all(&bench.no_more, &more, "hard.benchmark.no_more")?;
        all(&hard.release, &["failed", "empty"], "hard.release")?;
        expect(hard.same_candidates == "ranking", "hard.same_candidates")?;
        let limits = &self.non_inferiority;
        let when = limits.all.when == "search";
        expect(when, "recall@100: when the search changes")?;
        margin(limits.all.margin, &limits.all.why, "recall@100")?;
        let (purpose, safety) = (&self.purpose, &self.safety);
        for (part, place) in [
            (&limits.page, "recall@8"),
            (&limits.listed, "listed"),
            (&self.guardrail.category, "category:top1"),
            (&purpose.shown, "invalid_shown@8"),
            (&purpose.first, "invalid@1"),
            (&purpose.hit, "invalid_hit@8"),
            (&purpose.right_removed, "right_removed"),
            (&safety.full_page, "full_page"),
            (&safety.prefix_stability, "prefix_stability"),
        ] {
            margin(part.margin, &part.why, place)?;
        }
        let most = &safety.fallbacks;
        margin(most.limit, &most.why, "fallbacks")?;
        let why = !self.superiority.top1.why.is_empty() && !purpose.invalid.why.is_empty();
        expect(why, "top1 and invalid@8: why")?;
        let judged = (0.9..=1.0).contains(&purpose.judged_share);
        expect(judged, "purpose: most of it judged")?;
        let audit = &purpose.audit;
        let fine = (100..=200).contains(&audit.per_label)
            && (0.75..1.0).contains(&audit.agreement)
            && !audit.why.is_empty();
        expect(
            fine,
            "purpose.audit: a few hundred at most, most of them agreed on, and why",
        )?;
        let there = |name: &str| root.join(name).is_file();
        expect(there(&self.latency.budgets), "latency.budgets")?;
        expect(self.planning.power >= 0.8, "planning.power: from 0.8")?;
        let needed = self.planned().map_err(|e| format!("planning: {e}"))?;
        for (name, given, needed) in [
            ("sentences", release.minimum.sentences, needed.sentences),
            (
                "per_category",
                release.minimum.per_category,
                needed.per_category,
            ),
            ("judged", purpose.inputs as u64, needed.judged),
        ] {
            let what = format!("{name}: {given} inputs, but its margins need {needed}");
            expect(given >= needed, what)?;
        }
        let ci = &self.ci;
        let fine = ci.timeout_seconds > 0.0 && ci.timeout_seconds <= 60.0;
        expect(fine && there(&ci.fixture), "ci")?;
        // The small comparison has no error of measurement: nothing may be lost there.
        all(&ci.no_worse, &METRICS, "ci.no_worse")?;
        let more = ["failed", "empty", "short", "fallbacks"];
        all(&ci.no_more, &more, "ci.no_more")
    }

    /// From how often the engines are taken to differ.
    pub fn planned(&self) -> std::result::Result<Planned, &'static str> {
        let (plan, limits, purpose) = (&self.planning, &self.non_inferiority, &self.purpose);
        let sizes = Plan {
            power: plan.power,
            confidence: self.confidence,
            design_effect: plan.design_effect,
        };
        let (share, gain) = (&plan.discordance, &plan.smallest_gain);
        let mut sentences = sizes.sample_size(share.top1, gain.top1, 0.0)?;
        for (share, margin) in [
            (share.page, limits.page.margin),
            (share.listed, limits.listed.margin),
            (share.all, limits.all.margin),
            (share.first, purpose.first.margin),
            (share.right_removed, purpose.right_removed.margin),
        ] {
            sentences = sentences.max(sizes.sample_size(share, 0.0, margin)?);
        }
        let category = self.guardrail.category.margin;
        let mean = sizes.mean_size(plan.deviation.invalid, gain.invalid)?;
        Ok(Planned {
            sentences,
            per_category: sizes.guard_size(share.category, category, plan.category_drop)?,
            judged: mean.max(sizes.sample_size(share.hit, 0.0, purpose.hit.margin)?),
        })
    }
}

/// The conditions, checked: a condition that cannot be read is not one that passes.
pub fn adoption(root: &Path, path: &Path) -> Result<Rules> {
    let bytes = paths::limited(root, path, 1 << 20)?;
    let rules = serde_json::from_slice::<Rules>(&bytes).map_err(|e| e.to_string());
    let checked = rules.and_then(|rules| rules.check(root).map(|()| rules));
    checked.map_err(|why| {
        let name = path.file_name().unwrap_or_default().display();
        Error::Refused(format!("{name}: not conditions of adoption ({why})"))
    })
}

// One condition --------------------------------------------------------------

/// None is not measured, and counts as not passed.
pub fn condition(name: &str, passed: Option<bool>, detail: impl Into<String>, kind: &str) -> Value {
    let status = match passed {
        None => "not-run",
        Some(true) => "passed",
        Some(false) => "failed",
    };
    object! {"name": name, "kind": kind, "status": status, "detail": detail.into()}
}

pub fn hard(name: &str, passed: Option<bool>, detail: impl Into<String>) -> Value {
    condition(name, passed, detail, "hard")
}

pub fn passed(one: &Value) -> bool {
    one["status"].as_str() == Some("passed")
}

/// Not one less, for what is fixed and has no error of measurement.
pub fn no_worse(
    name: &str,
    counts: Option<[&Value; 2]>,
    metrics: &[String],
    fewer: &[String],
) -> Vec<Value> {
    let judge = |metric: &String, more: bool| {
        let name = format!("{name}: {metric}");
        let counts = counts.and_then(|[v1, v2]| {
            v1[metric.as_str()]
                .as_int()
                .zip(v2[metric.as_str()].as_int())
        });
        let Some((before, after)) = counts else {
            return hard(&name, None, "not measured");
        };
        let fine = if more {
            after >= before
        } else {
            after <= before
        };
        hard(&name, Some(fine), format!("v1 {before}, v2 {after}"))
    };
    let kept = metrics.iter().map(|metric| judge(metric, true));
    kept.chain(fewer.iter().map(|metric| judge(metric, false)))
        .collect()
}

// Pairs ----------------------------------------------------------------------

/// The family of an input, and of what v2 has more than v1: a part, of a whole.
pub type Row<'a> = (Option<&'a str>, i64, i64);

/// The interval over families, if it is known of every input to which it belongs.
pub fn resampled(rows: &[Row], rules: &Rules) -> Value {
    let known: Option<Vec<(&str, i64, i64)>> = rows
        .iter()
        .map(|(family, part, whole)| Some(((*family)?, *part, *whole)))
        .collect();
    let Some(known) = known.filter(|rows| !rows.is_empty()) else {
        return object! {"families": Value::Null, "bootstrap": Value::Null};
    };
    let families: HashSet<&str> = known.iter().map(|row| row.0).collect();
    let drawn = &rules.bootstrap;
    let enough = families.len() >= drawn.minimum_families;
    let found = enough
        .then(|| stats::bootstrap(&known, drawn.seed, drawn.resamples, rules.confidence))
        .flatten();
    object! {"families": families.len(), "bootstrap": ends(found)}
}

/// The four counts and what follows from them, as plain values for a report.
pub fn shares(v1: &[bool], v2: &[bool], families: &[Option<&str>], rules: &Rules) -> Value {
    let found = stats::Pairs::of(v1, v2);
    let count = |count: u64| count as i64;
    let mut result = object! {
        "inputs": count(found.count()), "both": count(found.both), "onlyV1": count(found.only_v1),
        "onlyV2": count(found.only_v2), "neither": count(found.neither), "difference": found.difference(),
        "interval": ends(stats::interval(&found, rules.confidence)),
    };
    assert_eq!(families.len(), v1.len(), "each input has a family or none");
    let more = v1
        .iter()
        .zip(v2)
        .map(|(one, other)| i64::from(*other) - i64::from(*one));
    let rows: Vec<Row> = families
        .iter()
        .zip(more)
        .map(|(family, more)| (*family, more, 1))
        .collect();
    result.merge(&resampled(&rows, rules));
    result.set("mcnemar", stats::mcnemar(found.only_v1, found.only_v2));
    result
}

fn pair(value: &Value) -> Option<Ends> {
    match value.as_list()? {
        [low, high] => low.as_f64().zip(high.as_f64()),
        _ => None,
    }
}

/// The wider way out of both intervals; None unless there is every one that is asked for.
pub fn limits(found: &Value) -> Option<Ends> {
    let families = pair(&found["bootstrap"])?;
    let Some(score) = found.get("interval") else {
        return Some(families);
    };
    let score = pair(score)?;
    Some((families.0.min(score.0), families.1.max(score.1)))
}

pub fn points(value: Option<f64>) -> String {
    value.map_or("?".into(), |value| format!("{:+.2}", value * 100.0))
}

/// What is asked of a difference.
#[derive(Clone, Copy)]
pub struct Ask {
    pub kind: &'static str,
    /// None: v2 has to be better, not only no worse.
    pub margin: Option<f64>,
    /// For what is bad: less of it is better.
    pub fewer: bool,
    /// Fewest inputs to judge by.
    pub need: u64,
}

/// Whether v2 is better or not worse than the margin allows.
pub fn judge(name: &str, found: Option<&Value>, ask: Ask) -> Value {
    let Ask { kind, fewer, .. } = ask;
    let margin = ask.margin.unwrap_or(0.0);
    let not_run = |why: String| condition(name, None, why, kind);
    let Some(found) = found.filter(|found| found.as_map().is_some()) else {
        return not_run("not measured".into());
    };
    let inputs = found["inputs"].as_int().unwrap_or_default();
    if (inputs as u64) < ask.need {
        return not_run(format!("{inputs} inputs of the {} it needs", ask.need));
    }
    let Some((low, high)) = limits(found) else {
        return not_run(match found["families"].as_int() {
            None => "the families of the inputs are not known".into(),
            Some(families) => format!("{families} families, too few to judge by"),
        });
    };
    let (passed, wanted) = if fewer {
        (high < margin, format!("below {}", points(Some(margin))))
    } else {
        (low > -margin, format!("above {}", points(Some(-margin))))
    };
    let seen = points(found["difference"].as_f64());
    let (low, high) = (points(Some(low)), points(Some(high)));
    let detail = format!("{seen} points ({low} to {high}), all of it has to be {wanted}");
    condition(name, Some(passed), detail, kind)
}

/// Stops what is shown to be worse, or looks worse by more than the margin. Passing says
/// no more than that neither was seen.
pub fn guard(name: &str, found: Option<&Value>, margin: f64, need: u64) -> Value {
    let kind = "guardrail";
    let ask = Ask {
        kind,
        margin: Some(margin),
        fewer: false,
        need,
    };
    let one = judge(name, found, ask);
    let seen = found.and_then(|found| Some((limits(found)?, found["difference"].as_f64()?)));
    let Some(((low, high), seen)) = seen.filter(|_| one["status"].as_str() != Some("not-run"))
    else {
        return one;
    };
    let why = if high < 0.0 {
        "shown to be worse".into()
    } else if seen < -margin {
        format!("a drop over {:.2} seen", margin * 100.0)
    } else {
        "not shown to be worse".into()
    };
    let detail = format!(
        "{} points ({} to {}): {why}",
        points(Some(seen)),
        points(Some(low)),
        points(Some(high))
    );
    condition(name, Some(high >= 0.0 && seen >= -margin), detail, kind)
}

/// Whether the spelling wanted came first, on the first page, at all, for each input.
/// No list is a miss.
pub fn hits(rights: &[HashSet<String>], lists: &[&Seen]) -> [Vec<bool>; 3] {
    assert_eq!(rights.len(), lists.len(), "each input has a list or none");
    let ranks: Vec<Option<usize>> = rights
        .iter()
        .zip(lists)
        .map(|(right, seen)| first(seen.as_deref().unwrap_or_default(), right))
        .collect();
    let within = |last: usize| -> Vec<bool> {
        ranks
            .iter()
            .map(|rank| rank.is_some_and(|rank| rank <= last))
            .collect()
    };
    [within(1), within(PAGE), within(100)]
}

// What it comes to -----------------------------------------------------------

pub fn decide(conditions: Vec<Value>, rules: &Rules) -> Value {
    let fine = !conditions.is_empty() && conditions.iter().all(passed);
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let reason = |one: &Value| {
        let [name, status, detail] = ["name", "status", "detail"].map(|part| text(&one[part]));
        format!("{name}: {status} ({detail})")
    };
    let reasons: Vec<String> = conditions
        .iter()
        .filter(|one| !passed(one))
        .map(reason)
        .collect();
    let decision = if fine {
        "adopt v2 as default".into()
    } else {
        format!("keep {} as default", rules.default)
    };
    object! {"conditions": conditions, "passed": fine, "decision": decision, "reasons": reasons}
}

/// Refuses a word that is no change v2 can make.
pub fn change(given: Option<&str>) -> Result<()> {
    match given {
        Some(other) if !CHANGES.contains(&other) => {
            refused(format!("{other}: one of {}", CHANGES.join(", ")))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn root() -> std::path::PathBuf {
        paths::root().unwrap()
    }

    pub fn rules() -> Rules {
        adoption(&root(), &root().join(ADOPTION)).unwrap()
    }

    /// The file of this repository with one part of it changed. A part that is not there
    /// is not taken for a change.
    pub fn changed(place: &str, value: Option<Value>) -> Value {
        fn put(at: &Value, parts: &[&str], value: Option<Value>) -> Value {
            let (name, rest) = parts.split_first().unwrap();
            let own = at.get(name).unwrap_or_else(|| panic!("no {name}"));
            if rest.is_empty() && value.is_none() {
                return at.without(&[name]);
            }
            let mut new = at.clone();
            let part = match value {
                Some(value) if rest.is_empty() => value,
                value => put(own, rest, value),
            };
            new.set(name, part);
            new
        }
        let whole = std::fs::read(root().join(ADOPTION)).unwrap();
        let whole = Value::parse(&whole).unwrap();
        put(&whole, &place.split('/').collect::<Vec<_>>(), value)
    }

    fn accepted(rules: &Value) -> bool {
        let name = format!(
            "ime-quality-rules-{}-{:?}.json",
            std::process::id(),
            std::thread::current().id()
        );
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, rules.line()).unwrap();
        let found = adoption(&root(), &path);
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(found, Ok(_) | Err(Error::Refused(_))));
        found.is_ok()
    }

    #[test]
    fn the_file_of_this_repository() {
        let rules = rules();
        assert_eq!(rules.default, "v1");
        // Used up before these conditions were written: nothing may be judged by them.
        for used in ["holdout.json", "fresh-holdout.json", "fresh-holdout-2.json"] {
            assert!(![&rules.regression.file, &rules.release.file].contains(&&used.to_owned()));
        }
        let (needed, least) = (rules.planned().unwrap(), &rules.release.minimum);
        assert_eq!(least.sentences, needed.sentences);
        assert_eq!(least.per_category, needed.per_category);
        assert_eq!(rules.purpose.inputs as u64, needed.judged);
    }

    #[test]
    fn wrong_conditions_are_refused() {
        assert!(accepted(&changed("version", Some(2i64.into()))));
        let list = |names: &[&str]| Some(Value::from(names.to_vec()));
        let mut contracts = CONTRACTS.map(|(name, _)| name).to_vec();
        contracts.push("anything");
        for (place, value) in [
            ("version", Some(1i64.into())),
            ("hard/contracts", list(&contracts)),
            ("hard/contracts", list(&["engine-choice", "v2-rust"])),
            (
                "hard/contracts",
                list(&[
                    "security",
                    "security",
                    "v2-rust",
                    "engine-choice",
                    "symbol-corpus",
                ]),
            ),
            ("release/minimum/sentences", Some(100i64.into())),
            ("release/sha256", Some("x".into())),
            ("regression/sha256", Some("X".repeat(64).into())),
            ("release/file", Some("development.json".into())),
            ("release/file", Some("../release.json".into())),
            ("release/categories", list(&[])),
            ("release/way", Some("proposed".into())),
            ("non_inferiority/recall@8/margin", Some(0.2.into())),
            ("non_inferiority/recall@8/margin", Some(0i64.into())),
            ("non_inferiority/recall@8/margin", Some(true.into())),
            ("non_inferiority/recall@8/why", Some("".into())),
            ("non_inferiority/recall@100", None),
            ("non_inferiority/recall@100/when", Some("never".into())),
            ("safety/prefix_stability", None),
            ("safety/fallbacks/limit", Some(0.5.into())),
            ("purpose/invalid@1", None),
            (
                "purpose/invalid@8",
                Some(object! {"margin": 0.01, "why": "x"}),
            ),
            ("purpose/judged_share", Some(0.1.into())),
            ("purpose/inputs", Some(100i64.into())),
            ("superiority", Some(Value::map())),
            ("purpose/audit", None),
            ("purpose/audit/per_label", Some(10i64.into())),
            ("purpose/audit/agreement", Some(0.5.into())),
            ("guardrail", None),
            ("release/minimum/per_category", Some(100i64.into())),
            ("latency", None),
            ("latency/relative/p95", None),
            ("latency/budgets", Some("no-such-file.json".into())),
            ("ci/no_worse", list(&["top1"])),
            ("ci/no_more", list(&["failed"])),
            (
                "ci/fixture",
                Some("Tests/Fixtures/no-such-file.json".into()),
            ),
            ("ci/timeout_seconds", Some(600i64.into())),
            ("default", Some("v3".into())),
            ("candidate", Some("v1".into())),
            ("confidence", Some(0.5.into())),
            ("primary", list(&["top1"])),
            ("bootstrap/resamples", Some(10i64.into())),
            ("bootstrap/minimum_families", Some(1i64.into())),
            ("planning/power", Some(0.5.into())),
            ("planning/discordance/top1", None),
            ("hard/same_candidates", Some("search".into())),
            ("hard/benchmark/modes", list(&["diagnostic"])),
            ("hard/benchmark/no_more", list(&["errors"])),
            ("hard/regression", list(&["top1"])),
            ("hard/release", list(&["failed"])),
        ] {
            let said = value.as_ref().map(Value::line);
            assert!(!accepted(&changed(place, value)), "{place}: {said:?}");
        }
        // What the file says beside is not passed over: it may be meant as a condition.
        let mut more = changed("version", Some(2i64.into()));
        more.set("exceptions", vec!["top1"]);
        assert!(!accepted(&more));
    }

    #[test]
    fn what_was_not_measured_does_not_pass() {
        let names = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        let (more, fewer) = (names(&["top1"]), names(&["empty"]));
        let status = |found: &[Value]| -> Vec<String> {
            found
                .iter()
                .map(|one| one["status"].as_str().unwrap().into())
                .collect()
        };
        let found = no_worse("x", None, &more, &fewer);
        assert_eq!(status(&found), ["not-run", "not-run"]);
        let (v1, v2) = (
            object! {"top1": 2usize, "empty": 0usize},
            object! {"top1": 1usize, "empty": 1usize},
        );
        // A count that is missing is not zero.
        let missing = no_worse("x", Some([&v1, &Value::map()]), &more, &fewer);
        assert_eq!(status(&missing), ["not-run", "not-run"]);
        let found = no_worse("x", Some([&v1, &v2]), &more, &fewer);
        assert_eq!(status(&found), ["failed", "failed"]);
        let fine = no_worse("x", Some([&v1, &v1]), &more, &fewer);
        let is = |list: Vec<Value>| decide(list, &rules())["passed"].as_bool().unwrap();
        assert!(is(fine.clone()));
        assert!(!is(found));
        assert!(!is(vec![]));
        assert!(!is([fine, missing].concat()));
    }

    /// So many inputs right with one engine only, and the rest with neither.
    pub fn found(
        only_v1: usize,
        only_v2: usize,
        count: usize,
        family: impl Fn(usize) -> Option<String>,
    ) -> Value {
        let v1: Vec<bool> = (0..count).map(|i| i < only_v1).collect();
        let v2: Vec<bool> = (0..count)
            .map(|i| (only_v1..only_v1 + only_v2).contains(&i))
            .collect();
        let families: Vec<Option<String>> = (0..count).map(family).collect();
        let families: Vec<Option<&str>> = families.iter().map(Option::as_deref).collect();
        shares(&v1, &v2, &families, &rules())
    }

    fn apart(i: usize) -> Option<String> {
        Some(i.to_string())
    }

    fn status(found: &Value, margin: Option<f64>, fewer: bool, need: u64) -> String {
        let ask = Ask {
            kind: "test",
            margin,
            fewer,
            need,
        };
        judge("x", Some(found), ask)["status"]
            .as_str()
            .unwrap()
            .into()
    }

    #[test]
    fn better_is_more_than_one_more() {
        let better = |one, other| status(&found(one, other, 20000, apart), None, false, 0);
        assert_eq!(better(100, 101), "failed");
        assert_eq!(better(100, 200), "passed");
        assert_eq!(better(200, 100), "failed");
        assert_eq!(better(0, 0), "failed");
    }

    #[test]
    fn not_worse_is_by_the_whole_interval() {
        let kept =
            |one, other, count| status(&found(one, other, count, apart), Some(0.005), false, 0);
        assert_eq!(kept(100, 95, 20000), "passed");
        assert_eq!(kept(200, 120, 20000), "failed");
        // The same shares of fewer inputs: 0.25 points fewer, and it could be 1.
        assert_eq!(kept(10, 5, 2000), "failed");
    }

    #[test]
    fn of_wrong_ones_fewer_is_better() {
        let of = |one, other| found(one, other, 20000, apart);
        assert_eq!(status(&of(200, 100), None, true, 0), "passed");
        assert_eq!(status(&of(100, 200), Some(0.005), true, 0), "failed");
    }

    #[test]
    fn too_little_is_not_judged() {
        let ask = Ask {
            kind: "test",
            margin: None,
            fewer: false,
            need: 0,
        };
        for nothing in [None, Some(&Value::Null)] {
            assert_eq!(judge("x", nothing, ask)["status"].as_str(), Some("not-run"));
        }
        let of = |family: fn(usize) -> Option<String>| found(0, 50, 1000, family);
        assert_eq!(status(&of(apart), None, false, 1000), "passed");
        assert_eq!(status(&of(apart), None, false, 1001), "not-run");
        let few = of(|i| Some((i % 10).to_string()));
        assert_eq!(status(&few, None, false, 0), "not-run");
        assert_eq!(status(&of(|_| None), None, false, 0), "not-run");
        let one = of(|i| Some(i.to_string()).filter(|_| i != 7));
        assert_eq!(status(&one, None, false, 0), "not-run");
    }

    #[test]
    fn one_family_does_not_make_it_better() {
        let family = |i: usize| Some(if i < 12 { "one".into() } else { i.to_string() });
        let of = |family: &dyn Fn(usize) -> Option<String>| {
            status(&found(0, 12, 1000, family), None, false, 0)
        };
        assert_eq!(
            (of(&apart), of(&family)),
            ("passed".into(), "failed".into())
        );
    }

    #[test]
    fn a_category_is_stopped_when_worse_and_not_for_want_of_proof() {
        let of = |one, other| found(one, other, 600, apart);
        let guarded = |one, other, need| {
            guard("x", Some(&of(one, other)), 0.03, need)["status"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert_eq!(guarded(21, 21, 600), "passed");
        // A drop of 1.7 points, by which it is neither shown to be worse nor shown not to be.
        assert_eq!(guarded(40, 30, 600), "passed");
        assert_eq!(status(&of(40, 30), Some(0.03), false, 0), "failed");
        // The whole interval below zero, though the drop is under the margin.
        assert_eq!(guarded(12, 0, 600), "failed");
        // Over the margin, though the interval reaches zero.
        assert_eq!(guarded(60, 41, 600), "failed");
        assert!(limits(&of(60, 41)).unwrap().1 > 0.0);
        assert_eq!(guarded(0, 50, 601), "not-run");
        assert_eq!(
            guard("x", None, 0.03, 1)["status"].as_str(),
            Some("not-run")
        );
    }
}
