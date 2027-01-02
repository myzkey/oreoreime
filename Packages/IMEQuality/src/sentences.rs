//! Conversion of whole everyday sentences, measured with the sentences that the models
//! never saw: one in twenty of Tatoeba (`everyday-models` of Packages/Trainer).
//!
//! A sentence may be written in more than one right way: わかりません for 分かりません.
//! Only the exact spelling of Tatoeba counts as right, unless a way of writing it
//! otherwise is in Data/orthographic-variants.tsv. Each of those is a proposal until a
//! person approves it, and what was proposed but not approved is counted apart, so that
//! it is never taken for a result. Keeps nothing but the report.
use crate::{
    bzip2,
    error::{about, refused, Error, Result},
    gzip, hash, object, paths,
    probe::{Answers, Typed},
    random::Random,
    store::fault,
    table,
    value::{Map, Value},
};
use oreoreime_core::morphology::{Analyser, Lattice};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
};
use unicode_normalization::UnicodeNormalization;

pub const VARIANTS: &str = "Data/orthographic-variants.tsv";
const COLUMNS: [&str; 6] = ["id", "written", "variant", "guard", "basis", "status"];
const GUARDS: [&str; 2] = ["any", "not-after-kanji"];
const STATUSES: [&str; 3] = ["proposed", "approved", "rejected"];
/// The first part of the left-out sentences was looked at to find what to improve; the
/// rest was not.
const DEVELOPMENT: usize = 1500;
const SHORTEST: usize = 4;
const LONGEST: usize = 16;
/// The longest reading the engine takes.
const READING_LIMIT: usize = 256;
const LIMIT: usize = 512;

/// Another way of writing something.
#[derive(Clone, Debug)]
pub struct Variant {
    pub id: String,
    pub written: String,
    pub variant: String,
    /// Not where a kanji stands before it.
    pub guarded: bool,
    pub status: String,
}

pub use crate::dataset::text::is_kanji;

/// The table, checked: each row once, every field known.
pub fn variants(root: &Path, path: &Path) -> Result<Vec<Variant>> {
    let name = path.display();
    let bytes = paths::limited(root, path, paths::MAX_FILE)?;
    let text =
        String::from_utf8(bytes).map_err(|_| Error::Refused(format!("{name}: not UTF-8")))?;
    let rows = table::rows(&text, '\t', false).map_err(Error::Refused)?;
    let mut rows = rows.into_iter();
    if rows.next().is_none_or(|head| head != COLUMNS) {
        let columns = COLUMNS.join(", ");
        return refused(format!("{name}: the columns are not {columns}"));
    }
    let (mut found, mut seen) = (Vec::new(), HashSet::new());
    for (number, row) in rows.filter(|row| !row.is_empty()).enumerate() {
        let place = format!("{name}:{}", number + 2);
        let whole = row.len() == COLUMNS.len()
            && row
                .iter()
                .all(|field| !field.is_empty() && field.trim() == field);
        if !whole {
            return refused(format!("{place}: an empty field, or spaces around one"));
        }
        let [id, written, variant, guard, _, status] = [0, 1, 2, 3, 4, 5].map(|at| row[at].clone());
        if !GUARDS.contains(&guard.as_str()) || !STATUSES.contains(&status.as_str()) {
            let (guards, statuses) = (GUARDS.join(", "), STATUSES.join(", "));
            return refused(format!(
                "{place}: guard must be one of {guards}, status one of {statuses}"
            ));
        }
        let composed = |text: &str| text.nfc().eq(text.chars());
        if written == variant || !composed(&written) || !composed(&variant) {
            return refused(format!(
                "{place}: the two ways of writing must differ and be in NFC"
            ));
        }
        if !seen.insert(id.clone()) || !seen.insert(format!("{written}\t{variant}")) {
            return refused(format!("{place}: {id} or the same pair is there twice"));
        }
        found.push(Variant {
            guarded: guard != "any",
            id,
            written,
            variant,
            status,
        });
    }
    Ok(found)
}

