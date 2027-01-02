//! A list of well-known names from Wikidata (#167, docs/proper-nouns.md): people,
//! works, facilities and organisations with a Japanese label and a reading in kana
//! (P1814), split into a part for development and a part that is looked at once.
//!
//! Wikidata's data is CC0. Only the label, the reading, the item and its number of
//! sitelinks are kept: nothing else about a person.
use crate::{
    dataset::ledger::{Ledger, Set},
    error::{refused, unusable, Error, Result},
    json, paths,
    sentences::is_kanji,
    today,
    value::Value,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    process::Command,
    time::Duration,
};
use unicode_normalization::UnicodeNormalization;

pub const MANIFEST: &str = "Data/quality/name-list.json";
pub const FOLDER: &str = "build/quality/name-list";
pub const ENDPOINT: &str = "https://query.wikidata.org/sparql";
/// No personal details: the tool and where it comes from.
pub const AGENT: &str = "OreoreIME-quality-tool/0.1 (https://github.com/myzkey/oreoreime)";
pub const SEED: u64 = 167;
/// The share of each kind for development; the rest is the check, used once.
pub const DEVELOPMENT: f64 = 0.6;
pub const PAGE: usize = 2000;
/// The most kana for one kanji in a reading that is not obviously another name's.
const PER_KANJI: usize = 5;

pub const QUERY: &str = "SELECT ?item ?label ?kana ?links WHERE {
  ?item wdt:P31 wd:{class}; wdt:P1814 ?kana; wikibase:sitelinks ?links; rdfs:label ?label.
  FILTER(LANG(?label) = \"ja\")
  FILTER(?links >= {threshold})
}
ORDER BY ?item ?kana
LIMIT {limit} OFFSET {offset}";

/// One kind: the classes its items are instances of (P31, not their subclasses), and
/// how many sitelinks an item needs at least to count as well known.
#[derive(Clone, Copy)]
pub struct Kind {
    pub name: &'static str,
    pub threshold: u32,
    pub classes: &'static [(&'static str, &'static str)],
}

/// In this order: an item of two kinds is of the first.
pub const KINDS: [Kind; 4] = [
    Kind {
        name: "person",
        threshold: 20,
        classes: &[("Q5", "human")],
    },
    Kind {
        name: "work",
        threshold: 3,
        classes: &[
            ("Q21198342", "manga series"),
            ("Q8274", "manga"),
            ("Q63952888", "anime television series"),
            ("Q20650540", "anime film"),
            ("Q11424", "film"),
            ("Q5398426", "television series"),
            ("Q15416", "television program"),
            ("Q7889", "video game"),
            ("Q7058673", "video game series"),
            ("Q7725634", "literary work"),
            ("Q47461344", "written work"),
            ("Q41298", "magazine"),
            ("Q105543609", "musical work/composition"),
            ("Q7366", "song"),
            ("Q134556", "single"),
            ("Q482994", "album"),
            ("Q196600", "media franchise"),
        ],
    },
    Kind {
        name: "facility",
        threshold: 10,
        classes: &[
            ("Q55488", "railway station"),
            ("Q928830", "metro station"),
            ("Q1248784", "airport"),
            ("Q845945", "Shinto shrine"),
            ("Q5393308", "Buddhist temple"),
            ("Q92026", "Japanese castle"),
            ("Q23413", "castle"),
            ("Q16560", "palace"),
            ("Q33506", "museum"),
            ("Q207694", "art museum"),
            ("Q4409567", "prefectural museum"),
            ("Q41176", "building"),
            ("Q11303", "skyscraper"),
            ("Q1440300", "observation tower"),
            ("Q12280", "bridge"),
            ("Q537127", "road bridge"),
            ("Q483110", "stadium"),
            ("Q39715", "lighthouse"),
            ("Q44782", "port"),
            ("Q22698", "park"),
        ],
    },
    Kind {
        name: "organisation",
        threshold: 5,
        classes: &[
            ("Q43229", "organization"),
            ("Q4830453", "business"),
            ("Q783794", "company"),
            ("Q6881511", "enterprise"),
            ("Q1480166", "kabushiki gaisha"),
            ("Q60997538", "kōkai gaisha"),
            ("Q219577", "holding company"),
            ("Q85907346", "rail company (Japan)"),
            ("Q8018268", "major railway company"),
            ("Q10438042", "bus company"),
            ("Q215380", "musical group"),
            ("Q641066", "girl group"),
            ("Q11446438", "female idol group"),
            ("Q216337", "boy band"),
            ("Q3918", "university"),
            ("Q902104", "private university"),
            ("Q265662", "national university"),
            ("Q2085381", "publishing house"),
            ("Q96888669", "academic publisher"),
            ("Q1616075", "television station"),
            ("Q14350", "radio station"),
            ("Q1110794", "daily newspaper"),
            ("Q210167", "video game developer"),
            ("Q18127", "record label"),
            ("Q5354754", "talent agency"),
            ("Q7278", "political party"),
            ("Q476028", "association football club"),
            ("Q327333", "government agency"),
        ],
    },
];

