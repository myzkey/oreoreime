//! What v2 is for: fewer candidates that are no Japanese. Which candidates are judged,
//! what the labels say of the two engines, and how far a person agrees with the labels.
use super::conditions::{condition, judge, passed, resampled, shares, Ask, Row, Rules, ENGINES};
use crate::{
    error::{refused, Result},
    evaluate::PAGE,
    object,
    random::Random,
    report::percent,
    sample::{ends, Key, Labels, Row as Drawn},
    stats,
    value::{Map, Value},
};
use oreoreime_core::sha256;
use std::collections::{BTreeMap, BTreeSet, HashSet};

const AUDIT_FORMAT: &str = "oreoreime-ab-audit-1";
/// The names of what is judged by the labels.
const JUDGED: [&str; 4] = ["invalid@8", "invalid_shown@8", "invalid@1", "invalid_hit@8"];

/// The first pages of both engines for one input.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub reading: String,
    pub family: Option<String>,
    pub category: Option<String>,
    pub right: Vec<String>,
    pub lists: [Vec<String>; 2],
}

impl Page {
    pub fn value(&self) -> Value {
        object! {
            "reading": &self.reading, "family": self.family.clone(), "category": self.category.clone(),
            "right": self.right.clone(), "v1": self.lists[0].clone(), "v2": self.lists[1].clone(),
        }
    }

    pub fn of(value: &Value) -> Option<Self> {
        let list = |name: &str| -> Option<Vec<String>> {
            let words = value[name].as_list()?.iter();
            words.map(|word| word.as_str().map(str::to_owned)).collect()
        };
        let optional = |name: &str| match value.get(name)? {
            Value::Null => Some(None),
            value => value.as_str().map(|text| Some(text.to_owned())),
        };
        Some(Self {
            reading: value["reading"].as_str()?.into(),
            family: optional("family")?,
            category: optional("category")?,
            right: list("right")?,
            lists: [list("v1")?, list("v2")?],
        })
    }

    fn page(&self, engine: usize) -> &[String] {
        &self.lists[engine][..self.lists[engine].len().min(PAGE)]
    }

    /// The two that come first, where they differ.
    fn first(&self) -> Option<[&[String]; 2]> {
        let [one, other] = &self.lists;
        let differ = one.first().zip(other.first()).is_some_and(|(a, b)| a != b);
        differ.then(|| [&one[..1], &other[..1]])
    }

    fn is_right(&self, surface: &String) -> bool {
        self.right.contains(surface)
    }

    fn label<'a>(&self, surface: &String, labels: &'a Labels) -> Option<&'a str> {
        if self.is_right(surface) {
            return Some("valid");
        }
        labels
            .get(&(self.reading.clone(), surface.clone()))
            .map(String::as_str)
    }
}

/// The inputs whose first pages are judged, and the candidates to judge: all of both
/// pages there, and everywhere the two that come first where they differ. Each candidate
/// once, mixed, and not said which engine it is from, so that both are judged by the
/// same labels. A spelling known to be right is filled in.
pub fn draw(pages: &[Page], rules: &Rules) -> (Vec<usize>, Vec<Drawn>) {
    let purpose = &rules.purpose;
    let mut order: Vec<usize> = (0..pages.len()).collect();
    order.sort_by_key(|index| (&pages[*index].reading, *index));
    let mut chance = Random::of_number(purpose.seed);
    let mut chosen = chance.sample(&order, purpose.inputs.min(order.len()));
    chosen.sort_unstable();
    let mut wanted: BTreeMap<Key, bool> = BTreeMap::new();
    let mut want = |page: &Page, surfaces: &[String]| {
        for surface in surfaces {
            wanted.insert(
                (page.reading.clone(), surface.clone()),
                page.is_right(surface),
            );
        }
    };
    for index in &chosen {
        want(&pages[*index], &pages[*index].lists.concat());
    }
    for page in pages {
        want(
            page,
            &page.first().map(|both| both.concat()).unwrap_or_default(),
        );
    }
    let row = |(key, right)| Drawn {
        key,
        label: if right { "valid" } else { "" }.into(),
        note: if right { "known answer" } else { "" }.into(),
    };
    let mut rows: Vec<Drawn> = wanted.into_iter().map(row).collect();
    chance.shuffle(&mut rows);
    (chosen, rows)
}