/// Those of the table that have one of these states.
pub fn having<'a>(rows: &'a [Variant], states: &[&str]) -> Vec<&'a Variant> {
    let wanted = |row: &&Variant| states.contains(&row.status.as_str());
    rows.iter().filter(wanted).collect()
}

/// The ways of writing a text that the rows allow, the text itself included. Each row
/// works both ways; the guard is for where the written side stands.
pub fn spellings(text: &str, rows: &[&Variant]) -> HashSet<String> {
    let mut done = HashSet::from([text.to_owned()]);
    let mut left = vec![text.to_owned()];
    while let Some(current) = left.pop().filter(|_| done.len() < LIMIT) {
        for row in rows {
            for (old, new, guarded) in [
                (&row.written, &row.variant, row.guarded),
                (&row.variant, &row.written, false),
            ] {
                // One place may overlap the next, so they are looked for one by one.
                let places = current.char_indices().map(|(at, _)| at);
                for at in places.filter(|at| current[*at..].starts_with(old.as_str())) {
                    if guarded && current[..at].ends_with(is_kanji) {
                        continue;
                    }
                    let made = format!("{}{new}{}", &current[..at], &current[at + old.len()..]);
                    if done.len() < LIMIT && done.insert(made.clone()) {
                        left.push(made);
                    }
                }
            }
        }
    }
    done
}

// The sets -------------------------------------------------------------------

pub fn bare(text: &str) -> String {
    text.nfkc()
        .filter(|c| !"。、！？!?「」 ".contains(*c))
        .collect()
}

/// The models never saw these sentences. The one rule for this: `everyday-models` and
/// `texts` of Packages/Trainer leave out what it says, of `bare` text.
pub fn is_left_out(bare: &str) -> bool {
    gzip::checksum(bare.as_bytes()).is_multiple_of(20)
}

/// How the dictionary reads a sentence, in hiragana; X for what it does not know.
pub struct Reader {
    analyser: Analyser,
    lattice: Lattice,
}

impl Reader {
    pub fn open(root: &Path) -> Result<Self> {
        let folder = root.join("build/data/engine/orthography");
        let analyser = Analyser::open(&folder).map_err(|e| Error::Unusable(e.to_string()))?;
        Ok(Self {
            analyser,
            lattice: Lattice::default(),
        })
    }

    pub fn read(&mut self, text: &str) -> Result<String> {
        const KANA: usize = 20;
        let failed = |e: oreoreime_core::morphology::MorphologyError| Error::Refused(e.to_string());
        let tokens = self.analyser.analyse(text, &mut self.lattice);
        let mut reading = String::new();
        for token in &tokens.map_err(failed)? {
            let features = self.analyser.features(token).map_err(failed)?;
            let kana = features.get(KANA).map(String::as_str);
            reading += kana.filter(|kana| !["", "*"].contains(kana)).unwrap_or("X");
        }
        let hiragana = |c: char| match c {
            'ァ'..='ヶ' => char::from_u32(c as u32 - 96).unwrap_or(c),
            _ => c,
        };
        Ok(reading.chars().map(hiragana).collect())
    }
}

type Read<'a> = &'a mut dyn FnMut(&str) -> Result<String>;

/// Every sentence that the models never saw, whose reading can be typed as it is and
/// has a wanted length: by its reading, the last one of those that are read alike.
fn left_out(
    archive: &Path,
    read: Read,
    wanted: impl Fn(usize) -> bool,
) -> Result<BTreeMap<String, (String, i64)>> {
    let refused = |what: &str| Error::Refused(format!("{}: {what}", archive.display()));
    let packed = std::fs::read(archive).map_err(about(archive))?;
    let text = String::from_utf8(bzip2::unpacked(&packed)?).map_err(|_| refused("not UTF-8"))?;
    let mut found = BTreeMap::new();
    for line in text.lines() {
        let mut fields = line.split('\t');
        let (Some(number), Some(text)) = (fields.next(), fields.nth(1)) else {
            return Err(refused("a line is no sentence of Tatoeba"));
        };
        let bare = bare(text);
        if !is_left_out(&bare) || !bare.contains(is_kanji) {
            continue;
        }
        let reading = read(&bare)?;
        let typed = |c: char| matches!(c, 'ぁ'..='ゖ' | 'ー');
        if wanted(reading.chars().count()) && !reading.is_empty() && reading.chars().all(typed) {
            let number = number.parse();
            let number = number.map_err(|_| refused("a sentence has no number"))?;
            found.insert(reading, (bare, number));
        }
    }
    Ok(found)
}