/// What the check part is for. Most of its names are in the shipped table
/// (`on_check` of Data/proper-nouns.json), so it cannot tell how well names that are
/// not in the table come out; Data/quality/new-names.json has a closed set for that.
pub const PURPOSE: &str = "decided 2027-01-02, before it was opened: the check is used once, only to see that names which the shipped table has come out (most of its names are in the table: on_check of Data/proper-nouns.json); it does not measure names that are not in the table, which the closed part of Data/quality/new-names.json measures";

/// Why an item is not on the list, in the order in which it is checked.
pub const REASONS: [&str; 7] = [
    "brackets",
    "list",
    "label-characters",
    "readings",
    "reading-characters",
    "reading-mismatch",
    "duplicate",
];

pub fn query(class: &str, threshold: u32, offset: usize) -> String {
    QUERY
        .replace("{class}", class)
        .replace("{threshold}", &threshold.to_string())
        .replace("{limit}", &PAGE.to_string())
        .replace("{offset}", &offset.to_string())
}

/// One page of results, as the manifest names it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub kind: String,
    pub class: String,
    pub threshold: u32,
    pub offset: usize,
    pub rows: usize,
    pub sha256: String,
}

impl Page {
    pub fn file(&self) -> String {
        format!("raw/{}-{}-{}.json", self.kind, self.class, self.offset)
    }
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Made {
    pub file: String,
    pub sha256: String,
    pub inputs: usize,
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u32,
    pub about: String,
    pub source: String,
    pub license: String,
    pub endpoint: String,
    pub agent: String,
    pub fetched: String,
    pub query: String,
    pub kinds: BTreeMap<String, KindRecord>,
    pub rules: Vec<String>,
    pub seed: u64,
    pub development: f64,
    pub pages: Vec<Page>,
    /// What the check is used for, decided before it is opened.
    pub purpose: String,
    pub dropped: BTreeMap<String, BTreeMap<String, usize>>,
    pub counts: BTreeMap<String, Counts>,
    pub files: BTreeMap<String, Made>,
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct KindRecord {
    pub threshold: u32,
    pub classes: BTreeMap<String, String>,
}

#[derive(Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Counts {
    pub items: usize,
    pub kept: usize,
    pub development: usize,
    pub check: usize,
}

const RULES: [&str; 9] = [
    "an item of two kinds is of the first of person, work, facility, organisation; the classes are those of P31 itself, not their subclasses",
    "brackets: the label has (), （）, [], 「」, 『』, 【】 or the like",
    "list: the label has 一覧",
    "label-characters: the label has characters other than kanji, kana, ー and ・ (Latin letters, digits, spaces, signs)",
    "the reading (P1814) is NFKC-normalised, spaces are taken out, and ・ and = too unless the label has ・; katakana become hiragana",
    "readings: the item has two or more readings that differ after that",
    "reading-characters: the reading has characters other than hiragana, ー (and ・ when the label has it)",
    "reading-mismatch: the kana, ー and ・ of the label are not found in the reading in their order, or a run of n kanji stands for fewer than n or more than 5n characters of the reading, or for one that begins with a small kana, っ, ー or ん",
    "duplicate: another item kept already has the same reading and label",
];

/// One name of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub item: String,
    pub kind: &'static str,
    pub label: String,
    pub reading: String,
    pub links: i64,
}