/// Wrong ones that v2 has more than v1, and lists of v2 with a wrong one more than of v1.
/// What nobody could judge is taken to speak against v2: wrong where only v2 shows it,
/// right where only v1 does.
fn against(page: &Page, [one, other]: [&[String]; 2], labels: &Labels) -> (i64, i64) {
    let label = |surface: &String| page.label(surface, labels);
    let (here, there): (HashSet<&String>, HashSet<&String>) =
        (one.iter().collect(), other.iter().collect());
    let wrong = |surface: &&&String| match label(surface) {
        Some("invalid") => true,
        Some("valid") => false,
        _ => there.contains(**surface) && !here.contains(**surface),
    };
    let more = here.difference(&there).filter(wrong).count() as i64;
    let less = there.difference(&here).filter(wrong).count() as i64;
    let before = i64::from(here.iter().any(|surface| wrong(&surface)));
    let after = i64::from(there.iter().any(|surface| wrong(&surface)));
    let judged = |surface: &&&String| matches!(label(surface), Some("valid" | "invalid"));
    let mut both = here.intersection(&there);
    if !both.all(|surface| judged(&surface)) {
        // Were one of both wrong, both lists would have one; the worse of the two for v2.
        return (less - more, (after - before).max(0));
    }
    (less - more, after - before)
}

/// v2 less v1 of wrong candidates, by the same labels. Lists are compared over as many
/// places as both have, so that a shorter list is never a better one; invalid_shown@8
/// counts what is really shown, so that a longer one is not free.
pub fn invalid(pages: &[Page], labels: &Labels, rules: &Rules) -> Value {
    let (chosen, _) = draw(pages, rules);
    let decided = |page: &Page, surface: &String| {
        matches!(page.label(surface, labels), Some("valid" | "invalid"))
    };
    let is =
        |page: &Page, surface: &String, label: &str| page.label(surface, labels) == Some(label);
    let (mut common, mut shown, mut hit): (Vec<Row>, Vec<Row>, Vec<Row>) = Default::default();
    // Places, judged ones and wrong ones of each engine.
    let mut levels = [[0usize; 3]; 2];
    let mut gone = [0usize; 2];
    for index in chosen {
        let page = &pages[index];
        let family = page.family.as_deref();
        let [one, other] = [0, 1].map(|engine| page.page(engine));
        let size = one.len().min(other.len());
        let (wrong, lists) = against(page, [&one[..size], &other[..size]], labels);
        common.push((family, wrong, size as i64));
        hit.push((family, lists, 1));
        shown.push((family, against(page, [one, other], labels).0, PAGE as i64));
        for (level, seen) in levels.iter_mut().zip([one, other]) {
            level[0] += seen.len();
            level[1] += seen.iter().filter(|s| decided(page, s)).count();
            level[2] += seen.iter().filter(|s| is(page, s, "invalid")).count();
        }
        let left: BTreeSet<&String> = one.iter().filter(|s| !other.contains(s)).collect();
        for (count, label) in gone.iter_mut().zip(["valid", "invalid"]) {
            *count += left.iter().filter(|s| is(page, s, label)).count();
        }
    }
    let (mut first, mut differing, mut known): (Vec<Row>, _, _) = (Vec::new(), 0, 0);
    for page in pages {
        let mut change = 0;
        if let Some(both) = page.first() {
            differing += 1;
            known += usize::from(both.concat().iter().all(|s| decided(page, s)));
            change = against(page, both, labels).0;
        }
        first.push((page.family.as_deref(), change, 1));
    }
    let mean = |rows: &[Row]| {
        let sum = |of: fn(&Row) -> i64| rows.iter().map(of).sum::<i64>();
        let (part, whole) = (sum(|row| row.1), sum(|row| row.2));
        let difference = (whole != 0).then(|| part as f64 / whole as f64);
        let mut found = object! {"inputs": rows.len(), "difference": difference};
        found.merge(&resampled(rows, rules));
        found
    };
    // Only the pairs that differ count: the others are the same with either engine.
    let binary = |rows: &[Row]| {
        let side = |of: fn(i64) -> bool| rows.iter().map(|row| of(row.1)).collect::<Vec<bool>>();
        let families: Vec<Option<&str>> = rows.iter().map(|row| row.0).collect();
        shares(
            &side(|more| more < 0),
            &side(|more| more > 0),
            &families,
            rules,
        )
    };
    let part = |some: usize, all: usize| (all > 0).then(|| some as f64 / all as f64);
    let [one, other] = levels;
    let shares_of = if differing > 0 {
        part(known, differing)
    } else {
        Some(1.0)
    };
    object! {
        "invalid@8": mean(&common),
        "invalid_shown@8": mean(&shown),
        "invalid_hit@8": binary(&hit),
        "invalid@1": binary(&first),
        "judgedShare": object! {"v1": part(one[1], one[0]), "v2": part(other[1], other[0]), "first": shares_of},
        "level": object! {"v1": part(one[2], one[1]), "v2": part(other[2], other[1])},
        "leftFirstPage": object! {"right": gone[0], "invalid": gone[1]},
    }
}