fn pairs(keys: &[String], found: &BTreeMap<String, (String, i64)>) -> String {
    let pair = |key: &String| vec![key.clone(), found[key].0.clone()];
    keys.iter().map(pair).collect::<Value>().line() + "\n"
}

/// Readings of the left-out sentences from the dictionary the app writes with, cut in
/// two: the development part, which was already looked at, and a hold-out part kept for
/// deciding whether a change is taken.
pub fn make_sets(archive: &Path, output: &Path, read: Read) -> Result<Value> {
    let found = left_out(archive, read, |size| (SHORTEST..=LONGEST).contains(&size))?;
    let mut keys: Vec<String> = found.keys().cloned().collect();
    Random::of_number(1).shuffle(&mut keys);
    let (looked_at, held) = keys.split_at(keys.len().min(DEVELOPMENT));
    let mut counts = Value::map();
    for (name, part) in [("development", looked_at), ("holdout", held)] {
        let place = output.join(format!("{name}.json"));
        paths::put(&place, pairs(part, &found).as_bytes())?;
        counts.set(name, part.len());
    }
    Ok(counts)
}

/// How a new hold-out set is drawn.
pub struct Fresh<'a> {
    pub used: Vec<PathBuf>,
    pub count: usize,
    pub seed: u64,
    pub name: &'a str,
    pub longest: usize,
}