/// One row of results: item, label, kana and sitelinks.
pub type Row = (String, String, String, i64);

/// What a page of SPARQL results has: (item, label, kana, sitelinks) for each row.
pub fn rows(bytes: &[u8]) -> Result<Vec<Row>> {
    let value = Value::parse(bytes).map_err(|e| Error::Refused(format!("results: {e}")))?;
    let Some(bindings) = value["results"]["bindings"].as_list() else {
        return refused("results: no results.bindings");
    };
    let mut found = Vec::new();
    for row in bindings {
        let text = |name: &str| row[name]["value"].as_str().map(str::to_owned);
        let (Some(item), Some(label), Some(kana), Some(links)) =
            (text("item"), text("label"), text("kana"), text("links"))
        else {
            return refused("results: a row without item, label, kana or links");
        };
        let item = item.rsplit('/').next().unwrap_or_default().to_owned();
        let links = links
            .parse()
            .map_err(|_| Error::Refused(format!("results: {item}: links {links}")))?;
        found.push((item, label, kana, links));
    }
    Ok(found)
}

fn is_small(c: char) -> bool {
    "ぁぃぅぇぉゃゅょゎゕゖっーん".contains(c)
}

fn is_katakana(c: char) -> bool {
    matches!(c, 'ァ'..='ヶ')
}

fn is_hiragana(c: char) -> bool {
    matches!(c, 'ぁ'..='ゖ')
}

fn hiragana(c: char) -> char {
    if is_katakana(c) {
        char::from_u32(u32::from(c) - 0x60).unwrap_or(c)
    } else {
        c
    }
}

/// Why a label is not taken, if it is not.
pub fn label_fault(label: &str) -> Option<&'static str> {
    let brackets = "()（）[]［］{}｛｝「」『』【】〈〉《》〔〕";
    if label.chars().any(|c| brackets.contains(c)) {
        return Some("brackets");
    }
    if label.contains("一覧") {
        return Some("list");
    }
    let plain = |c: char| {
        is_kanji(c) || is_hiragana(c) || is_katakana(c) || matches!(c, 'ー' | '・' | '〆')
    };
    if label.is_empty() || !label.chars().all(plain) {
        return Some("label-characters");
    }
    None
}

/// The reading of P1814 as it is typed: hiragana, without spaces.
pub fn normalised(kana: &str, label: &str) -> String {
    let dots = label.contains('・');
    kana.nfkc()
        .filter(|c| !c.is_whitespace())
        .filter(|c| dots || !matches!(c, '・' | '=' | '゠'))
        .map(hiragana)
        .collect()
}

pub fn reading_fault(reading: &str, label: &str) -> Option<&'static str> {
    let dots = label.contains('・');
    let plain = |c: char| is_hiragana(c) || c == 'ー' || (dots && c == '・');
    if reading.is_empty() || !reading.chars().all(plain) {
        return Some("reading-characters");
    }
    if !matches(label, reading) {
        return Some("reading-mismatch");
    }
    None
}

enum Token {
    Literal(char),
    /// A run of so many kanji (ヶ and ヵ too, which are read か, が or こ).
    Kanji(usize),
}