// The audit of labels that a model made ----------------------------------------

/// Of `json.dumps(value, ensure_ascii=False)`, as the audits before were named.
fn digest(value: &Value) -> String {
    sha256::hex(value.line().as_bytes())
}

/// The candidates whose labels make the difference, and which engine they speak for: on
/// the first page of one engine only, or first with one only. Whatever is shown alike by
/// both cancels out. Known answers were not labelled.
fn deciding(pages: &[Page], rules: &Rules) -> BTreeMap<Key, &'static str> {
    let (chosen, _) = draw(pages, rules);
    let mut found: BTreeMap<Key, BTreeSet<&'static str>> = BTreeMap::new();
    let mut note = |page: &Page, [one, other]: [&[String]; 2]| {
        for (engine, own, rest) in [(ENGINES[0], one, other), (ENGINES[1], other, one)] {
            for surface in own {
                if !rest.contains(surface) && !page.is_right(surface) {
                    let key = (page.reading.clone(), surface.clone());
                    found.entry(key).or_default().insert(engine);
                }
            }
        }
    };
    for index in chosen {
        note(
            &pages[index],
            [0, 1].map(|engine| pages[index].page(engine)),
        );
    }
    for page in pages {
        if let Some(both) = page.first() {
            note(page, both);
        }
    }
    let side = |engines: BTreeSet<&'static str>| match engines.first() {
        Some(engine) if engines.len() == 1 => *engine,
        _ => "both",
    };
    found
        .into_iter()
        .map(|(key, engines)| (key, side(engines)))
        .collect()
}

/// What a person judges again: as many of those the model called wrong as of those it
/// called right, mixed, and without the label. Other labels draw others, so that a model
/// cannot be tried until it suits one sample.
pub fn draw_audit(pages: &[Page], labels: &Labels, rules: &Rules) -> (Vec<Key>, [usize; 2]) {
    let wanted = &rules.purpose.audit;
    let deciding = deciding(pages, rules);
    let mut all: Vec<[&String; 3]> = labels
        .iter()
        .map(|((reading, surface), label)| [reading, surface, label])
        .collect();
    all.sort_unstable();
    let all: Value = all.into_iter().map(|row| row.to_vec()).collect();
    let mut chance = Random::of_text(&format!("{}|{}", wanted.seed, digest(&all)));
    let mut drawn = Vec::new();
    let taken = ["invalid", "valid"].map(|label| {
        let own = |key: &&Key| labels.get(*key).is_some_and(|other| other == label);
        let group: Vec<Key> = deciding.keys().filter(own).cloned().collect();
        let some = chance.sample(&group, wanted.per_label.min(group.len()));
        drawn.extend(some.iter().cloned());
        some.len()
    });
    chance.shuffle(&mut drawn);
    (drawn, taken)
}

