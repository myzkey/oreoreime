//! Makes the sets: reads, leaves out, joins families, divides them and draws.
use super::{
    derive,
    item::{self, Candidate, Item},
    overlap::{self, Families, Marks, Side, EXISTING},
    plan::{self, Collection, Existing, Plan, Source, Zone},
    reading::Reader,
    sources::{self, Record},
    text, trained,
};
use crate::{
    error::{refused, Error, Result},
    json,
    order::Order,
    paths,
};
use oreoreime_core::sha256;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
};

/// Changes whenever the same files and plan would give other sets.
pub const VERSION: u32 = 2;
/// What the drawing goes by, with the seed of the plan. Another number divides anew,
/// and what was seen of the old sets could be held out: only `looked_at` prevents it.
pub const DRAWING: u32 = 1;
pub const FORMAT: &str = "oreoreime-datasets-1";
/// The sets that are written, in the order in which they are compared.
pub const SETS: [(&str, &str); 6] = [
    ("development", "development.json"),
    ("regression", "regression.json"),
    ("release", "release-holdout.json"),
    ("reserve", "reserve-holdout.json"),
    ("external", "external-holdout.json"),
    ("inspected", "inspected.json"),
];
pub const MANIFEST: &str = "manifest.json";

pub struct Places {
    pub collection: Collection,
    pub root: PathBuf,
    /// What stands for `build/` of the repository.
    pub data: PathBuf,
    pub corpora: PathBuf,
}

/// The right inputs of a set that exists: reading and spelling. Only for comparing.
pub fn existing(set: &Existing, path: &Path) -> Result<Vec<(String, String)>> {
    #[derive(Deserialize)]
    struct Fixture {
        reading: String,
        accepted: Option<Vec<String>>,
        surface: Option<String>,
    }
    let wrong = || Error::Refused(format!("{}: not of the form {}", set.name, set.form));
    let columns = |a: usize, b: usize| -> Result<Vec<(String, String)>> {
        let text = paths::read_text(path)?;
        let mut found = Vec::new();
        for line in text.lines().skip(1) {
            let fields: Vec<&str> = line.split('\t').collect();
            let pair = fields.get(a).zip(fields.get(b)).ok_or_else(wrong)?;
            found.push((pair.0.to_string(), pair.1.to_string()));
        }
        Ok(found)
    };
    let of = |fixtures: Vec<Fixture>| {
        let pairs = fixtures.into_iter().flat_map(|one| {
            let spellings = one
                .accepted
                .unwrap_or_default()
                .into_iter()
                .chain(one.surface);
            // Beginnings have no answer, but are typed all the same.
            let mut spellings: Vec<String> = spellings.collect();
            if spellings.is_empty() {
                spellings.push(String::new());
            }
            spellings
                .into_iter()
                .map(move |surface| (one.reading.clone(), surface))
        });
        pairs.collect::<Vec<_>>()
    };
    let found = match set.form.as_str() {
        "pairs" => json::read(path)?,
        "fixtures" => of(json::read(path)?),
        "inputs" => {
            let text = paths::read_text(path)?;
            of(text
                .lines()
                .map(|l| json::parse(l.as_bytes(), &set.name))
                .collect::<Result<_>>()?)
        }
        // number, language, sentence
        "tatoeba" => {
            let text = paths::read_text(path)?;
            text.lines()
                .map(|line| Some((String::new(), line.split('\t').nth(2)?.to_owned())))
                .collect::<Option<_>>()
                .ok_or_else(wrong)?
        }
        // Sets that were made here before, and other lists of inputs of the same form.
        "items" => {
            #[derive(Deserialize)]
            struct Input {
                reading: String,
                surface: String,
            }
            let inputs: Vec<Input> = json::read(path)?;
            inputs.into_iter().map(|i| (i.reading, i.surface)).collect()
        }
        "labels" => columns(0, 1)?,
        "vocabulary" => {
            let rows = columns(2, 3)?;
            rows.into_iter()
                .flat_map(|(reading, spellings)| {
                    let split = spellings.split('|').map(str::to_owned).collect::<Vec<_>>();
                    split
                        .into_iter()
                        .map(move |surface| (reading.clone(), surface))
                })
                .collect()
        }
        _ => return Err(wrong()),
    };
    if found.is_empty() {
        return refused(format!("{}: empty", set.name));
    }
    Ok(found)
}

