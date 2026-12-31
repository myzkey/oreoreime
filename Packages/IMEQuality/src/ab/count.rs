//! Counting what both engines gave for the same inputs.
use super::conditions::{hits, shares, Rules, ENGINES, METRICS};
use super::purpose::Page;
use crate::{
    evaluate::{percentile, DEEP, PAGE},
    object,
    sentences::{having, score, spellings, Item, Seen, Variant},
    value::{Map, Value},
};
use std::collections::{BTreeMap, BTreeSet, HashSet};

const COUNTED: [&str; 8] = [
    "inputs",
    "expected",
    "failed",
    "empty",
    "short",
    "top1",
    "recall@8",
    "recall@100",
];

/// How long the answers took; None for one that did not come.
pub fn times(spent: &[Option<f64>]) -> Value {
    let mut spent: Vec<f64> = spent.iter().flatten().copied().collect();
    spent.sort_by(f64::total_cmp);
    let spent: Vec<Value> = spent.into_iter().map(Value::from).collect();
    let spent: Vec<&Value> = spent.iter().collect();
    object! {
        "requests": spent.len(), "p50": percentile(&spent, 0.5), "p95": percentile(&spent, 0.95),
        "max": percentile(&spent, 1.0),
    }
}

/// What is expected of a reading, and its category.
pub type Expected<'a> = (Option<&'a str>, &'a str);

/// Top1 and Recall of the spelling expected, empty and short lists, and times, for all
/// and by category. A list that could not be had is a failure, and is counted as wrong.
pub fn tally(items: &[Expected], lists: &[Seen], spent: &[Option<f64>]) -> Value {
    assert_eq!(items.len(), lists.len(), "each input has a list or none");
    let mut groups: BTreeMap<&str, [usize; 8]> = BTreeMap::new();
    let mut all = [0; 8];
    for ((expect, category), seen) in items.iter().zip(lists) {
        let list = seen.as_deref().unwrap_or_default();
        let rank = expect.and_then(|expect| list.iter().position(|word| word == expect));
        let within = |last: usize| rank.is_some_and(|rank| rank < last);
        let found = [
            true,
            expect.is_some(),
            seen.is_none(),
            seen.is_some() && list.is_empty(),
            !list.is_empty() && list.len() < PAGE,
            within(1),
            within(PAGE),
            within(DEEP),
        ];
        for counts in [&mut all, groups.entry(category).or_default()] {
            for (count, one) in counts.iter_mut().zip(found) {
                *count += usize::from(one);
            }
        }
    }
    let named = |counts: [usize; 8]| -> Value {
        let pairs = COUNTED.iter().map(|name| (*name).to_owned()).zip(counts);
        pairs.collect::<Map>().into()
    };
    let mut found = object! {"all": named(all)};
    for (group, counts) in groups {
        found.set(group, named(counts));
    }
    object! {"groups": found, "milliseconds": times(spent)}
}

/// An input whose lists are compared.
pub struct Compared<'a> {
    pub reading: &'a str,
    pub category: Option<&'a str>,
    /// Only counted when it is another.
    pub held: bool,
}

/// Readings whose list is another. Those held out are only counted.
pub fn changed(items: &[Compared], v1: &[Seen], v2: &[Seen]) -> Value {
    let page = |seen: &Seen| {
        seen.as_ref()
            .map(|list| list.iter().take(PAGE).collect::<Value>())
    };
    let (mut listed, mut hidden) = (Vec::new(), 0usize);
    for (item, (before, after)) in items.iter().zip(v1.iter().zip(v2)) {
        if before == after {
            continue;
        }
        if item.held {
            hidden += 1;
            continue;
        }
        let mut row = object! {"reading": item.reading};
        if let Some(category) = item.category {
            row.set("category", category);
        }
        row.set("v1", page(before));
        row.set("v2", page(after));
        listed.push(row);
    }
    object! {"count": listed.len() + hidden, "listed": listed, "heldOut": hidden}
}

/// What one engine gave for a reading. None is a list that could not be had.
#[derive(Clone, Debug, Default)]
pub struct Lists {
    /// After the conversion key, timed.
    pub conversion: Seen,
    /// While typing.
    pub automatic: Seen,
    /// What the engine answers to the app, whatever its order.
    pub kept: Seen,
    pub milliseconds: Option<f64>,
}