/// What the drawn sample belongs to, by hash. It does not say which row has which label.
pub fn audit_manifest(
    (drawn, taken): &(Vec<Key>, [usize; 2]),
    pages: &str,
    labels: &str,
    by: &str,
    conditions: &str,
) -> Value {
    let rows: Value = drawn
        .iter()
        .map(|(reading, surface)| vec![reading.as_str(), surface])
        .collect();
    object! {
        "format": AUDIT_FORMAT, "pages": pages, "labels": labels, "labelledBy": by, "conditions": conditions,
        "rows": digest(&rows), "drawn": object! {"invalid": taken[0], "valid": taken[1]},
    }
}

/// How often the person agrees, for each label of the model apart: together, a model that
/// calls nearly everything right would look good. Unsure is no agreement. By engine it is
/// only told: the sample is too small to judge that.
pub fn audit(pages: &[Page], labels: &Labels, answers: &Labels, rules: &Rules) -> Result<Value> {
    let (rows, taken) = draw_audit(pages, labels, rules);
    let drawn: HashSet<&Key> = rows.iter().collect();
    let stray = answers.keys().filter(|key| !drawn.contains(key)).count();
    if stray > 0 {
        return refused(format!(
            "the audit has {stray} candidates that were not drawn"
        ));
    }
    let speaks = deciding(pages, rules);
    let same = |key: &&&Key| answers.get(**key) == labels.get(**key);
    let judged = ["invalid", "valid"].into_iter().zip(taken);
    let judged = judged.map(|(label, count)| {
        let own = drawn.iter().filter(|key| labels[**key] == label);
        let agreed = own.filter(|key| same(key)).count();
        let bounds = ends(stats::wilson(agreed, count));
        let one = object! {"drawn": count, "agreed": agreed, "interval": bounds};
        (label.to_owned(), one)
    });
    let judged: Map = judged.collect();
    let engines = ENGINES.into_iter().map(|engine| {
        let its: Vec<&&Key> = drawn.iter().filter(|key| speaks[**key] == engine).collect();
        let agreed = its.iter().filter(|key| same(key)).count();
        (
            engine.to_owned(),
            object! {"drawn": its.len(), "agreed": agreed},
        )
    });
    Ok(object! {
        "missing": drawn.iter().filter(|key| !answers.contains_key(**key)).count(),
        "labels": judged,
        "engines": engines.collect::<Map>(),
    })
}

pub const AUDITED: &str = "purpose: audit by a person";

fn audited(found: Option<&Value>, rules: &Rules, reason: &str) -> Value {
    let make = |passed: Option<bool>, detail: String| condition(AUDITED, passed, detail, "purpose");
    let Some(found) = found else {
        return make(None, reason.into());
    };
    if found["missing"].as_int() != Some(0) {
        let missing = found["missing"].line();
        return make(
            None,
            format!("{missing} candidates of the audit are not judged yet"),
        );
    }
    let low = |one: &Value| one["interval"].items().next().and_then(Value::as_f64);
    let parts: Vec<String> = found["labels"]
        .pairs()
        .map(|(label, one)| {
            let from = low(one).map(|low| format!(" (from {})", percent(low)));
            let (agreed, drawn) = (one["agreed"].line(), one["drawn"].line());
            format!("{label} {agreed}/{drawn}{}", from.unwrap_or_default())
        })
        .collect();
    let detail = parts.join(", ");
    let lows: Option<Vec<f64>> = found["labels"].pairs().map(|(_, one)| low(one)).collect();
    let Some(lows) = lows.filter(|lows| lows.len() == 2) else {
        return make(
            None,
            format!("{detail}: a label the model never gave cannot be checked"),
        );
    };
    let wanted = rules.purpose.audit.agreement;
    let fine = lows.iter().all(|low| *low >= wanted);
    let least = format!("{:.0}%", wanted * 100.0);
    make(
        Some(fine),
        format!("{detail}; each interval from at least {least}"),
    )
}