pub fn marks_of(reading: &str, surface: &str, reader: &mut Reader) -> Result<Marks> {
    let written = text::tidy(surface);
    let words = reader.words(&written)?;
    let given = if reading.is_empty() {
        super::reading::whole(&words).unwrap_or_default()
    } else {
        text::tidy(reading)
    };
    let sentence = text::bare(&written);
    // Something that cannot be equal to any input where there is nothing to compare.
    let or = |value: String, other: &str| {
        if value.is_empty() {
            format!("\0{other}")
        } else {
            value
        }
    };
    let skeleton = or(text::skeleton(&text::bare(&given)), &sentence);
    Ok(overlap::marks(&or(sentence, reading), &skeleton, &words))
}

#[derive(Default)]
struct Tally {
    records: usize,
    sentences: usize,
    left_out: BTreeMap<&'static str, usize>,
    kept: usize,
}

struct Group<'a> {
    source: &'a Source,
    name: String,
    shared: Option<String>,
    candidates: Vec<Candidate>,
}

/// The candidates of every source, group by group, in an order that only the seed decides.
fn gather<'a>(
    places: &Places,
    plan: &Plan,
    all: &'a [Source],
    order: &Order,
    reader: &mut Reader,
    tallies: &mut BTreeMap<String, Tally>,
    say: &dyn Fn(&str),
) -> Result<Vec<Group<'a>>> {
    let mut read: Vec<(&Source, Vec<Record>)> = Vec::new();
    for source in all {
        say(&format!("reading {}", source.id));
        read.push((
            source,
            sources::read(source, &places.root, &places.corpora)?,
        ));
    }
    let dictionaries: Vec<&Source> = all.iter().filter(|s| sources::is_dictionary(s)).collect();
    if !dictionaries.is_empty() {
        say("reading the dictionaries");
        let texts = read
            .iter()
            .filter(|(source, _)| !source.own)
            .flat_map(|(_, r)| r);
        let found = sources::dictionaries(
            &dictionaries,
            &places.corpora,
            texts.map(|r| r.text.as_str()),
        )?;
        for record in found {
            let id = record.id.split('/').next().unwrap_or_default().to_owned();
            if let Some((_, records)) = read.iter_mut().find(|(source, _)| source.id == id) {
                records.push(record);
            }
        }
    }
    let mut groups = Vec::new();
    for (source, records) in read {
        say(&format!("sentences of {}", source.id));
        let tally = tallies.entry(source.id.clone()).or_default();
        let mut named: BTreeMap<String, Vec<Record>> = BTreeMap::new();
        for record in records {
            named.entry(record.group.clone()).or_default().push(record);
        }
        let mut named: Vec<(String, Vec<Record>)> = named.into_iter().collect();
        order.sort("group", &mut named, |(name, _)| name);
        named.truncate(source.most_groups.unwrap_or(usize::MAX));
        for (name, records) in named {
            let shared = records.first().and_then(|record| record.shared.clone());
            let mut candidates = Vec::new();
            for record in &records {
                tally.records += 1;
                for (number, sentence) in item::texts(source, record).iter().enumerate() {
                    tally.sentences += 1;
                    match item::candidate(plan, source, record, number, sentence, reader)? {
                        Ok(candidate) => candidates.push(candidate),
                        Err(why) => *tally.left_out.entry(why).or_default() += 1,
                    }
                }
            }
            groups.push(Group {
                source,
                name,
                shared,
                candidates,
            });
        }
    }
    Ok(groups)
}

