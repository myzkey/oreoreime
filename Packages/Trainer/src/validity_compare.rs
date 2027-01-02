//! `validity-compare`: the next judge against v1's on lists for development, and
//! where its thresholds have to be.
//!
//!   validity-compare --profile PROFILE.json --lexicon lexicon.bin --model FILE.json
//!                    --lists FILE.jsonl[,...] --variants FILE.tsv [--labels FILE.json]
//!                    [--thresholds NEW.json] [--orders NEW.json]
//!                    [--words wordlm.bin --content wordlm.bin]
//!
//! With `--thresholds` a new model is written with the lowest ones that keep to the
//! rules in `choose`; then all is measured with those. `--orders` writes the first
//! places of each list, from which samples for labels are drawn.
use crate::{
    arguments::Arguments,
    items::Variants,
    lists::{self, List},
    manifest::{write_new, Manifest},
    measure::{length_group, Share, LENGTHS},
    stats,
    validity_next::Labels,
    Result,
};
use oreoreime_core::{
    development::{
        finished, first_judge,
        next::{Answer, Judge, Judgements, Policy, WINDOW},
        Doubts, Validity,
    },
    morphology::Analyser,
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Instant};

/// Slips of the finger have no right spelling to be found for what was typed.
const LEFT_OUT: &str = "typo";
const PAGE: usize = 8;
/// The share of v1's false rejections that is allowed: less than all of it, for
/// thresholds found on these readings are a little too good for them.
const ROOM: f64 = 0.9;

/// The lowest threshold, in hundredths. A doubt of 50 says nothing, and what is only
/// a little more is not known either.
const LOWEST: u32 = 60;

struct Judged {
    set: String,
    list: List,
    /// All spellings that are as right as the ones in the list's item.
    right: Vec<String>,
    first: Doubts,
    next: Judgements,
}

#[derive(Clone, Copy, PartialEq)]
enum By {
    None,
    First,
    Next,
}

impl Judged {
    /// The list after the conversion key.
    fn ordered(&self, by: By, judge: &Validity) -> Vec<String> {
        let surfaces = &self.list.surfaces;
        let order = match by {
            By::None => (0..surfaces.len()).collect(),
            By::First => judge.order(surfaces, &self.first),
            By::Next => self.next.order(surfaces),
        };
        let ordered = order.iter().map(|at| surfaces[*at].clone()).collect();
        finished(ordered, &self.list.item.reading)
    }
    fn left_out(&self, by: By, judge: &Validity) -> Vec<usize> {
        match by {
            By::None => Vec::new(),
            By::First => judge.doubted(&self.list.surfaces, &self.first),
            By::Next => self.next.left_out(&self.list.surfaces),
        }
    }
    /// Whether the one at PLACE is moved back or left out.
    fn is_doubted(&self, at: usize, by: By, policy: Policy, judge: &Validity) -> bool {
        let surface = &self.list.surfaces[at];
        match (by, policy) {
            (By::None, _) => false,
            (By::Next, _) => self.next.answer(surface, policy) == Answer::Invalid,
            (By::First, Policy::Typing) => self.left_out(by, judge).contains(&at),
            (By::First, Policy::Conversion) => {
                let threshold = judge.threshold();
                self.first.get(surface).is_some_and(|d| d >= threshold)
            }
        }
    }
    /// The places after the first of what is known to be right, among those judged.
    fn known(&self) -> Vec<usize> {
        let mut places = self.list.right();
        places.retain(|at| (1..WINDOW).contains(at));
        places
    }
    fn group(&self) -> usize {
        length_group(&self.list.item.reading)
    }
    /// Whether the list while typing shows something right without the judge and
    /// nothing with it.
    fn is_lost(&self, by: By, judge: &Validity) -> bool {
        let right = self.list.right();
        let gone = self.left_out(by, judge);
        !right.is_empty() && right.iter().all(|at| gone.contains(at))
    }
}

struct Comparison {
    judge: Validity,
    all: Vec<Judged>,
}

impl Comparison {
    /// Of what is known to be right in each length, what BY doubts.
    fn rejected(&self, by: By, policy: Policy) -> [Share; 3] {
        std::array::from_fn(|group| {
            let of = self.all.iter().filter(|one| one.group() == group);
            Share::count(of.flat_map(|one| {
                let known = one.known().into_iter();
                known.map(|at| one.is_doubted(at, by, policy, &self.judge))
            }))
        })
    }
    fn lost(&self, by: By) -> [usize; 3] {
        std::array::from_fn(|group| {
            let of = self.all.iter().filter(|one| one.group() == group);
            of.filter(|one| one.is_lost(by, &self.judge)).count()
        })
    }
    /// For each set, the readings with something right first, and in the first page.
    fn right(&self, by: By, variants: bool) -> BTreeMap<&str, (usize, usize, usize)> {
        let mut found = BTreeMap::<&str, (usize, usize, usize)>::new();
        for one in &self.all {
            let right = match variants {
                true => &one.right,
                false => &one.list.item.right,
            };
            if right.is_empty() {
                continue;
            }
            let ordered = one.ordered(by, &self.judge);
            let place = ordered.iter().position(|surface| right.contains(surface));
            let count = found.entry(&one.set).or_default();
            count.0 += usize::from(place == Some(0));
            count.1 += usize::from(place.is_some_and(|at| at < PAGE));
            count.2 += 1;
        }
        found
    }