/// A hold-out set that nothing has seen yet: left-out sentences (the models never saw
/// them) whose readings `make_sets` does not take, shorter than SHORTEST or from
/// LONGEST + 1 to `longest` kana. Every set in `used` (the development and hold-out
/// sets, training sets of tables) is read, and no reading or sentence of them may be in
/// the new one. The short ones are all kept; `count` of the long ones are drawn with
/// `seed`. A manifest beside it tells where every sentence comes from. Once a fresh set
/// has been used for a decision, give it to `used` and make the next one under another
/// `name`.
pub fn make_fresh_set(archive: &Path, output: &Path, read: Read, wish: &Fresh) -> Result<Value> {
    let (name, longest) = (wish.name, wish.longest);
    let small = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if !(1..=40).contains(&name.len()) || !name.chars().all(small) || !name.contains("holdout") {
        return refused(format!("{name}: a fresh set is named in a-z, 0-9 and -, with holdout in it, so that nothing fits on it"));
    }
    if !(LONGEST + 1..=READING_LIMIT).contains(&longest) {
        let least = LONGEST + 1;
        return refused(format!(
            "the longest reading must be from {least} to {READING_LIMIT} kana"
        ));
    }
    let place = output.join(format!("{name}.json"));
    if place.exists() {
        let place = place.display();
        return refused(format!("{place}: already there; a fresh set is made once"));
    }
    let (mut readings, mut sentences) = (HashSet::new(), HashSet::new());
    for path in &wish.used {
        for item in read_items(path)? {
            readings.insert(item.reading);
            sentences.insert(bare(&item.surface));
        }
    }
    let wanted = |size: usize| size < SHORTEST || (LONGEST + 1..=longest).contains(&size);
    let mut found = left_out(archive, read, wanted)?;
    // Only readings no set has; a sentence seen with another reading is left out too.
    found.retain(|reading, (text, _)| !readings.contains(reading) && !sentences.contains(text));
    let (short, mut long): (Vec<String>, Vec<String>) = found
        .keys()
        .cloned()
        .partition(|reading| reading.chars().count() < SHORTEST);
    Random::of_number(wish.seed).shuffle(&mut long);
    let mut keys = short.clone();
    keys.extend(long.iter().take(wish.count).cloned());
    let numbers: Vec<i64> = keys.iter().map(|key| found[key].1).collect();
    if numbers.iter().collect::<HashSet<_>>().len() != keys.len() {
        return refused("the archive has the same number twice");
    }
    let text = pairs(&keys, &found);
    let digest = |path: &Path| hash::file(path).map_err(about(path));
    let mut lengths: BTreeMap<usize, usize> = BTreeMap::new();
    for key in &keys {
        *lengths.entry(key.chars().count()).or_default() += 1;
    }
    let lengths = lengths
        .into_iter()
        .map(|(size, count)| (size.to_string(), count));
    let named = |path: &Path| {
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    let mut excluded = Vec::new();
    for path in &wish.used {
        excluded.push(object! {"file": named(path), "sha256": digest(path)?});
    }
    let sha256 = oreoreime_core::sha256::hex(text.as_bytes());
    let manifest = object! {
        "format": "oreoreime-fresh-holdout-1",
        "description": "Tatoeba sentences left out of the models whose readings the development and hold-out sets do not take; \
                        kept for deciding once whether a change is taken.",
        "source": object! {
            "name": "Tatoeba", "license": "CC BY 2.0 FR", "url": "https://tatoeba.org/",
            "archive": named(archive), "archive_sha256": digest(archive)?,
        },
        "rule": object! {
            "left_out": "zlib.crc32(bare sentence) % 20 == 0 (add_sentences.py)",
            "shortest_kept": SHORTEST, "longest_kept": LONGEST, "fresh_longest": longest, "kanji": true,
            "reading": "UniDic in build/data/engine/orthography, as make_sets",
        },
        "seed": wish.seed as i64,
        "count": wish.count,
        "excluded": excluded,
        "candidates": object! {"short": short.len(), "long": long.len()},
        "sentences": keys.len(),
        "lengths": lengths.collect::<Map>(),
        "overlap": object! {"readings": 0usize, "sentences": 0usize},
        "tatoeba_ids": numbers,
        "sha256": &sha256,
    };
    paths::put(&place, text.as_bytes())?;
    let beside = output.join(format!("{name}.manifest.json"));
    paths::put(&beside, (manifest.pretty(1) + "\n").as_bytes())?;
    Ok(object! {
        "sentences": keys.len(),
        "short": short.len(),
        "long": wish.count.min(long.len()),
        "sha256": sha256,
        "file": place.display().to_string(),
    })
}

/// A reading with the spelling that is wanted and, where the set says so, the family
/// (words, template or conversation) it goes with and its category. The sets of Tatoeba
/// are [reading, sentence] and say neither.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub reading: String,
    pub surface: String,
    pub family: Option<String>,
    pub category: Option<String>,
}

/// The caller has asked `paths` whether the file may be read.
pub fn read_items(path: &Path) -> Result<Vec<Item>> {
    let item = |row: &Value| {
        let some = |text: &&str| !text.is_empty();
        let text = |value: &Value| value.as_str().filter(some).map(str::to_owned);
        if let Some([reading, surface]) = row.as_list() {
            return Some(Item {
                reading: text(reading)?,
                surface: text(surface)?,
                ..Item::default()
            });
        }
        let optional = |name: &str| match &row[name] {
            Value::Null => Some(None),
            value => value.as_str().map(|text| Some(text.to_owned())),
        };
        Some(Item {
            reading: text(&row["reading"])?,
            surface: text(&row["surface"])?,
            family: optional("family")?,
            category: optional("category")?,
        })
    };
    let bytes = std::fs::read(path).ok();
    let value = bytes.and_then(|bytes| Value::parse(&bytes).ok());
    let items: Option<Vec<Item>> = value.and_then(|value| {
        value
            .as_list()
            .map(|rows| rows.iter().map(item).collect())?
    });
    let name = path.display();
    match items {
        None => refused(format!("{name}: not a list of [reading, sentence], or of reading, surface, family and category")),
        Some(items) if items.is_empty() => refused(format!("{name}: empty")),
        Some(items) => Ok(items),
    }
}

// Scoring --------------------------------------------------------------------

/// A list that a person saw, or None when it could not be had.
pub type Seen = Option<Vec<String>>;