/// Whether the reading can be the label's: its kana, ー and ・ in their places, and
/// between 1 and 5 characters of the reading for each kanji.
pub fn matches(label: &str, reading: &str) -> bool {
    let mut tokens: Vec<Token> = Vec::new();
    for c in label.chars() {
        let kanji = is_kanji(c) || matches!(c, 'ヶ' | 'ヵ' | '〆');
        match (kanji, tokens.last_mut()) {
            (true, Some(Token::Kanji(n))) => *n += 1,
            (true, _) => tokens.push(Token::Kanji(1)),
            (false, _) => tokens.push(Token::Literal(hiragana(c))),
        }
    }
    let reading: Vec<char> = reading.chars().collect();
    // Where in the reading each token may end.
    let mut reached = vec![false; reading.len() + 1];
    reached[0] = true;
    for token in &tokens {
        let mut next = vec![false; reading.len() + 1];
        for (at, _) in reached.iter().enumerate().filter(|(_, r)| **r) {
            match token {
                Token::Literal(c) => {
                    if reading.get(at) == Some(c) {
                        next[at + 1] = true;
                    }
                }
                Token::Kanji(n) => {
                    if reading.get(at).is_none_or(|c| is_small(*c)) {
                        continue;
                    }
                    let most = (at + n * PER_KANJI).min(reading.len());
                    if at + n <= most {
                        next[at + n..=most].fill(true);
                    }
                }
            }
        }
        reached = next;
    }
    reached[reading.len()]
}

/// A number from the seed and the item, the same each time.
fn order(seed: u64, item: &str) -> String {
    oreoreime_core::sha256::hex(format!("{seed}:{item}").as_bytes())
}

/// What the pages give: the names kept, and for each kind how many items were seen and
/// why the others were dropped.
pub struct Picked {
    pub kept: Vec<Entry>,
    pub items: BTreeMap<&'static str, usize>,
    pub dropped: BTreeMap<&'static str, BTreeMap<&'static str, usize>>,
}