/// The sides of the families. A set takes a family whole, or nothing of it.
fn sides(
    plan: &Plan,
    order: &Order,
    families: &Families,
    groups: &[(usize, Group)],
) -> HashMap<usize, &'static str> {
    let mut seen = HashSet::new();
    let mut deciding: BTreeMap<usize, &Group> = BTreeMap::new();
    for (number, group) in groups {
        let family = families.find(*number);
        if group
            .candidates
            .iter()
            .any(|c| plan.looked_at.contains(&c.item.id))
        {
            seen.insert(family);
        }
        // The group whose source is wanted most decides, or else the first: a single
        // word may not put a whole meeting aside.
        let wanted = |group: &Group| group.source.shares.iter().sum::<u32>();
        deciding
            .entry(family)
            .and_modify(|now| {
                if wanted(group) > wanted(now) {
                    *now = group;
                }
            })
            .or_insert(group);
    }
    let side = |family: &usize, group: &Group| {
        let share = order.share("side", &group.name) * 100.0;
        let [development, release] = group.source.shares.map(f64::from);
        match group.source.zone {
            Zone::External if share < f64::from(plan.inspected) || seen.contains(family) => {
                "inspected"
            }
            Zone::External => "external",
            Zone::Internal if share < development || seen.contains(family) => "development",
            Zone::Internal if share < development + release => "release",
            Zone::Internal => "reserve",
        }
    };
    deciding
        .iter()
        .map(|(family, group)| (*family, side(family, group)))
        .collect()
}

/// Draws `wanted` of the pool: as evenly from the sources as they allow, not too many
/// of one family, and otherwise as the seed says.
fn draw<'c>(
    plan: &Plan,
    all: &[Source],
    order: &Order,
    pool: &[&'c Candidate],
    wanted: usize,
) -> Vec<&'c Candidate> {
    let mut by_source: BTreeMap<&str, Vec<&Candidate>> = BTreeMap::new();
    for candidate in pool {
        by_source
            .entry(&candidate.item.source)
            .or_default()
            .push(candidate);
    }
    let mut queues = Vec::new();
    for (source, mut candidates) in by_source {
        order.sort("draw", &mut candidates, |c| &c.item.id);
        let own = all
            .iter()
            .find(|s| s.id == source)
            .and_then(|s| s.per_family);
        let (most, mut taken) = (own.unwrap_or(plan.per_family), HashMap::new());
        candidates.retain(|c| {
            let count: &mut usize = taken.entry(c.item.family.clone()).or_default();
            *count += 1;
            *count <= most
        });
        candidates.reverse();
        queues.push(candidates);
    }
    let mut drawn = Vec::new();
    while drawn.len() < wanted && queues.iter().any(|queue| !queue.is_empty()) {
        for queue in &mut queues {
            if drawn.len() < wanted {
                drawn.extend(queue.pop());
            }
        }
    }
    drawn
}

/// A set of the categories that are wanted, with the inputs that a rule makes.
fn compose(
    plan: &Plan,
    all: &[Source],
    order: &Order,
    pool: &[&Candidate],
    wanted: &BTreeMap<String, usize>,
) -> Vec<Item> {
    let of = |category: &str| -> Vec<&Candidate> {
        pool.iter()
            .copied()
            .filter(|c| c.item.category.as_deref() == Some(category))
            .collect()
    };
    let mut items: Vec<Item> = Vec::new();
    let mut bases: Vec<&Candidate> = Vec::new();
    for (category, &count) in wanted {
        if !matches!(category.as_str(), "mixed" | "typo") {
            bases.extend(draw(plan, all, order, &of(category), count));
        }
    }
    items.extend(bases.iter().map(|c| c.item.clone()));
    let one_each = |purpose: &str,
                    mut from: Vec<&'_ Candidate>,
                    count: usize,
                    make: &dyn Fn(&Candidate) -> Option<Item>| {
        order.sort(purpose, &mut from, |c| &c.item.id);
        let mut families = HashSet::new();
        let made = from.into_iter().filter_map(|c| {
            (!families.contains(&c.item.family))
                .then(|| make(c))
                .flatten()
                .inspect(|item| {
                    families.insert(item.family.clone());
                })
        });
        made.take(count).collect::<Vec<Item>>()
    };
    let mixed = wanted.get("mixed").copied().unwrap_or(0);
    let (letters, figures): (Vec<&Candidate>, Vec<&Candidate>) = of("mixed")
        .into_iter()
        .partition(|c| c.item.reading.contains(|l: char| l.is_ascii_alphabetic()));
    let marked = one_each("marks", bases.clone(), mixed * plan.marks / 100, &|c| {
        c.marked
            .as_ref()
            .map(|marked| derive::marked(&c.item, marked))
    });
    let letters = draw(plan, all, order, &letters, mixed * plan.letters / 100);
    let left = mixed.saturating_sub(marked.len() + letters.len());
    let figures = draw(plan, all, order, &figures, left);
    items.extend(marked);
    items.extend(letters.iter().chain(&figures).map(|c| c.item.clone()));
    // No slip may give what is right for another.
    let right: HashSet<String> = pool.iter().map(|c| c.item.reading.clone()).collect();
    let from = bases
        .into_iter()
        .filter(|c| c.item.category.as_deref() != Some("word"))
        .collect();
    let typos = wanted.get("typo").copied().unwrap_or(0);
    items.extend(one_each("typo", from, typos, &|c| {
        derive::slip(&c.item, order, &right)
    }));
    order.sort("place", &mut items, |item| &item.id);
    items
}