/// As Python's `round(share, 4)`: the nearest of four digits, by what the number is.
fn rounded(share: f64) -> f64 {
    format!("{share:.4}").parse().unwrap_or(share)
}

/// The names in order of how often, and of when they came first.
pub fn most(counts: Vec<(String, usize)>) -> Value {
    let mut counts = counts;
    counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    counts.into_iter().collect::<Map>().into()
}

/// One more of a name.
pub fn count(counts: &mut Vec<(String, usize)>, name: &str) {
    match counts.iter_mut().find(|(other, _)| other == name) {
        Some((_, count)) => *count += 1,
        None => counts.push((name.into(), 1)),
    }
}

/// Where the first right one stands, from 1.
pub fn first(seen: &[String], right: &HashSet<String>) -> Option<usize> {
    seen.iter()
        .position(|word| right.contains(word))
        .map(|at| at + 1)
}

/// Top1 and Recall@8/@100 three ways: the exact spelling, approved variants also, and
/// (for reference only) proposed ones also. A sentence that could not be asked counts as
/// wrong and is reported.
pub fn score<'a>(
    items: impl ExactSizeIterator<Item = (&'a str, &'a str)>,
    shown: &[&Seen],
    rows: &[Variant],
) -> Value {
    let total = items.len();
    let ways = [
        ("exact", vec![]),
        ("approved", having(rows, &["approved"])),
        ("proposed", having(rows, &["approved", "proposed"])),
    ];
    let mut hits = [[0usize; 3]; 3];
    let (mut misses, mut used): (Vec<Value>, _) = (Vec::new(), Vec::new());
    // How often each spelling is asked for does not matter, but its ways take time.
    let mut known: HashMap<&str, [HashSet<String>; 3]> = HashMap::new();
    for ((reading, surface), seen) in items.zip(shown) {
        let rights = known
            .entry(surface)
            .or_insert_with(|| [0, 1, 2].map(|at| spellings(surface, &ways[at].1)));
        let seen = seen.as_deref().unwrap_or_default();
        for (at, (way, allowed)) in ways.iter().enumerate() {
            let rank = first(seen, &rights[at]);
            for (count, last) in hits[at].iter_mut().zip([1, 8, usize::MAX]) {
                *count += usize::from(rank.is_some_and(|rank| rank <= last));
            }
            if *way == "proposed" && rank == Some(1) && seen[0] != surface {
                for row in allowed {
                    if spellings(surface, &[row]).contains(&seen[0]) {
                        count(&mut used, &row.id);
                    }
                }
            }
            if *way == "approved" && rank != Some(1) {
                misses.push(object! {"reading": reading, "wanted": surface, "first": seen.first(), "rank": rank});
            }
        }
    }
    let states = STATUSES.map(|state| (state.to_owned(), having(rows, &[state]).len()));
    let mut found = object! {
        "sentences": total,
        "failed": shown.iter().filter(|seen| seen.is_none()).count(),
        "variants": states.into_iter().collect::<Map>(),
    };
    for ((way, _), hits) in ways.iter().zip(hits) {
        let rate = |part: usize| object! {"count": part, "total": total, "rate": rounded(part as f64 / total as f64)};
        let [first, page, all] = hits.map(rate);
        found.set(
            way,
            object! {"top1": first, "recall@8": page, "recall@100": all},
        );
    }
    found.set("proposedRowsThatChangedTop1", most(used));
    found.set("misses", misses);
    found
}

/// The surfaces of a list that the probe saw, unless it failed.
pub fn surfaces(observation: &Value) -> Seen {
    let word = |c: &Value| c["surface"].as_str().unwrap_or_default().to_owned();
    let failed = fault(observation).is_some();
    (!failed).then(|| observation["candidates"].items().map(word).collect())
}