/// Both engines on one set: the part for the report, which lists nothing unless it is of
/// development, and the first pages with what is right.
pub fn both(
    items: &[Item],
    seen: &[Vec<Lists>; 2],
    rows: &[Variant],
    rules: &Rules,
    listed: bool,
) -> (Value, Vec<Page>) {
    let lists = |of: fn(&Lists) -> &Seen| {
        [0, 1].map(|engine: usize| seen[engine].iter().map(of).collect::<Vec<&Seen>>())
    };
    let conversion = lists(|one| &one.conversion);
    let kept = lists(|one| &one.kept);
    let families: Vec<Option<&str>> = items.iter().map(|item| item.family.as_deref()).collect();
    let mut result = object! {
        "inputs": items.len(), "scores": Value::map(), "milliseconds": Value::map(), "pairs": Value::map(),
        "categories": Value::map(),
    };
    let mut put = |name: &str, engine: &str, value: Value| {
        let mut part = result[name].clone();
        part.set(engine, value);
        result.set(name, part);
    };
    for (at, engine) in ENGINES.into_iter().enumerate() {
        let pairs = items
            .iter()
            .map(|i| (i.reading.as_str(), i.surface.as_str()));
        let mut value = score(pairs, &conversion[at], rows).without(&["misses"]);
        let nothing = |one: &&&Seen| one.as_ref().is_some_and(Vec::is_empty);
        value.set("empty", conversion[at].iter().filter(nothing).count());
        put("scores", engine, value);
        let spent: Vec<Option<f64>> = seen[at].iter().map(|one| one.milliseconds).collect();
        put("milliseconds", engine, times(&spent));
    }
    let named: BTreeSet<&str> = items
        .iter()
        .filter_map(|item| item.category.as_deref())
        .filter(|category| !category.is_empty())
        .collect();
    let mut categories: Vec<(&str, Value)> =
        named.into_iter().map(|name| (name, Value::map())).collect();
    let mut rights: Vec<HashSet<String>> = Vec::new();
    for (way, states) in [("exact", &[][..]), ("approved", &["approved"])] {
        let allowed = having(rows, states);
        rights = items
            .iter()
            .map(|item| spellings(&item.surface, &allowed))
            .collect();
        // The app asks for thirty, and for more only when few of them can be used
        // (docs/quality-probe.md). So `listed` is what a person can reach, and
        // recall@100 what the search and the ranking kept.
        let of = |lists: &[Vec<&Seen>; 2]| [0, 1].map(|at: usize| hits(&rights, &lists[at]));
        let ([v1, v2], [kept1, kept2]) = (of(&conversion), of(&kept));
        let mut pairs = Value::map();
        for (metric, one, other) in [
            (METRICS[0], &v1[0], &v2[0]),
            (METRICS[1], &v1[1], &v2[1]),
            (METRICS[2], &kept1[2], &kept2[2]),
            ("listed", &v1[2], &v2[2]),
        ] {
            pairs.set(metric, shares(one, other, &families, rules));
        }
        put("pairs", way, pairs);
        for (category, found) in &mut categories {
            let own = |item: &Item| item.category.as_deref() == Some(*category);
            let places: Vec<usize> = (0..items.len()).filter(|at| own(&items[*at])).collect();
            let of = |right: &[bool]| places.iter().map(|at| right[*at]).collect::<Vec<bool>>();
            let its: Vec<Option<&str>> = places.iter().map(|at| families[*at]).collect();
            found.set(way, shares(&of(&v1[0]), &of(&v2[0]), &its, rules));
        }
    }
    let categories = categories
        .into_iter()
        .map(|(name, found)| (name.to_owned(), found));
    result.set("categories", categories.collect::<Map>());
    // `rights` is now by the approved spellings.
    let typing = [0, 1].map(|at: usize| -> Vec<bool> {
        let right = |(one, right): (&Lists, &HashSet<String>)| {
            let list = one.automatic.as_deref().unwrap_or_default();
            list.iter().any(|word| right.contains(word))
        };
        seen[at].iter().zip(&rights).map(right).collect()
    });
    let full = [0, 1].map(|at: usize| -> Vec<bool> {
        let full = |one: &&Seen| one.as_ref().is_some_and(|list| list.len() >= PAGE);
        conversion[at].iter().map(full).collect()
    });
    result.set(
        "rightWhileTyping",
        shares(&typing[0], &typing[1], &families, rules),
    );
    result.set("fullPage", shares(&full[0], &full[1], &families, rules));
    let (mut unknown, mut another) = (0usize, 0usize);
    for (one, other) in kept[0].iter().zip(&kept[1]) {
        match (one, other) {
            (Some(one), Some(other)) => {
                let set = |list: &[String]| list.iter().cloned().collect::<HashSet<String>>();
                another += usize::from(set(one) != set(other));
            }
            _ => unknown += 1,
        }
    }
    let mean = ENGINES.into_iter().enumerate().map(|(at, engine)| {
        let mean = |of: fn(&Lists) -> &Seen| {
            let sizes = seen[at]
                .iter()
                .map(|one| of(one).as_ref().map_or(0, Vec::len));
            sizes.sum::<usize>() as f64 / items.len() as f64
        };
        let means = object! {
            "conversion": mean(|one| &one.conversion), "automatic": mean(|one| &one.automatic),
            "kept": mean(|one| &one.kept),
        };
        (engine.to_owned(), means)
    });
    result.set(
        "candidates",
        object! {"unknown": unknown, "another": another, "mean": mean.collect::<Map>()},
    );
    let compared: Vec<Compared> = items
        .iter()
        .map(|item| Compared {
            reading: &item.reading,
            category: None,
            held: !listed,
        })
        .collect();
    let [v1, v2] = conversion.map(|lists| lists.into_iter().cloned().collect::<Vec<Seen>>());
    result.set("changed", changed(&compared, &v1, &v2));
    let page = |list: &Seen| list.iter().flatten().take(PAGE).cloned().collect();
    let pages = items
        .iter()
        .zip(rights)
        .enumerate()
        .map(|(at, (item, right))| {
            let mut right: Vec<String> = right.into_iter().collect();
            right.sort_unstable();
            Page {
                reading: item.reading.clone(),
                family: item.family.clone(),
                category: item.category.clone(),
                right,
                lists: [page(&v1[at]), page(&v2[at])],
            }
        });
    (result, pages.collect())
}