fn regression(places: &Places, plan: &Plan) -> Result<Vec<Item>> {
    #[derive(Deserialize)]
    struct Case {
        id: String,
        reading: String,
        surface: Option<String>,
        accepted: Option<Vec<String>>,
    }
    let (mut items, mut seen) = (Vec::new(), HashSet::new());
    for file in &plan.regression {
        let cases: Vec<Case> = json::read(&places.root.join(file))?;
        for case in cases {
            let first = case
                .accepted
                .and_then(|all| all.into_iter().next())
                .or(case.surface);
            let Some(surface) = first else {
                return refused(format!("{file}: {} has no answer", case.id));
            };
            if seen.insert(case.reading.clone()) {
                items.push(Item {
                    family: Some(format!("regression/{}", case.id)),
                    id: format!("regression/{}", case.id),
                    reading: case.reading,
                    surface,
                    category: None,
                    source: "repository".into(),
                    written_by: "project".into(),
                    reading_by: "project".into(),
                    from: None,
                    rule: None,
                });
            }
        }
    }
    Ok(items)
}

fn counts<'a>(
    items: &'a [Item],
    key: impl Fn(&'a Item) -> Option<&'a str>,
) -> BTreeMap<&'a str, usize> {
    let mut found = BTreeMap::new();
    for item in items {
        *found.entry(key(item).unwrap_or("-")).or_insert(0) += 1;
    }
    found
}

/// What may be said of a set without showing any of it.
pub fn describe(items: &[Item], file: &str, bytes: &[u8]) -> Value {
    let mut by: BTreeMap<&str, Vec<Item>> = BTreeMap::new();
    for item in items {
        by.entry(item.category.as_deref().unwrap_or("-"))
            .or_default()
            .push(item.clone());
    }
    let categories: Map<String, Value> = by
        .iter()
        .map(|(category, items)| {
            let families: HashSet<_> = items.iter().map(|item| &item.family).collect();
            let writers: BTreeMap<&str, Value> = counts(items, |i| Some(&i.written_by))
                .into_iter()
                .map(|(writer, inputs)| {
                    let own = items.iter().filter(|item| item.written_by == writer);
                    let families: HashSet<_> = own.map(|item| &item.family).collect();
                    (
                        writer,
                        json!({ "inputs": inputs, "families": families.len() }),
                    )
                })
                .collect();
            let value = json!({
                "inputs": items.len(), "families": families.len(), "by_writer": writers,
                "sources": counts(items, |i| Some(&i.source)),
                "written_by": counts(items, |i| Some(&i.written_by)),
                "reading_by": counts(items, |i| Some(&i.reading_by)),
            });
            (category.to_string(), value)
        })
        .collect();
    let families: HashSet<_> = items.iter().map(|item| &item.family).collect();
    let mut lengths = BTreeMap::new();
    for item in items {
        let kana = item.reading.chars().count();
        let name = [
            (4, "1-4"),
            (8, "5-8"),
            (16, "9-16"),
            (24, "17-24"),
            (40, "25-40"),
        ]
        .iter()
        .find(|(most, _)| kana <= *most)
        .map_or("41-", |(_, name)| name);
        *lengths.entry(name).or_insert(0usize) += 1;
    }
    json!({
        "file": file, "sha256": sha256::hex(bytes), "inputs": items.len(), "families": families.len(),
        "categories": categories, "lengths": lengths,
        "rules": counts(items, |i| i.rule.as_deref()),
    })
}