/// What conversion shows first for each sentence, typed at once.
pub fn measure(set: &Path, rows: &[Variant], probe: &mut dyn Answers) -> Result<Value> {
    let items = read_items(set)?;
    let mut shown = Vec::new();
    for (number, item) in items.iter().enumerate() {
        let typed = Typed::Reading(&item.reading);
        let answer = probe.ask(&format!("s{number}"), typed, &["conversion"], 100)?;
        let mut lists = answer["observations"].items();
        let presented = |o: &&Value| o["stage"].as_str() == Some("presented") && fault(o).is_none();
        shown.push(lists.find(presented).and_then(surfaces));
    }
    let name = set.file_name().unwrap_or_default().to_string_lossy();
    let mut found = object! {"set": name.into_owned()};
    let pairs = items
        .iter()
        .map(|item| (item.reading.as_str(), item.surface.as_str()));
    found.merge(&score(pairs, &shown.iter().collect::<Vec<_>>(), rows));
    Ok(found)
}

pub fn describe(result: &Value, show: usize) -> String {
    let plain = |value: &Value| value.as_str().map_or_else(|| none(value), str::to_owned);
    let listed = |value: &Value, swapped: bool| {
        let pair = |(name, count): &(String, Value)| {
            let count = count.line();
            if swapped {
                format!("{count} {name}")
            } else {
                format!("{name} {count}")
            }
        };
        value.pairs().map(pair).collect::<Vec<_>>().join(", ")
    };
    let mut lines = vec![
        format!(
            "{} sentences of {}; {} could not be asked",
            result["sentences"].line(),
            plain(&result["set"]),
            result["failed"].line()
        ),
        format!("variants: {}", listed(&result["variants"], true)),
    ];
    for (way, label) in [
        ("exact", "exact spelling"),
        ("approved", "with approved variants"),
        ("proposed", "with proposed variants too (not a result)"),
    ] {
        let count = |metric: &str| result[way][metric]["count"].line();
        lines.push(format!(
            "{label:44} top1 {:>5}  recall@8 {:>5}  recall@100 {:>5}",
            count("top1"),
            count("recall@8"),
            count("recall@100")
        ));
    }
    let used = &result["proposedRowsThatChangedTop1"];
    if used.pairs().len() > 0 {
        let used = listed(used, false);
        lines.push(format!("proposed rows that would change top1: {used}"));
    }
    for miss in result["misses"].items().take(show) {
        lines.push(format!(
            "  {}  wanted {}  first {}  rank {}",
            plain(&miss["reading"]),
            plain(&miss["wanted"]),
            plain(&miss["first"]),
            plain(&miss["rank"])
        ));
    }
    lines.join("\n")
}

