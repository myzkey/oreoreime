//! `preference-compare`: lists for development with preference against the same
//! lists without it, after v1's judge and after the next one.
//!
//!   preference-compare --profile PROFILE.json --lexicon lexicon.bin
//!                      --judge FILE.json --model FILE.json --variants FILE.tsv
//!                      --lists FILE.jsonl[,...] [--orders NEW.json]
use crate::{
    arguments::Arguments,
    items::Variants,
    lists::{self, List},
    manifest::{write_new, Manifest},
    measure::{length_group, LENGTHS},
    stats, Result,
};
use oreoreime_core::{
    development::{
        finished, first_judge,
        next::{Answer, Judge, Policy},
        next_describer,
        preference::{Listed, Preference},
    },
    morphology::Analyser,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Slips of the finger have no right spelling to be found for what was typed.
const LEFT_OUT: &str = "typo";
const PAGE: usize = 8;
const JUDGES: [&str; 2] = ["v1's judge", "next judge"];

struct One {
    list: List,
    set: String,
    right: Vec<String>,
    /// For each judge without preference and with it.
    orders: [[Vec<String>; 2]; 2],
}

impl One {
    fn place(&self, judge: usize, preferring: usize, exact: bool) -> Option<usize> {
        let right = if exact {
            &self.list.item.right
        } else {
            &self.right
        };
        let order = &self.orders[judge][preferring];
        order.iter().position(|surface| right.contains(surface))
    }
}

/// One row: right first and in the page without preference, and what it changes.
fn row(name: &str, all: &[&One], judge: usize, exact: bool) {
    let mut counts = [[0usize; 3]; 2];
    let mut changes = [Vec::new(), Vec::new()];
    let (mut better, mut worse) = (0, 0);
    for one in all {
        let hits = [0, 1].map(|with| {
            let place = one.place(judge, with, exact);
            [
                place == Some(0),
                place.is_some_and(|at| at < PAGE),
                place.is_some(),
            ]
        });
        for (counts, hits) in counts.iter_mut().zip(hits) {
            for (count, hit) in counts.iter_mut().zip(hits) {
                *count += usize::from(hit);
            }
        }
        better += usize::from(!hits[0][0] && hits[1][0]);
        worse += usize::from(hits[0][0] && !hits[1][0]);
        for (at, changes) in changes.iter_mut().enumerate() {
            let change = i64::from(hits[1][at]) - i64::from(hits[0][at]);
            changes.push((one.list.item.family.as_str(), change, 1));
        }
    }
    let interval = |changes: &[(&str, i64, i64)]| {
        let mean = changes.iter().map(|(_, c, _)| c).sum::<i64>() as f64 / changes.len() as f64;
        match stats::bootstrap(changes, 137, 4_999, 0.95) {
            Some((low, high)) => {
                let [mean, low, high] = [mean, low, high].map(|x| 100.0 * x);
                format!("{mean:+.1} ({low:+.1}..{high:+.1})")
            }
            None => format!("{:+.1}", 100.0 * mean),
        }
    };
    let [without, with] = counts;
    println!(
        "{name} ({}): first {} -> {} {} [+{better} -{worse}]; first {PAGE} {} -> {} {}; listed {} -> {}",
        all.len(),
        without[0], with[0], interval(&changes[0]),
        without[1], with[1], interval(&changes[1]),
        without[2], with[2],
    );
}

pub fn run(words: &[String]) -> Result<()> {
    let known = [
        "profile", "lexicon", "judge", "model", "variants", "lists", "orders",
    ];
    let given = Arguments::parse(words, &known)?;
    let mut manifest = Manifest::default();
    let profile = manifest.read("profile", &given.path("profile")?)?;
    let profile: Value = serde_json::from_slice(&profile).map_err(|e| e.to_string())?;
    let lexicon = given.path("lexicon")?;
    let table = String::from_utf8(manifest.read("variants", &given.path("variants")?)?);
    let variants = Variants::parse(&table.map_err(|e| e.to_string())?)?;
    let dictionary = profile["validity"]["morphology"]
        .as_str()
        .ok_or("No morphology")?;
    let analyser = Analyser::open(dictionary.as_ref()).map_err(|e| e.to_string())?;
    let said = |e: oreoreime_core::development::ValidityError| e.to_string();
    let mut next = Judge::open(&given.path("judge")?, &lexicon, analyser).map_err(said)?;
    let mut first = first_judge(&profile, &lexicon)?;
    let mut describer = next_describer(dictionary.as_ref(), &lexicon)?;
    let preference = Preference::open(&given.path("model")?, None).map_err(said)?;

    let mut all = Vec::new();
    for path in given.need("lists")?.split(',') {
        let set = path
            .rsplit('/')
            .next()
            .unwrap_or(path)
            .replace(".jsonl", "");
        for list in lists::noted(&mut manifest, &set, path.as_ref())? {
            if list.item.group == LEFT_OUT {
                continue;
            }
            let (reading, entries) = (&list.item.reading, list.entries());
            let doubts = first.judge(&list.surfaces, reading).map_err(said)?;
            let judged = next.judge(&entries, reading, &|_| false).map_err(said)?;
            let rows = describer.rows(&entries, reading).map_err(said)?;
            let ordered = |order: Vec<usize>, invalid: &dyn Fn(&str) -> bool| {
                let listed: Vec<Listed> = (order.iter())
                    .map(|at| Listed {
                        surface: &list.surfaces[*at],
                        cost: list.cost(*at),
                        invalid: invalid(&list.surfaces[*at]),
                        row: rows.iter().find(|(of, _)| of == at).map(|(_, row)| row),
                    })
                    .collect();
                let preferred = preference.order(&listed);
                let written = |places: Vec<usize>| {
                    let surfaces = places.iter().map(|at| listed[*at].surface.to_owned());
                    finished(surfaces.collect(), reading)
                };
                let without = written((0..listed.len()).collect());
                [without, written(preferred.places().to_vec())]
            };
            let threshold = first.threshold();
            let orders = [
                ordered(first.order(&list.surfaces, &doubts), &|surface| {
                    doubts.get(surface).is_some_and(|doubt| doubt >= threshold)
                }),
                ordered(judged.order(&list.surfaces), &|surface| {
                    judged.answer(surface, Policy::Conversion) == Answer::Invalid
                }),
            ];
            for [without, with] in &orders {
                let sorted = |list: &[String]| {
                    let mut list = list.to_vec();
                    list.sort();
                    list
                };
                if sorted(without) != sorted(with) {
                    return Err("Preference changed what is listed".into());
                }
            }
            let right = list.item.right.iter().flat_map(|text| variants.of(text));
            all.push(One {
                right: right.collect(),
                set: set.clone(),
                orders,
                list,
            });
        }
    }
    println!(
        "{} lists, the same candidates in each with and without",
        all.len()
    );
    let known = |one: &&One| !one.right.is_empty();
    for (judge, name) in JUDGES.iter().enumerate() {
        for exact in [false, true] {
            println!(
                "\n== {name}, {}",
                if exact {
                    "as written"
                } else {
                    "or an approved variant"
                }
            );
            let mut groups: BTreeMap<String, Vec<&One>> = BTreeMap::new();
            for one in all.iter().filter(known) {
                groups.entry(one.set.clone()).or_default().push(one);
                if exact {
                    continue;
                }
                let (length, ..) = LENGTHS[length_group(&one.list.item.reading)];
                let category = &one.list.item.group;
                let figures = one.list.item.reading.contains(|c: char| c.is_ascii_digit());
                for part in [
                    format!("{} | {length}", one.set),
                    format!("{} | {category}", one.set),
                    format!("all | {length}"),
                    format!("all | figures {figures}"),
                    "all".into(),
                ] {
                    groups.entry(part).or_default().push(one);
                }
            }
            for (name, group) in groups {
                row(&name, &group, judge, exact);
            }
        }
    }
    if let Some(path) = given.get("orders") {
        let row = |one: &One| {
            let page = |order: &Vec<String>| order[..PAGE.min(order.len())].to_vec();
            json!({
                "id": one.list.item.id, "family": one.list.item.family, "set": one.set,
                "reading": one.list.item.reading, "right": one.right,
                "v1": page(&one.orders[0][0]), "v1_preferred": page(&one.orders[0][1]),
                "next": page(&one.orders[1][0]), "next_preferred": page(&one.orders[1][1]),
            })
        };
        write_new(path.as_ref(), &all.iter().map(row).collect())?;
    }
    Ok(())
}