#[cfg(test)]
mod tests {
    use super::super::conditions::tests::rules;
    use super::*;

    fn list(words: &[&str]) -> Seen {
        Some(words.iter().map(|word| (*word).to_owned()).collect())
    }

    #[test]
    fn a_failure_counts_as_wrong() {
        let items = [(Some("A"), "x"), (Some("B"), "y"), (None, "y")];
        let first = list(&["A", "1", "2", "3", "4", "5", "6", "7", "8"]);
        let lists = [first, None, list(&[])];
        let found = tally(&items, &lists, &[Some(1.0), None, Some(3.0)]);
        assert_eq!(
            found["groups"]["all"].line(),
            r#"{"inputs": 3, "expected": 2, "failed": 1, "empty": 1, "short": 0, "top1": 1, "recall@8": 1, "recall@100": 1}"#
        );
        assert_eq!(found["groups"]["y"]["failed"].as_int(), Some(1));
        assert_eq!(
            found["milliseconds"].line(),
            r#"{"requests": 2, "p50": 1.0, "p95": 3.0, "max": 3.0}"#
        );
    }

    #[test]
    fn held_out_changes_are_only_counted() {
        let item = |reading, held| Compared {
            reading,
            category: None,
            held,
        };
        let items = [item("a", true), item("b", false), item("c", false)];
        let (v1, v2) = (
            [list(&["A"]), list(&["B"]), list(&["C"])],
            [list(&["X"]), None, list(&["C"])],
        );
        assert_eq!(
            changed(&items, &v1, &v2).line(),
            r#"{"count": 2, "listed": [{"reading": "b", "v1": ["B"], "v2": null}], "heldOut": 1}"#
        );
    }

    #[test]
    fn what_can_be_reached_is_not_all_that_the_engine_keeps() {
        let seen = vec![Lists {
            conversion: list(&["他"]),
            automatic: None,
            kept: list(&["他", "星"]),
            milliseconds: Some(1.0),
        }];
        let item = Item {
            reading: "ほし".into(),
            surface: "星".into(),
            ..Item::default()
        };
        let (found, pages) = both(&[item], &[seen.clone(), seen], &[], &rules(), true);
        let right = ["top1", "recall@8", "listed", "recall@100"]
            .map(|metric| found["pairs"]["exact"][metric]["both"].as_int().unwrap());
        assert_eq!(right, [0, 0, 0, 1]);
        assert_eq!(found["rightWhileTyping"]["neither"].as_int(), Some(1));
        assert_eq!(pages[0].lists, [["他"], ["他"]]);
    }
}