fn none(value: &Value) -> String {
    if value.is_null() {
        "None".into()
    } else {
        value.line()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::runtime::tests::folder;

    pub fn row(id: &str, written: &str, variant: &str, guarded: bool, status: &str) -> Variant {
        Variant {
            id: id.into(),
            written: written.into(),
            variant: variant.into(),
            guarded,
            status: status.into(),
        }
    }

    fn sorted(text: &str, rows: &[Variant]) -> Vec<String> {
        let mut found: Vec<String> = spellings(text, &rows.iter().collect::<Vec<_>>())
            .into_iter()
            .collect();
        found.sort();
        found
    }

    #[test]
    fn spellings_go_both_ways_and_together() {
        let rows = [
            row("a", "下さい", "ください", false, "approved"),
            row("b", "私達", "私たち", false, "approved"),
        ];
        let mut all = [
            "私達に下さい",
            "私たちに下さい",
            "私達にください",
            "私たちにください",
        ];
        all.sort_unstable();
        assert_eq!(sorted("私達に下さい", &rows), all);
        assert_eq!(sorted("私たちにください", &rows), all);
        assert_eq!(sorted("私達", &[]), ["私達"]);
    }

    #[test]
    fn a_guard_keeps_a_word_inside_another() {
        let rows = [row("a", "分から", "わから", true, "approved")];
        assert_eq!(sorted("自分から言う", &rows), ["自分から言う"]);
        assert!(sorted("よく分からない", &rows).contains(&"よくわからない".into()));
    }

    #[test]
    fn exact_approved_and_proposed_are_apart() {
        let rows = [
            row("a", "下さい", "ください", false, "approved"),
            row("b", "分かる", "わかる", false, "proposed"),
            row("c", "鞄", "かばん", false, "rejected"),
        ];
        let items = [
            ("いいよ", "良いよ"),
            ("ください", "下さい"),
            ("わかる", "分かる"),
            ("かばん", "鞄"),
            ("なし", "無し"),
        ];
        let list = |words: &[&str]| Some(words.iter().map(|w| (*w).to_owned()).collect());
        let shown: [Seen; 5] = [
            list(&["良いよ"]),
            list(&["ください", "下さい"]),
            list(&["わかる"]),
            list(&["かばん"]),
            None,
        ];
        let found = score(items.into_iter(), &shown.each_ref(), &rows);
        assert_eq!(found["failed"].as_int(), Some(1));
        let top = ["exact", "approved", "proposed"].map(|way| found[way]["top1"]["count"].as_int());
        assert_eq!(top, [Some(1), Some(2), Some(3)]);
        assert_eq!(
            found["exact"]["recall@8"].line(),
            r#"{"count": 2, "total": 5, "rate": 0.4}"#
        );
        assert_eq!(
            found["proposedRowsThatChangedTop1"].line(),
            r#"{"a": 1, "b": 1}"#
        );
        let wanted: Vec<_> = found["misses"]
            .items()
            .map(|miss| miss["wanted"].as_str().unwrap())
            .collect();
        assert_eq!(wanted, ["分かる", "鞄", "無し"]);
    }

    #[test]
    fn the_table_of_this_repository_is_right_and_a_wrong_one_is_refused() {
        let root = paths::root().unwrap();
        assert!(!variants(&root, &root.join(VARIANTS)).unwrap().is_empty());
        let folder = folder("variants");
        let path = folder.join("v.tsv");
        let head = COLUMNS.join("\t");
        for body in [
            "a\t下さい\tください\tany\tx\tmaybe",
            "a\t下さい\t下さい\tany\tx\tproposed",
            "a\t下さい\tください\tany\tx\tproposed\na\t事\tこと\tany\tx\tproposed",
            "a\t下さい\tください\tany\tx\tproposed\nb\t下さい\tください\tany\tx\tproposed",
            "a\t下さい\tください\tsomewhere\tx\tproposed",
            "a\t下さい\tください\tany\t\tproposed",
            "a\t下さい",
        ] {
            std::fs::write(&path, format!("{head}\n{body}\n")).unwrap();
            assert!(variants(&root, &path).is_err(), "{body}");
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn what_the_models_never_saw_is_left_out_as_they_decide() {
        // As `everyday-models` says of each.
        for (text, wanted) in [
            ("喋りすぎだと思う。", true),
            ("ああ君がやったんだね", true),
            ("今日は晴れ！", false),
            ("こんにちは", false),
            ("猫 3匹", true),
            ("猫 27匹", true),
            // Those of Packages/Trainer, which had a copy of this rule of its own.
            ("きみにちょっとしたものをもってきたよ。", false),
            ("何かしてみましょう。", false),
            ("「喋りすぎだと思う」。", true),
            ("ああ、君がやったんだね！", true),
        ] {
            assert_eq!(is_left_out(&bare(text)), wanted, "{text}");
        }
        // The CRC-32 of zlib.
        assert_eq!(gzip::checksum(b"123456789"), 0xcbf4_3926);
    }

    /// Made-up sentences that the models leave out.
    fn unseen(base: &str, count: usize) -> Vec<String> {
        let all = (0..).map(|number| format!("{base}{number}"));
        all.filter(|text| is_left_out(&bare(text)))
            .take(count)
            .collect()
    }

    /// An archive of sentences, and what reads each as the table says.
    fn archive(folder: &Path, texts: &[(&str, String)]) -> (PathBuf, HashMap<String, String>) {
        let lines = texts.iter().enumerate();
        let lines = lines.map(|(at, (text, _))| format!("{}\tjpn\t{text}\tsomeone\t\\N\n", at + 1));
        let path = folder.join("tatoeba.tsv.bz2");
        let packed = bzip2::tests::packed(lines.collect::<String>().as_bytes());
        std::fs::write(&path, packed).unwrap();
        let readings = texts
            .iter()
            .map(|(text, reading)| (bare(text), reading.clone()));
        (path, readings.collect())
    }

    fn set(folder: &Path, name: &str, items: &[[&str; 2]]) -> PathBuf {
        let path = folder.join(name);
        let value: Value = items.iter().map(|pair| pair.to_vec()).collect();
        std::fs::write(&path, value.line()).unwrap();
        path
    }

    fn readings_of(path: &Path) -> Vec<String> {
        let value = Value::parse(&std::fs::read(path).unwrap()).unwrap();
        let first = |row: &Value| row.items().next().unwrap().as_str().unwrap().to_owned();
        value.items().map(first).collect()
    }

    #[test]
    fn a_fresh_set_has_only_what_no_set_has() {
        let folder = folder("fresh");
        let texts = unseen("木", 6);
        let long = |kana: &str, size: usize| kana.repeat(size);
        let made = [
            (texts[0].as_str(), "き".to_owned()),
            (&texts[1], long("か", 20)),
            (&texts[2], long("あ", 20)), // A reading that a used set has.
            (&texts[3], long("い", 10)), // As long as the sets themselves take.
            (&texts[4], long("う", 30)), // Too long.
            (&texts[5], long("え", 18)), // A sentence that a used set has.
        ];
        let (path, readings) = archive(&folder, &made);
        let mut read = |text: &str| Ok(readings[text].clone());
        let used = set(
            &folder,
            "development.json",
            &[
                [&long("あ", 20), "別の文"],
                ["べつ", &format!("「{}」", texts[5])],
            ],
        );
        let wish = |name, longest, used| Fresh {
            used,
            count: 5,
            seed: 1,
            name,
            longest,
        };
        let output = folder.join("out");
        let first = wish("fresh-holdout", 24, vec![used.clone()]);
        let found = make_fresh_set(&path, &output, &mut read, &first).unwrap();
        let place = output.join("fresh-holdout.json");
        assert_eq!(readings_of(&place), ["き".to_owned(), long("か", 20)]);
        assert_eq!(
            (found["short"].as_int(), found["long"].as_int()),
            (Some(1), Some(1))
        );
        let manifest = std::fs::read(output.join("fresh-holdout.manifest.json")).unwrap();
        let manifest = Value::parse(&manifest).unwrap();
        assert_eq!(manifest["tatoeba_ids"].line(), "[1, 2]");
        assert_eq!(
            manifest["sha256"].as_str(),
            Some(hash::file(&place).unwrap().as_str())
        );
        // Made once: it is not made again over itself.
        assert!(make_fresh_set(&path, &output, &mut read, &first).is_err());
        // The next one leaves out the first, and may take longer readings.
        let next = wish("fresh-holdout-2", 40, vec![used, place]);
        make_fresh_set(&path, &output, &mut read, &next).unwrap();
        assert_eq!(
            readings_of(&output.join("fresh-holdout-2.json")),
            [long("う", 30)]
        );
        for (name, longest) in [
            ("next", 24),
            ("../x-holdout", 24),
            ("holdout-3", 16),
            ("holdout-3", 1000),
        ] {
            let bad = wish(name, longest, vec![]);
            assert!(make_fresh_set(&path, &output, &mut read, &bad).is_err());
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn items_say_what_they_belong_to_or_nothing() {
        let folder = folder("items");
        let path = folder.join("s.json");
        let read = |text: &str| {
            std::fs::write(&path, text).unwrap();
            read_items(&path)
        };
        let found = read(
            r#"[["ほし", "星"], {"reading": "ほし", "surface": "星", "family": "f", "extra": 1}]"#,
        )
        .unwrap();
        assert_eq!(found[0].family, None);
        assert_eq!(found[1].family.as_deref(), Some("f"));
        for wrong in [
            "[]",
            "{}",
            r#"[["a"]]"#,
            r#"[{"reading": "a"}]"#,
            r#"[{"reading": "a", "surface": "b", "family": 1}]"#,
            r#"[["a", ""]]"#,
        ] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