/// Makes every set and writes it to `output`, which must not have any yet. Gives the manifest.
pub fn run(
    places: &Places,
    reader: &mut Reader,
    output: &Path,
    say: &dyn Fn(&str),
) -> Result<Value> {
    let (all, plan) = (
        plan::sources(&places.root, places.collection.sources)?,
        plan::plan(&places.root, places.collection.plan)?,
    );
    if output.join(MANIFEST).exists() {
        return Err(Error::Unsafe(format!(
            "{}: has sets already",
            output.display()
        )));
    }
    let order = Order::new(plan.seed, DRAWING);
    let mut tallies = BTreeMap::new();
    let mut known = Vec::new();
    let mut described = Vec::new();
    for set in &plan.existing {
        say(&format!("comparing with {}", set.name));
        let path = set.path(&places.root, &places.data);
        let pairs = existing(set, &path)?;
        for (reading, surface) in &pairs {
            known.push(marks_of(reading, surface, reader)?);
        }
        described.push(json!({
            "name": set.name, "file": set.file, "role": set.role, "source": set.source,
            "license": set.license, "inputs": pairs.len(), "sha256": sha256::hex(&paths::read(&path)?),
        }));
    }
    let groups = gather(
        places,
        &plan,
        &all.sources,
        &order,
        reader,
        &mut tallies,
        say,
    )?;

    say("comparing with the text of the language models");
    // A word is not new because it is not in Wikipedia: only sentences are compared.
    let sentences: HashSet<&str> = groups
        .iter()
        .filter(|g| !sources::is_word_list(g.source))
        .flat_map(|g| g.candidates.iter().map(|c| c.item.surface.as_str()))
        .collect();
    let trained = trained::known(&plan.trained_on, &places.root, &places.data, &sentences)?;
    let mut groups = groups;
    for group in groups
        .iter_mut()
        .filter(|g| !sources::is_word_list(g.source))
    {
        let before = group.candidates.len();
        group
            .candidates
            .retain(|c| !trained.contains(&c.item.surface));
        let left_out = before - group.candidates.len();
        if left_out > 0 {
            let tally = tallies.entry(group.source.id.clone()).or_default();
            *tally.left_out.entry("in-training-text").or_default() += left_out;
        }
    }

    say("joining families");
    let marks = groups
        .iter()
        .flat_map(|g| g.candidates.iter().map(|c| &c.marks))
        .chain(&known);
    let mut families = Families::new(plan.near, plan.groups_per_family, marks);
    known.iter().for_each(|marks| families.add_existing(marks));
    let mut numbered: Vec<(usize, Group)> = Vec::new();
    for mut group in groups {
        let side: Side = if group.source.zone == Zone::External {
            EXISTING + 2
        } else {
            EXISTING + 1
        };
        let number = families.group(side);
        let tally = tallies.entry(group.source.id.clone()).or_default();
        group.candidates.retain(|c| {
            match families.add(number, &c.marks, group.shared.as_deref()) {
                Ok(()) => {
                    tally.kept += 1;
                    true
                }
                Err(why) => {
                    *tally.left_out.entry(why).or_default() += 1;
                    false
                }
            }
        });
        if !group.candidates.is_empty() {
            numbered.push((number, group));
        }
    }
    let side_of = sides(&plan, &order, &families, &numbered);
    let mut names: HashMap<usize, String> = HashMap::new();
    for (number, group) in &mut numbered {
        let family = families.find(*number);
        let name = names.entry(family).or_insert_with(|| group.name.clone());
        for candidate in &mut group.candidates {
            candidate.item.family = Some(name.clone());
        }
    }
    let mut pools: HashMap<&str, Vec<&Candidate>> = HashMap::new();
    for (number, group) in &numbered {
        let side = side_of[&families.find(*number)];
        pools.entry(side).or_default().extend(&group.candidates);
    }

    say("drawing the sets");
    let mut sets = Map::new();
    for (set, file) in SETS {
        let pool = pools.remove(set).unwrap_or_default();
        let items = match (set, plan.wanted.get(set)) {
            ("regression", _) => regression(places, &plan)?,
            (_, Some(wanted)) => compose(&plan, &all.sources, &order, &pool, wanted),
            // What is kept for later, or was only for looking at the readings.
            _ => pool.iter().map(|c| c.item.clone()).collect(),
        };
        let bytes = lines(&items)?;
        paths::write(&places.root, &output.join(file), &bytes, &[])?;
        let mut about = describe(&items, file, &bytes);
        about["not_drawn"] = json!(if plan.wanted.contains_key(set) {
            pool.len() - items.iter().filter(|item| item.from.is_none()).count()
        } else {
            0
        });
        if let Some(&count) = plan.prefixes.get(set) {
            // A beginning is part of a sentence that is being typed: not of a word of a
            // source that says so.
            let begun: HashSet<&str> = all
                .sources
                .iter()
                .filter(|s| s.prefixes)
                .map(|s| s.id.as_str())
                .collect();
            let mut bases: Vec<&Item> = items
                .iter()
                .filter(|i| i.from.is_none() && begun.contains(i.source.as_str()))
                .collect();
            order.sort("prefix", &mut bases, |item| &item.id);
            let made: Vec<_> = bases
                .into_iter()
                .take(count)
                .map(derive::beginnings)
                .collect();
            let name = format!("{}-prefixes.json", file.trim_end_matches(".json"));
            let bytes = json::pretty(&made)?.into_bytes();
            paths::write(&places.root, &output.join(&name), &bytes, &[])?;
            let presses: usize = made.iter().map(|one| one.readings.len()).sum();
            about["prefixes"] = json!({ "file": name, "sha256": sha256::hex(&bytes), "inputs": made.len(), "presses": presses });
        }
        sets.insert(set.into(), about);
    }
    let from: Vec<Value> = all
        .sources
        .iter()
        .map(|s| {
            let t = &tallies[&s.id];
            json!({
                "id": s.id, "name": s.name, "license": s.license, "license_url": s.license_url,
                "attribution": s.attribution, "home": s.home, "checked": s.checked, "terms": s.terms,
                "zone": s.zone, "files": s.files, "records": t.records, "sentences": t.sentences,
                "left_out": t.left_out, "candidates": t.kept,
            })
        })
        .collect();
    let file =
        |name: &str| -> Result<String> { Ok(sha256::hex(&paths::read(&places.root.join(name))?)) };
    let manifest = json!({
        "format": FORMAT, "version": VERSION, "seed": plan.seed, "plan_version": plan.version, "sources_version": all.version,
        "plan_sha256": file(places.collection.plan)?, "sources_sha256": file(places.collection.sources)?,
        "use": "For evaluation only. Nothing here may be trained with.",
        "sets": sets, "existing": described, "trained_on": plan.trained_on, "sources": from,
    });
    paths::write(
        &places.root,
        &output.join(MANIFEST),
        json::pretty(&manifest)?.as_bytes(),
        &[],
    )?;
    Ok(manifest)
}

/// One input on a line, so that a difference can be found.
fn lines(items: &[Item]) -> Result<Vec<u8>> {
    let mut text = String::from("[\n");
    for (at, item) in items.iter().enumerate() {
        text += &json::canonical(item)?;
        text += if at + 1 < items.len() { ",\n" } else { "\n" };
    }
    Ok((text + "]\n").into_bytes())
}