/// The items of the pages, each once, checked. `pages` is in the order of KINDS and of
/// their classes.
pub fn pick(pages: &[(&'static str, Vec<Row>)]) -> Picked {
    pick_of(&KINDS, pages)
}

/// The same, for kinds of its own (`proper_noun_entries`), in their order.
pub fn pick_of(kinds: &[Kind], pages: &[(&'static str, Vec<Row>)]) -> Picked {
    // Item -> (kind, label, readings, links), the first kind that has it.
    let mut seen: BTreeMap<String, (&'static str, String, BTreeSet<String>, i64)> = BTreeMap::new();
    let mut order_seen: Vec<String> = Vec::new();
    for (kind, rows) in pages {
        for (item, label, kana, links) in rows {
            let entry = seen.entry(item.clone()).or_insert_with(|| {
                order_seen.push(item.clone());
                (*kind, label.clone(), BTreeSet::new(), *links)
            });
            if entry.0 == *kind && entry.1 == *label {
                entry.2.insert(normalised(kana, label));
            }
        }
    }
    let mut items: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut dropped: BTreeMap<&'static str, BTreeMap<&'static str, usize>> = BTreeMap::new();
    for kind in kinds {
        items.insert(kind.name, 0);
        dropped.insert(kind.name, REASONS.iter().map(|r| (*r, 0)).collect());
    }
    let mut kept: Vec<Entry> = Vec::new();
    let mut pairs: BTreeSet<(String, String)> = BTreeSet::new();
    // Sorted by kind, then by item, so that which of two alike is kept does not
    // depend on the order of the pages.
    let rank = |kind: &str| kinds.iter().position(|k| k.name == kind).unwrap_or(0);
    let number = |item: &str| item.trim_start_matches('Q').parse::<u64>().unwrap_or(0);
    order_seen.sort_by_key(|item| (rank(seen[item].0), number(item)));
    for item in order_seen {
        let (kind, label, readings, links) = &seen[&item];
        *items.entry(kind).or_default() += 1;
        let fault = label_fault(label)
            .or_else(|| (readings.len() != 1).then_some("readings"))
            .or_else(|| {
                let reading = readings.first().expect("one reading");
                reading_fault(reading, label)
            })
            .or_else(|| {
                let pair = (readings.first().cloned().unwrap_or_default(), label.clone());
                (!pairs.insert(pair)).then_some("duplicate")
            });
        if let Some(reason) = fault {
            *dropped.entry(kind).or_default().entry(reason).or_default() += 1;
            continue;
        }
        kept.push(Entry {
            item: item.clone(),
            kind,
            label: label.clone(),
            reading: readings.first().cloned().unwrap_or_default(),
            links: *links,
        });
    }
    Picked {
        kept,
        items,
        dropped,
    }
}

/// Each kind split on its own: its names sorted by SHA-256 of the seed and the item,
/// the first 60% for development. Both parts are sorted by kind and item.
pub fn split(kept: &[Entry], seed: u64) -> (Vec<Entry>, Vec<Entry>) {
    let (mut development, mut check) = (Vec::new(), Vec::new());
    for kind in &KINDS {
        let mut of_kind: Vec<&Entry> = kept.iter().filter(|e| e.kind == kind.name).collect();
        of_kind.sort_by_key(|e| order(seed, &e.item));
        let cut = (of_kind.len() as f64 * DEVELOPMENT).round() as usize;
        let (a, b) = of_kind.split_at(cut);
        development.extend(a.iter().map(|e| (*e).clone()));
        check.extend(b.iter().map(|e| (*e).clone()));
    }
    let number = |item: &str| item.trim_start_matches('Q').parse::<u64>().unwrap_or(0);
    for part in [&mut development, &mut check] {
        part.sort_by_key(|e| {
            let rank = KINDS.iter().position(|k| k.name == e.kind).unwrap_or(0);
            (rank, number(&e.item))
        });
    }
    (development, check)
}

/// A part as a set that `proper-nouns` reads: items of the category `name`.
pub fn set_text(entries: &[Entry]) -> String {
    let items: Vec<Value> = entries
        .iter()
        .map(|e| {
            crate::object! {
                "id": format!("wikidata/{}", e.item),
                "category": "name",
                "source": format!("wikidata-{}", e.kind),
                "kind": e.kind,
                "reading": e.reading.as_str(),
                "surface": e.label.as_str(),
                "sitelinks": e.links,
            }
        })
        .collect();
    Value::List(items).pretty(1) + "\n"
}

/// Asks the endpoint with curl, a few times if it is busy, and gives the bytes.
pub fn ask(text: &str) -> Result<Vec<u8>> {
    let mut waited = 0;
    for attempt in 1..=4 {
        let done = Command::new("curl")
            .args(["-sS", "-f", "-m", "120", "-G"])
            .args(["-H", &format!("User-Agent: {AGENT}")])
            .args(["-H", "Accept: application/sparql-results+json"])
            .arg("--data-urlencode")
            .arg(format!("query={text}"))
            .arg(ENDPOINT)
            .output()
            .map_err(|e| Error::Unusable(format!("curl: {e}")))?;
        if done.status.success() && Value::parse(&done.stdout).is_ok() {
            return Ok(done.stdout);
        }
        let why = String::from_utf8_lossy(&done.stderr);
        eprintln!("attempt {attempt}: {}", why.trim());
        waited += 30 * attempt;
        std::thread::sleep(Duration::from_secs(30 * attempt as u64));
    }
    unusable(format!(
        "{ENDPOINT}: no answer after waiting {waited} seconds"
    ))
}

/// Fetches every page anew into `folder`/raw.
fn fetch(root: &Path, folder: &Path) -> Result<Vec<Page>> {
    fetch_at(root, folder, &KINDS, |kind| kind.threshold)
}

/// Fetches every page anew into `folder`/raw, each kind at the sitelinks that
/// `threshold` gives it.
pub fn fetch_at(
    root: &Path,
    folder: &Path,
    kinds: &[Kind],
    threshold: impl Fn(&Kind) -> u32,
) -> Result<Vec<Page>> {
    let mut pages = Vec::new();
    for kind in kinds {
        for (class, _) in kind.classes {
            let mut offset = 0;
            loop {
                let bytes = ask(&query(class, threshold(kind), offset))?;
                let count = rows(&bytes)?.len();
                let page = Page {
                    kind: kind.name.into(),
                    class: (*class).into(),
                    threshold: threshold(kind),
                    offset,
                    rows: count,
                    sha256: oreoreime_core::sha256::hex(&bytes),
                };
                paths::write(root, &folder.join(page.file()), &bytes, &[])?;
                eprintln!("{} {} +{}: {} rows", kind.name, class, offset, count);
                pages.push(page);
                // Politely, one query after the other.
                std::thread::sleep(Duration::from_secs(2));
                if count < PAGE {
                    break;
                }
                offset += PAGE;
            }
        }
    }
    Ok(pages)
}

/// Reads the pages that were fetched, each with the SHA-256 the manifest has.
fn stored(folder: &Path, pages: &[Page]) -> Result<Vec<(&'static str, Vec<Row>)>> {
    stored_at(folder, pages, MANIFEST, &KINDS, |kind| kind.threshold)
}

/// The same, for pages that `manifest` names, fetched at `threshold`.
pub fn stored_at(
    folder: &Path,
    pages: &[Page],
    manifest: &str,
    kinds: &[Kind],
    threshold: impl Fn(&Kind) -> u32,
) -> Result<Vec<(&'static str, Vec<Row>)>> {
    let mut found = Vec::new();
    for page in pages {
        let Some(kind) = kinds.iter().find(|k| k.name == page.kind) else {
            return refused(format!("{manifest}: no kind {}", page.kind));
        };
        let known = kind.classes.iter().any(|(c, _)| *c == page.class);
        if !known || page.threshold != threshold(kind) {
            return refused(format!(
                "{manifest}: {} {} at {} is not asked by this version; fetch again",
                page.kind, page.class, page.threshold
            ));
        }
        let path = folder.join(page.file());
        let bytes = paths::read(&path)?;
        let digest = oreoreime_core::sha256::hex(&bytes);
        if digest != page.sha256 {
            return refused(format!(
                "{}: SHA-256 {digest}, not {} of {manifest}",
                path.display(),
                page.sha256
            ));
        }
        found.push((kind.name, rows(&bytes)?));
    }
    Ok(found)
}

/// Both parts of the list as the manifest made them, from its pages: for counting
/// what is on them, not for opening the check.
pub fn parts(root: &Path) -> Result<(Vec<Entry>, Vec<Entry>)> {
    let known: Manifest = json::read(&root.join(MANIFEST))?;
    let picked = pick(&stored(&root.join(FOLDER), &known.pages)?);
    Ok(split(&picked.kept, known.seed))
}

/// Makes the list: fetched anew with `fetch`, otherwise from the pages of the
/// manifest. Writes both parts, the manifest, and the parts into the ledger, the check
/// as a release holdout that nobody has opened.
pub fn make(root: &Path, fetching: bool) -> Result<Value> {
    let folder = root.join(FOLDER);
    let manifest_path = root.join(MANIFEST);
    let (pages, fetched) = if fetching {
        (fetch(root, &folder)?, today::date())
    } else {
        if !manifest_path.is_file() {
            return refused(format!("{MANIFEST}: none yet; run with --fetch"));
        }
        let known: Manifest = json::read(&manifest_path)?;
        (known.pages, known.fetched)
    };
    let picked = pick(&stored(&folder, &pages)?);
    let (development, check) = split(&picked.kept, SEED);
    let mut files = BTreeMap::new();
    let mut ledger = Ledger::read(root)?;
    for (part, entries) in [("development", &development), ("check", &check)] {
        let name = format!("name-list/{part}.json");
        let place = folder.join(format!("{part}.json"));
        let text = set_text(entries);
        let sha256 = oreoreime_core::sha256::hex(text.as_bytes());
        // A check that is there already and was opened is not written over.
        if part == "check" && place.is_file() {
            let before = crate::hash::file(&place).map_err(crate::error::about(&place))?;
            let used = ledger.uses.iter().any(|u| u.sha256 == before);
            if used && before != sha256 {
                return refused(format!("{name}: opened already; it is not made again"));
            }
        }
        paths::write(root, &place, text.as_bytes(), &[])?;
        ledger.replace_unused(&name);
        let role = if part == "check" {
            "release"
        } else {
            "development"
        };
        ledger.add(
            sha256.clone(),
            Set {
                name: name.clone(),
                role: role.into(),
                inputs: entries.len(),
                made: today::date(),
                moved: None,
            },
        )?;
        files.insert(
            part.to_owned(),
            Made {
                file: format!("{FOLDER}/{part}.json"),
                sha256,
                inputs: entries.len(),
            },
        );
    }
    let mut counts: BTreeMap<String, Counts> = BTreeMap::new();
    for kind in &KINDS {
        let of = |part: &[Entry]| part.iter().filter(|e| e.kind == kind.name).count();
        counts.insert(
            kind.name.into(),
            Counts {
                items: picked.items[kind.name],
                kept: of(&picked.kept),
                development: of(&development),
                check: of(&check),
            },
        );
    }
    let manifest = Manifest {
        version: 1,
        about: "A list of well-known names from Wikidata for #167 (docs/proper-nouns.md), made by `ime-quality-rs name-list`. The list itself is under build/ and not kept in Git; its check part is a release holdout in dataset-uses.json, looked at once.".into(),
        source: "Wikidata, the labels in Japanese and P1814 (name in kana) of items".into(),
        license: "CC0 1.0: Wikidata's structured data is in the public domain, and needs no attribution".into(),
        endpoint: ENDPOINT.into(),
        agent: AGENT.into(),
        fetched,
        query: QUERY.into(),
        kinds: KINDS
            .iter()
            .map(|k| {
                let classes = k.classes.iter().map(|(c, l)| ((*c).into(), (*l).into()));
                (
                    k.name.into(),
                    KindRecord {
                        threshold: k.threshold,
                        classes: classes.collect(),
                    },
                )
            })
            .collect(),
        rules: RULES.iter().map(|r| (*r).into()).collect(),
        seed: SEED,
        development: DEVELOPMENT,
        pages,
        purpose: PURPOSE.into(),
        dropped: picked
            .dropped
            .iter()
            .map(|(k, reasons)| {
                let reasons = reasons.iter().map(|(r, n)| ((*r).into(), *n));
                ((*k).into(), reasons.collect())
            })
            .collect(),
        counts,
        files,
    };
    let text = json::pretty(&manifest)?;
    paths::write(root, &manifest_path, text.as_bytes(), &[MANIFEST])?;
    ledger.write(root)?;
    Value::parse(text.as_bytes()).map_err(Error::Refused)
}

pub fn describe(result: &Value) -> String {
    let count = |v: &Value| v.as_int().unwrap_or_default();
    let mut lines = vec![format!(
        "fetched {}; kind: items, kept, development, check",
        result["fetched"].as_str().unwrap_or("-")
    )];
    for (kind, c) in result["counts"].pairs() {
        let dropped: Vec<String> = result["dropped"][kind.as_str()]
            .pairs()
            .filter(|(_, n)| count(n) > 0)
            .map(|(r, n)| format!("{r} {}", count(n)))
            .collect();
        lines.push(format!(
            "  {kind:13} {:>6} {:>6} {:>6} {:>6}  dropped: {}",
            count(&c["items"]),
            count(&c["kept"]),
            count(&c["development"]),
            count(&c["check"]),
            dropped.join(", ")
        ));
    }
    for (part, made) in result["files"].pairs() {
        lines.push(format!(
            "  {part}: {} ({} names, SHA-256 {})",
            made["file"].as_str().unwrap_or("-"),
            count(&made["inputs"]),
            made["sha256"].as_str().unwrap_or("-")
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readings_are_normalised_and_checked_against_the_label() {
        assert_eq!(normalised("みやざき はやお", "宮崎駿"), "みやざきはやお");
        assert_eq!(normalised("ナガキ　リョウタ", "永木亮太"), "ながきりょうた");
        assert_eq!(normalised("ｶﾀｶﾅ", "片仮名"), "かたかな");
        assert_eq!(
            normalised("アルベルト・ジャコメッティ", "アルベルト・ジャコメッティ"),
            "あるべると・じゃこめってぃ"
        );
        assert_eq!(normalised("トム・ハンクス", "トムハンクス"), "とむはんくす");
        let fault = |kana: &str, label: &str| reading_fault(&normalised(kana, label), label);
        assert_eq!(fault("みやざき はやお", "宮崎駿"), None);
        assert_eq!(fault("ビートたけし", "ビートたけし"), None);
        assert_eq!(fault("かすみがせき", "霞ヶ関"), None);
        assert_eq!(fault("さとう", "佐藤琢磨"), Some("reading-mismatch"));
        assert_eq!(
            fault("ジェームズ・アーサー・ラヴェル・ジュニア", "ジム・ラヴェル"),
            Some("reading-mismatch")
        );
        assert_eq!(fault("ゑ", "ゑ"), None);
        assert_eq!(fault("ヷ", "ヷ"), Some("reading-characters"));
        assert_eq!(fault("ab", "宮崎"), Some("reading-characters"));
        // Six kana for one kanji is too many; one that begins with ん cannot be.
        assert_eq!(fault("あいうえおか", "亜"), Some("reading-mismatch"));
        assert_eq!(fault("んあ", "亜"), Some("reading-mismatch"));
        assert_eq!(label_fault("宮崎駿"), None);
        assert_eq!(label_fault("ONE PIECE"), Some("label-characters"));
        assert_eq!(label_fault("大谷翔平 (野球)"), Some("brackets"));
        assert_eq!(label_fault("日本の駅一覧"), Some("list"));
    }

    fn row(item: &str, label: &str, kana: &str) -> Row {
        (item.into(), label.into(), kana.into(), 30)
    }

    #[test]
    fn items_are_picked_once_and_split_by_kind() {
        let pages = vec![
            (
                "person",
                vec![
                    row("Q2", "宮崎駿", "みやざき はやお"),
                    row("Q3", "吉田茂", "よしだ しげる"),
                    row("Q3", "吉田茂", "よしだ しげお"),
                    row("Q4", "宮崎駿", "ミヤザキ ハヤオ"),
                    row("Q5", "佐", "さとう たくま"),
                ],
            ),
            (
                "facility",
                vec![
                    row("Q2", "宮崎駿", "みやざきはやお"),
                    row("Q9", "東京駅", "とうきょうえき"),
                ],
            ),
        ];
        let picked = pick(&pages);
        let items: Vec<&str> = picked.kept.iter().map(|e| e.item.as_str()).collect();
        assert_eq!(items, ["Q2", "Q9"]);
        assert_eq!(picked.items["person"], 4);
        assert_eq!(picked.items["facility"], 1);
        assert_eq!(picked.dropped["person"]["readings"], 1);
        assert_eq!(picked.dropped["person"]["duplicate"], 1);
        assert_eq!(picked.dropped["person"]["reading-mismatch"], 1);
        let many: Vec<Entry> = (0..10)
            .map(|n| Entry {
                item: format!("Q{n}"),
                kind: if n < 5 { "person" } else { "work" },
                label: "亜".into(),
                reading: "あ".into(),
                links: 1,
            })
            .collect();
        let (development, check) = split(&many, SEED);
        assert_eq!((development.len(), check.len()), (6, 4));
        assert_eq!(development.iter().filter(|e| e.kind == "person").count(), 3);
        assert_eq!(split(&many, SEED), (development.clone(), check));
        assert_ne!(split(&many, SEED + 1).0, development);
        let text = set_text(&development[..1]);
        assert!(text.contains("\"category\": \"name\""));
        assert!(text.contains("\"source\": \"wikidata-person\""));
    }

    #[test]
    fn results_are_read_row_by_row() {
        let bytes = r#"{"results":{"bindings":[{"item":{"value":"http://www.wikidata.org/entity/Q55400"},
            "label":{"value":"宮崎駿"},"kana":{"value":"みやざき はやお"},"links":{"value":"112"}}]}}"#.as_bytes();
        assert_eq!(
            rows(bytes).unwrap(),
            [(
                "Q55400".into(),
                "宮崎駿".into(),
                "みやざき はやお".into(),
                112
            )]
        );
        assert!(rows(br#"{"results":{"bindings":[{"item":{"value":"x"}}]}}"#).is_err());
        assert!(query("Q5", 20, 2000).contains("wdt:P31 wd:Q5;"));
        assert!(query("Q5", 20, 2000).contains("?links >= 20"));
        assert!(query("Q5", 20, 2000).contains("OFFSET 2000"));
    }
}