    fn set(&mut self, typing: f64, conversion: f64) {
        for one in &mut self.all {
            (one.next.typing, one.next.conversion) = (typing, conversion);
        }
    }

    /// The lowest thresholds, in steps of a hundredth, with which in every length
    /// no more right spellings are doubted than `ROOM` of what v1 doubts, and
    /// - of the list while typing no more readings lose all that is right, or
    /// - in the list after the conversion key no set has fewer right in its page.
    fn choose(&mut self) -> Result<(f64, f64)> {
        let fewer = |ours: [Share; 3], theirs: [Share; 3]| {
            let pairs = ours.iter().zip(&theirs);
            pairs
                .into_iter()
                .all(|(a, b)| a.found as f64 <= ROOM * b.found as f64)
        };
        let steps = || (LOWEST..=100).map(|step| f64::from(step) / 100.0);
        let (rejected, lost) = (
            self.rejected(By::First, Policy::Typing),
            self.lost(By::First),
        );
        let typing = steps().find(|step| {
            self.set(*step, *step);
            let lost = self.lost(By::Next).iter().zip(lost).all(|(a, b)| *a <= b);
            lost && fewer(self.rejected(By::Next, Policy::Typing), rejected)
        });
        let rejected = self.rejected(By::First, Policy::Conversion);
        let page = |of: &Self, by| {
            // As written, and with the approved variants.
            let found = [false, true].map(|variants| of.right(by, variants));
            let sets = found.iter().flat_map(|found| found.values());
            sets.map(|count| count.1).collect::<Vec<usize>>()
        };
        let right = page(self, By::First);
        let conversion = steps().find(|step| {
            self.set(*step, *step);
            let kept = page(self, By::Next).iter().zip(&right).all(|(a, b)| a >= b);
            kept && fewer(self.rejected(By::Next, Policy::Conversion), rejected)
        });
        let none = "No threshold keeps to the rules";
        Ok((typing.ok_or(none)?, conversion.ok_or(none)?))
    }

    fn print(&self) {
        for (name, policy) in [
            ("typing", Policy::Typing),
            ("conversion", Policy::Conversion),
        ] {
            println!("Right spellings that are doubted, {name}:");
            let (first, next) = (
                self.rejected(By::First, policy),
                self.rejected(By::Next, policy),
            );
            for (group, (length, ..)) in LENGTHS.iter().enumerate() {
                println!("  {length}: v1 {}, next {}", first[group], next[group]);
            }
        }
        let (first, next) = (self.lost(By::First), self.lost(By::Next));
        println!(
            "Readings that lose all right spellings while typing: v1 {first:?}, next {next:?}"
        );
        for variants in [false, true] {
            let named = if variants {
                ", or an approved variant"
            } else {
                ""
            };
            println!("Right first and in the first {PAGE}{named}:");
            let [none, first, next] =
                [By::None, By::First, By::Next].map(|by| self.right(by, variants));
            for (set, (top, page, of)) in &first {
                let others = [&none[set], &next[set]].map(|n| format!("{}/{}", n.0, n.1));
                let [none, next] = others;
                println!("  {set} ({of}): no judge {none}, v1 {top}/{page}, next {next}");
            }
        }
        let mut answers = [0; 3];
        for one in &self.all {
            for (at, surface) in one.list.surfaces.iter().enumerate().take(WINDOW).skip(1) {
                if one.list.costs[at].is_some() {
                    answers[one.next.answer(surface, Policy::Conversion) as usize] += 1;
                }
            }
        }
        let [invalid, valid, unknown] = answers;
        println!("Answers: {invalid} invalid, {valid} valid, {unknown} unknown");
    }

    /// What is said of labelled candidates, by label and by kind of mistake.
    fn print_labelled(&self, labels: &Labels, kinds: &BTreeMap<(String, String), String>) {
        // Both, v1 only, next only, neither.
        let mut counts = BTreeMap::<String, [usize; 4]>::new();
        // One for each invalid candidate: its family, and what the next judge adds.
        let mut differences = Vec::new();
        for one in &self.all {
            for (at, surface) in one.list.surfaces.iter().enumerate().take(WINDOW).skip(1) {
                let key = (one.list.item.reading.clone(), surface.clone());
                let Some(label) = labels.get(&key) else {
                    continue;
                };
                let doubted = |by| one.is_doubted(at, by, Policy::Conversion, &self.judge);
                let (first, next) = (doubted(By::First), doubted(By::Next));
                let place = 2 * usize::from(!first) + usize::from(!next);
                counts.entry(label.clone()).or_default()[place] += 1;
                if label == "invalid" {
                    let more = i64::from(next) - i64::from(first);
                    differences.push((one.list.item.family.as_str(), more, 1));
                    let kind = kinds.get(&key).filter(|kind| !kind.is_empty());
                    if let Some(kind) = kind {
                        counts.entry(format!("invalid, {kind}")).or_default()[place] += 1;
                    }
                }
            }
        }
        println!("Labelled candidates that are doubted, conversion:");
        for (label, [both, first, next, neither]) in counts {
            let of = both + first + next + neither;
            let share = |found| Share { found, of };
            println!(
                "  {label}: v1 {}, next {}",
                share(both + first),
                share(both + next)
            );
        }
        let more: i64 = differences.iter().map(|(_, more, _)| more).sum();
        if let Some((low, high)) = stats::bootstrap(&differences, 137, 9_999, 0.95) {
            let shares = [more as f64 / differences.len() as f64, low, high];
            let [mean, low, high] = shares.map(|share| 100.0 * share);
            println!("  invalid, next - v1: {mean:+.1} ({low:+.1}..{high:+.1})");
        }
    }