/// The conditions of what v2 is for, from `invalid` and `audit`; without the audit the
/// labels are one model's opinion and nothing is judged by them. right_removed is judged
/// with the sentences.
pub fn purpose(
    found: Option<&Value>,
    rules: &Rules,
    reason: &str,
    checked: Option<&Value>,
) -> Vec<Value> {
    let first = audited(checked, rules, reason);
    let fine = passed(&first);
    let why = if fine || checked.is_none() {
        reason
    } else {
        "the audit of the labels did not pass"
    };
    let mut all = vec![first];
    all.extend(by_labels(found.filter(|_| fine), rules, why));
    all
}

fn by_labels(found: Option<&Value>, rules: &Rules, reason: &str) -> Vec<Value> {
    let wanted = &rules.purpose;
    let share = "purpose: judged share";
    let not_run = |name: &str, why: &str| condition(name, None, why, "purpose");
    let named = JUDGED.map(|name| format!("purpose: {name}"));
    let Some(found) = found else {
        let mut all = vec![not_run(share, reason)];
        all.extend(named.iter().map(|name| not_run(name, reason)));
        return all;
    };
    let judged = ["v1", "v2", "first"].map(|name| (name, found["judgedShare"][name].as_f64()));
    let enough = judged
        .iter()
        .all(|(_, share)| share.is_some_and(|share| share >= wanted.judged_share));
    let detail =
        judged.map(|(name, share)| format!("{name} {}", share.map_or("?".into(), percent)));
    let detail = detail.join(", ");
    let least = format!("{:.0}%", wanted.judged_share * 100.0);
    let mut all = vec![condition(
        share,
        Some(enough),
        format!("{detail}; at least {least}"),
        "purpose",
    )];
    let margins = [
        None,
        Some(wanted.shown.margin),
        Some(wanted.first.margin),
        Some(wanted.hit.margin),
    ];
    for ((name, title), margin) in JUDGED.into_iter().zip(&named).zip(margins) {
        if !enough {
            all.push(not_run(title, &format!("too little is judged ({detail})")));
            continue;
        }
        let need = match name {
            "invalid@1" => rules.release.minimum.sentences,
            _ => wanted.inputs as u64,
        };
        let ask = Ask {
            kind: "purpose",
            margin,
            fewer: true,
            need,
        };
        all.push(judge(title, Some(&found[name]), ask));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::super::conditions::tests::rules;
    use super::*;

    fn words(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    fn page(at: usize, v1: &[&str], v2: &[&str]) -> Page {
        Page {
            reading: format!("r{at:03}"),
            family: Some(at.to_string()),
            category: Some("word".into()),
            right: words(&["R"]),
            lists: [words(v1), words(v2)],
        }
    }

    fn key(reading: &str, surface: &str) -> Key {
        (reading.into(), surface.into())
    }

    fn status(one: &Value) -> &str {
        one["status"].as_str().unwrap()
    }

    fn audit_pages() -> Vec<Page> {
        (0..400)
            .map(|at| page(at, &["R", "same", "x"], &["R", "same", "a"]))
            .collect()
    }

    fn labelled(x: &str) -> Labels {
        let mut labels = Labels::new();
        for at in 0..400 {
            for (surface, label) in [("x", x), ("a", "valid"), ("same", "valid")] {
                labels.insert((format!("r{at:03}"), surface.into()), label.into());
            }
        }
        labels
    }

    /// The answers of a person who agrees, but for so many of these labels.
    fn answers(labels: &Labels, unlike: &[(&str, usize)]) -> Labels {
        let (rows, _) = draw_audit(&audit_pages(), labels, &rules());
        let mut found: Labels = rows
            .into_iter()
            .map(|key| (key.clone(), labels[&key].clone()))
            .collect();
        for (label, count) in unlike {
            let other = if *label == "invalid" {
                "unsure"
            } else {
                "invalid"
            };
            let own = found.values_mut().filter(|own| own == label);
            own.take(*count).for_each(|own| *own = other.into());
        }
        found
    }

    fn audit_status(labels: &Labels, answers: &Labels) -> String {
        let found = audit(&audit_pages(), labels, answers, &rules()).unwrap();
        status(&audited(Some(&found), &rules(), "")).into()
    }

    #[test]
    fn both_labels_are_drawn_and_not_said() {
        let (pages, labels) = (audit_pages(), labelled("invalid"));
        let (rows, taken) = draw_audit(&pages, &labels, &rules());
        assert_eq!(taken, [150, 150]);
        // Only what one engine shows and the other does not makes a difference.
        let surfaces: Vec<&str> = rows.iter().map(|row| row.1.as_str()).collect();
        assert_eq!(surfaces.iter().collect::<BTreeSet<_>>().len(), 2);
        assert!(!surfaces.contains(&"same") && !surfaces.is_sorted());
        assert_eq!(rows, draw_audit(&pages, &labels, &rules()).0);
        let mut other = labels.clone();
        other.insert(key("r000", "same"), "unsure".into());
        assert!(rows != draw_audit(&pages, &other, &rules()).0);
    }

    /// The first rows and the hashes that the Python tool gave for the same.
    #[test]
    fn the_draw_is_the_one_of_before() {
        let (pages, labels) = (audit_pages(), labelled("invalid"));
        let audit = draw_audit(&pages, &labels, &rules());
        let first: Vec<String> = audit.0[..4]
            .iter()
            .map(|(r, s)| format!("{r}{s}"))
            .collect();
        assert_eq!(first, ["r388x", "r154x", "r095x", "r212a"]);
        let manifest = audit_manifest(&audit, "p", "l", "b", "c");
        assert_eq!(
            manifest["rows"].as_str(),
            Some("d71f25eef642f552c0c49e036315440915c1cc08232193abf8f5b22f48549a79")
        );
        let (chosen, rows) = draw(&pages, &{
            let mut rules = rules();
            rules.purpose.inputs = 100;
            rules
        });
        assert_eq!(chosen[..6], [1, 5, 6, 8, 16, 17]);
        let first: Vec<String> = rows[..4]
            .iter()
            .map(|r| format!("{}{}", r.key.0, r.key.1))
            .collect();
        assert_eq!(first, ["r303same", "r321same", "r039x", "r168same"]);
    }

    #[test]
    fn agreement_is_asked_of_each_label() {
        let labels = labelled("invalid");
        let of = |unlike: &[(&str, usize)]| audit_status(&labels, &answers(&labels, unlike));
        assert_eq!(of(&[]), "passed");
        // 130 of 150 give a lower end of 80.3%, 129 one of 79.5%.
        assert_eq!(of(&[("invalid", 20)]), "passed");
        assert_eq!(of(&[("invalid", 21)]), "failed");
        assert_eq!(of(&[("valid", 20)]), "passed");
        assert_eq!(of(&[("valid", 21)]), "failed");
    }

    #[test]
    fn an_audit_that_is_not_done_is_none() {
        let labels = labelled("invalid");
        let mut some = answers(&labels, &[]);
        some.pop_first();
        assert_eq!(audit_status(&labels, &some), "not-run");
        let mut stray = answers(&labels, &[]);
        stray.insert(key("r000", "same"), "valid".into());
        assert!(audit(&audit_pages(), &labels, &stray, &rules()).is_err());
        // A model that calls everything right has nothing to show for it.
        let labels = labelled("valid");
        assert_eq!(audit_status(&labels, &answers(&labels, &[])), "not-run");
    }

    #[test]
    fn without_it_nothing_is_judged() {
        let (pages, labels) = (audit_pages(), labelled("invalid"));
        let found = invalid(&pages, &labels, &rules());
        let bad = answers(&labels, &[("valid", 50)]);
        let bad = audit(&pages, &labels, &bad, &rules()).unwrap();
        for checked in [None, Some(&bad)] {
            let all = purpose(Some(&found), &rules(), "no audit", checked);
            assert_eq!(all.len(), 6);
            assert!(!passed(&all[0]));
            assert!(all[1..].iter().all(|one| status(one) == "not-run"));
        }
    }

    fn few() -> Rules {
        let mut rules = rules();
        rules.purpose.inputs = 100;
        rules
    }

    fn found(v1: &[&str], v2: &[&str], labels: &[(&str, &str)]) -> Value {
        let pages: Vec<Page> = (0..100).map(|at| page(at, v1, v2)).collect();
        let mut known = Labels::new();
        for page in &pages {
            for (surface, label) in labels {
                known.insert(key(&page.reading, surface), (*label).into());
            }
        }
        invalid(&pages, &known, &few())
    }

    fn difference(found: &Value, name: &str) -> f64 {
        found[name]["difference"].as_f64().unwrap()
    }

    const WRONG: [(&str, &str); 2] = [("x", "invalid"), ("y", "invalid")];

    #[test]
    fn a_shorter_list_is_not_a_better_one_and_a_longer_one_is_not_free() {
        let shorter = found(&["R", "x", "y"], &["R"], &WRONG);
        assert_eq!(difference(&shorter, "invalid@8"), 0.0);
        assert_eq!(difference(&shorter, "invalid_hit@8"), 0.0);
        assert_eq!(
            shorter["leftFirstPage"].line(),
            r#"{"right": 0, "invalid": 200}"#
        );
        let longer = found(&["R"], &["R", "x", "y"], &WRONG);
        assert_eq!(difference(&longer, "invalid@8"), 0.0);
        assert_eq!(difference(&longer, "invalid_shown@8"), 2.0 / 8.0);
    }

    #[test]
    fn a_right_one_in_the_place_of_a_wrong_one() {
        let better = found(
            &["R", "x"],
            &["R", "a"],
            &[("x", "invalid"), ("a", "valid")],
        );
        assert_eq!(difference(&better, "invalid@8"), -0.5);
        assert_eq!(difference(&better, "invalid_hit@8"), -1.0);
        assert_eq!(better["level"].line(), r#"{"v1": 0.5, "v2": 0.0}"#);
        assert_eq!(
            better["judgedShare"].line(),
            r#"{"v1": 1.0, "v2": 1.0, "first": 1.0}"#
        );
    }

    #[test]
    fn what_nobody_judged_speaks_against_v2() {
        for labels in [&[][..], &[("x", "unsure"), ("a", "unsure")]] {
            let open = found(&["x", "R"], &["a", "R"], labels);
            assert_eq!(difference(&open, "invalid@8"), 0.5);
            let first = &open["invalid@1"];
            assert_eq!(
                (first["onlyV1"].as_int(), first["onlyV2"].as_int()),
                (Some(0), Some(100))
            );
            assert_eq!(
                open["judgedShare"].line(),
                r#"{"v1": 0.5, "v2": 0.5, "first": 0.0}"#
            );
            let judged = by_labels(Some(&open), &few(), "");
            assert_eq!(status(&judged[0]), "failed");
            assert!(judged[1..].iter().all(|one| status(one) == "not-run"));
        }
    }

    #[test]
    fn the_sample_is_the_same_and_does_not_say_whose_it_is() {
        let pages: Vec<Page> = (0..300)
            .map(|at| match at % 50 {
                0 => page(at, &["R", "x"], &["b", "R"]),
                _ => page(at, &["R", "x"], &["R", "a"]),
            })
            .collect();
        let (chosen, rows) = draw(&pages, &few());
        assert_eq!((chosen.clone(), rows.clone()), draw(&pages, &few()));
        assert_eq!(chosen.len(), 100);
        assert!(rows
            .iter()
            .all(|row| (row.label == "valid") == (row.key.1 == "R")));
        // Every first that differs is judged, drawn or not.
        assert_eq!(rows.iter().filter(|row| row.key.1 == "b").count(), 6);
    }

    #[test]
    fn a_page_is_read_as_it_was_written() {
        let mut one = page(1, &["R", "x"], &[]);
        one.category = None;
        assert_eq!(Page::of(&one.value()), Some(one.clone()));
        assert!(Page::of(&one.value().without(&["v2"])).is_none());
    }
}