    fn orders(&self) -> Value {
        let row = |one: &Judged| {
            let page = |by| {
                let mut ordered = one.ordered(by, &self.judge);
                ordered.truncate(PAGE);
                ordered
            };
            json!({
                "id": one.list.item.id, "family": one.list.item.family, "set": one.set,
                "reading": one.list.item.reading, "right": one.list.item.right,
                "none": page(By::None), "v1": page(By::First), "next": page(By::Next),
            })
        };
        self.all.iter().map(row).collect()
    }
}

/// The kinds of mistakes that the labels name.
fn kinds(bytes: &[u8]) -> Result<BTreeMap<(String, String), String>> {
    let rows: Vec<Value> = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let text = |row: &Value, field: &str| row[field].as_str().unwrap_or_default().to_owned();
    let kind = |row| {
        let key = (text(row, "reading"), text(row, "surface"));
        (key, text(row, "class"))
    };
    Ok(rows.iter().map(kind).collect())
}

pub fn run(words: &[String]) -> Result<()> {
    let known = [
        "profile",
        "lexicon",
        "model",
        "lists",
        "variants",
        "labels",
        "thresholds",
        "orders",
        "words",
        "content",
    ];
    let given = Arguments::parse(words, &known)?;
    let mut manifest = Manifest::default();
    let profile = manifest.read("profile", &given.path("profile")?)?;
    let profile: Value = serde_json::from_slice(&profile).map_err(|e| e.to_string())?;
    let lexicon = given.path("lexicon")?;
    manifest.read("lexicon", &lexicon)?;
    let model = given.path("model")?;
    let numbers = manifest.read("model", &model)?;
    let mut numbers: Value = serde_json::from_slice(&numbers).map_err(|e| e.to_string())?;
    let table = String::from_utf8(manifest.read("variants", &given.path("variants")?)?);
    let variants = Variants::parse(&table.map_err(|e| e.to_string())?)?;
    let dictionary = profile["validity"]["morphology"]
        .as_str()
        .ok_or("No morphology")?;
    let analyser = Analyser::open(dictionary.as_ref()).map_err(|e| e.to_string())?;
    let mut next = Judge::open(&model, &lexicon, analyser).map_err(|e| e.to_string())?;
    if let Some(words) = crate::validity_next::associations(&given, &mut manifest)? {
        next = next.with(words);
    }
    let mut judge = first_judge(&profile, &lexicon)?;

    let mut all = Vec::new();
    let mut spent = [0.0; 2];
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
            let reading = &list.item.reading;
            let started = Instant::now();
            let first = judge
                .judge(&list.surfaces, reading)
                .map_err(|e| e.to_string())?;
            spent[0] += started.elapsed().as_secs_f64();
            let entries = list.entries();
            let started = Instant::now();
            let next = next
                .judge(&entries, reading, &|_| false)
                .map_err(|e| e.to_string())?;
            spent[1] += started.elapsed().as_secs_f64();
            let right = list.item.right.iter().flat_map(|text| variants.of(text));
            all.push(Judged {
                right: right.collect(),
                set: set.clone(),
                first,
                next,
                list,
            });
        }
    }
    let [first, next] = spent.map(|time| 1e3 * time / all.len().max(1) as f64);
    println!(
        "{} lists; a list took v1 {first:.2} ms, next {next:.2} ms",
        all.len()
    );
    let mut comparison = Comparison { judge, all };
    if let Some(path) = given.get("thresholds") {
        let (typing, conversion) = comparison.choose()?;
        println!("Chosen: typing {typing}, conversion {conversion}");
        comparison.set(typing, conversion);
        (numbers["typing"], numbers["conversion"]) = (json!(typing), json!(conversion));
        numbers["chosen"] = manifest.written(json!({
            "room": ROOM, "page": PAGE, "left_out": LEFT_OUT, "lowest": LOWEST,
        }));
        write_new(path.as_ref(), &numbers)?;
    }
    comparison.print();
    if let Some(path) = given.get("labels") {
        let bytes = manifest.read("labels", path.as_ref())?;
        comparison.print_labelled(&crate::validity_next::labels(&bytes)?, &kinds(&bytes)?);
    }
    if let Some(path) = given.get("orders") {
        write_new(path.as_ref(), &comparison.orders())?;
    }
    Ok(())
}
