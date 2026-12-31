//! Makes input from a vocabulary written for this project, the same each time: the fixed
//! sets are known by their hash. `ime_quality/generate.py`, which training still uses,
//! has to make the same.
use crate::{
    candidate::{self, normalized_reading, MAX_RECORDS},
    error::{refused, Error, Result},
    keys::{beginnings, joined, Keys, Unit},
    object, paths, table,
    value::{Map, Value},
};
use oreoreime_core::sha256;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
};

/// Changes whenever the same options would give something else.
pub const VERSION: i64 = 1;
const VOCABULARY: &str = "Tools/IMEQuality/vocabulary.tsv";
const FIXTURES: [&str; 2] = [
    "Tests/Fixtures/suggestion-positive-v1.json",
    "Tests/Fixtures/suggestion-accepted-variants-v1.json",
];
/// Of what is not the beginning of something else, in hundredths.
const SHARES: [(&str, usize); 13] = [
    ("fixture", 8),
    ("general", 8),
    ("loanword", 3),
    ("technical", 3),
    ("latin", 1),
    ("name", 6),
    ("homophone", 3),
    ("conversation", 2),
    ("compound", 14),
    ("sentence", 34),
    ("typo", 10),
    ("number", 7),
    ("symbol", 1),
];
const PREFIX_SHARE: usize = 30;
/// By the numbers of the sides: train, development and holdout.
const SPLIT_SHARES: [usize; 3] = [60, 20, 20];
/// What is taken when a category has too few.
const REST: [&str; 13] = [
    "sentence",
    "compound",
    "number",
    "typo",
    "fixture",
    "general",
    "name",
    "loanword",
    "technical",
    "homophone",
    "conversation",
    "latin",
    "symbol",
];

/// What may stand beside any word, its spellings, and which endings it goes with:
/// those of the past, the others, or all. It says nothing about a split.
const TIMES: [(&str, &[&str], Option<bool>); 6] = [
    ("きょう", &["今日", "きょう"], None),
    ("あした", &["明日", "あした"], Some(false)),
    ("きのう", &["昨日", "きのう"], Some(true)),
    ("らいしゅう", &["来週"], Some(false)),
    ("あさから", &["朝から"], None),
    ("いっしょに", &["一緒に", "いっしょに"], None),
];
/// By the forms of a verb: before ます, before て and as in a dictionary.
const ENDINGS: [&[(&str, &[&str])]; 3] = [
    &[
        ("ます", &["ます"]),
        ("ました", &["ました"]),
        ("ません", &["ません"]),
        ("ましょう", &["ましょう"]),
        ("たいです", &["たいです"]),
        ("ますか", &["ますか"]),
    ],
    &[
        ("ください", &["ください", "下さい"]),
        ("います", &["います"]),
        ("もらいました", &["もらいました", "貰いました"]),
    ],
    &[
        ("ことができます", &["ことができます", "事ができます"]),
        ("まえに", &["前に", "まえに"]),
        ("よていです", &["予定です"]),
    ],
];

fn suffixes(kind: &str) -> &'static str {
    match kind {
        "data" => "いちらん=一覧 けんすう=件数 ばんごう=番号",
        "tool" => "はんばい=販売 しゅうり=修理",
        "event" => "よてい=予定 けっか=結果 ちゅうし=中止 たんとうしゃ=担当者",
        "plain" => "について=について とは=とは のれい=の例",
        "place" => "しゅうへん=周辺 まで=まで からくる=から来る",
        "person" => "さん=さん さま=様 せんせい=先生 ぶちょう=部長",
        "food" => "せんもんてん=専門店 がすきです=が好きです",
        "thing" => "うりば=売り場 のなか=の中",
        "verb" => "のがすきです=のが好きです ことにする=ことにする",
        _ => "",
    }
}

type Accepted = Vec<String>;

struct Word {
    kind: String,
    types: Vec<String>,
    reading: String,
    surfaces: Accepted,
    forms: String,
    root: String,
}

#[derive(Clone, Default)]
struct Input {
    reading: String,
    accepted: Accepted,
    category: String,
    roots: Vec<String>,
    fixture: bool,
    pieces: Option<Vec<Unit>>,
    keys: Option<String>,
    unfinished: String,
    prefix_of: Option<String>,
    /// None for words of different sides, which must not meet.
    split: Option<usize>,
    family: String,
    id: String,
}

impl Input {
    fn new(reading: String, accepted: Accepted, category: &str, roots: &[&Word]) -> Self {
        Self {
            reading,
            accepted,
            category: category.into(),
            roots: roots.iter().map(|word| word.root.clone()).collect(),
            ..Self::default()
        }
    }

    fn side(&self) -> &'static str {
        self.split.map_or("", |split| candidate::SPLITS[split])
    }

    fn record(&self, seed: i64) -> Value {
        let content = object! {
            "reading": &self.reading,
            "typed_keys": self.keys.clone(),
            "unfinished": &self.unfinished,
            "accepted": self.accepted.clone(),
            "category": &self.category,
            "family": &self.family,
            "roots": self.roots.clone(),
            "split": self.side(),
            "prefix_of": self.prefix_of.clone(),
            "mode": Value::Null,
            "source": if self.fixture { "fixtures" } else { "vocabulary" },
            "license": "MIT",
        };
        let mut record = object! {"id": if self.id.is_empty() {
            format!("synthetic-{}", &content.digest()[..16])
        } else {
            self.id.clone()
        }};
        record.merge(&content);
        record.set("seed", seed);
        record
    }
}

/// The same for readings that differ only in how they are written.
pub fn skeleton(reading: &str) -> String {
    let plain = normalized_reading(reading);
    plain
        .chars()
        .filter(|&c| c != 'ー')
        .map(|c| match c {
            'ぁ' => 'あ',
            'ぃ' => 'い',
            'ぅ' => 'う',
            'ぇ' => 'え',
            'ぉ' => 'お',
            'ゃ' => 'や',
            'ゅ' => 'ゆ',
            'ょ' => 'よ',
            'っ' => 'つ',
            'ゎ' => 'わ',
            'ゔ' => 'ぶ',
            'づ' => 'ず',
            'ぢ' => 'じ',
            c => c,
        })
        .collect()
}

fn count(text: &str) -> usize {
    text.chars().count()
}

fn vocabulary(data: &str) -> Result<Vec<Word>> {
    let rows = table::rows(data, '\t', false).map_err(Error::Refused)?;
    let mut rows = rows.into_iter().filter(|row| !row.is_empty());
    let head = rows.next().unwrap_or_default();
    if head != ["kind", "type", "reading", "surfaces", "forms"] {
        return refused(format!("{VOCABULARY}: other columns"));
    }
    let mut words = Vec::new();
    for row in rows {
        let [kind, types, reading, surfaces, forms] = <[String; 5]>::try_from(row)
            .map_err(|_| Error::Refused(format!("{VOCABULARY}: a row with other columns")))?;
        candidate::checked(&reading, "reading")?;
        let surfaces: Accepted = surfaces.split('|').map(str::to_owned).collect();
        if normalized_reading(&reading) != reading || surfaces.iter().any(String::is_empty) {
            return refused(format!("{reading}: not a reading with its spellings"));
        }
        words.push(Word {
            root: format!("{kind}/{reading}/{}", surfaces[0]),
            kind,
            types: types.split(',').map(str::to_owned).collect(),
            reading,
            surfaces,
            forms: if forms == "-" { String::new() } else { forms },
        });
    }
    if words
        .iter()
        .map(|word| &word.root)
        .collect::<HashSet<_>>()
        .len()
        != words.len()
    {
        return refused("a word is there twice");
    }
    Ok(words)
}

/// Not a generator of random numbers: the order of those is not promised.
fn order(seed: i64, value: &str) -> String {
    sha256::hex(format!("{VERSION}|{seed}|{value}").as_bytes())
}

/// Every way to put the parts together, at most 24.
fn together(parts: &[&[String]]) -> Accepted {
    let mut found = vec![String::new()];
    for part in parts {
        found = found
            .iter()
            .flat_map(|front| part.iter().map(move |back| format!("{front}{back}")))
            .take(24)
            .collect();
    }
    found
}

fn owned(texts: &[&str]) -> Accepted {
    texts.iter().map(|text| (*text).to_owned()).collect()
}

/// Puts words that belong together on one side. It does not depend on the seed: a
/// word that was held out once stays so in every other set.
struct Splits {
    /// Readings that say something when they are inside of another, with their sides.
    long: Vec<(String, usize)>,
    family: HashMap<String, String>,
    split: HashMap<String, usize>,
}

impl Splits {
    fn new(words: &[Word], fixtures: &[Input]) -> Self {
        let bones: Vec<(String, String)> = words
            .iter()
            .map(|word| (word.root.clone(), skeleton(&word.reading)))
            .collect();
        let texts: Vec<Vec<String>> = words
            .iter()
            .zip(&bones)
            .map(|(word, (_, bone))| {
                let forms = word
                    .forms
                    .split(';')
                    .filter_map(|part| part.split_once('='));
                let forms = forms.map(|(reading, _)| skeleton(reading));
                std::iter::once(bone.clone()).chain(forms).collect()
            })
            .collect();
        let mut parent: Vec<usize> = (0..words.len()).collect();
        fn find(parent: &[usize], mut at: usize) -> usize {
            while parent[at] != at {
                at = parent[at];
            }
            at
        }
        for (one, word) in words.iter().enumerate() {
            let bone = &bones[one].1;
            let long = count(bone) >= 3;
            for (other, second) in words.iter().enumerate().filter(|(other, _)| *other != one) {
                // Also the same spelling: 公園 as a place and among homophones.
                let alike = texts[other]
                    .iter()
                    .any(|item| bone == item || long && item.contains(bone))
                    || word
                        .surfaces
                        .iter()
                        .any(|item| second.surfaces.contains(item));
                if alike {
                    let (a, b) = (find(&parent, one), find(&parent, other));
                    let (first, last) = if words[a].root <= words[b].root {
                        (a, b)
                    } else {
                        (b, a)
                    };
                    parent[last] = first;
                }
            }
        }
        let family: HashMap<String, String> = (0..words.len())
            .map(|at| {
                (
                    words[at].root.clone(),
                    words[find(&parent, at)].root.clone(),
                )
            })
            .collect();
        // The present exclusions were chosen by looking at these, so nothing about them
        // can be held out any more.
        let seen: Vec<String> = fixtures
            .iter()
            .map(|item| skeleton(&item.reading))
            .collect();
        let known: HashSet<&String> = bones
            .iter()
            .filter(|(_, bone)| count(bone) >= 3 && seen.iter().any(|item| item.contains(bone)))
            .map(|(root, _)| &family[root])
            .collect();
        let split = family
            .values()
            .map(|name| {
                (
                    name.clone(),
                    if known.contains(name) { 0 } else { side(name) },
                )
            })
            .collect();
        let mut found = Self {
            long: Vec::new(),
            family,
            split,
        };
        for (root, bone) in bones.into_iter().filter(|(_, bone)| count(bone) >= 3) {
            let side = found.one(&root);
            found.long.push((bone, side));
        }
        found
    }

    fn one(&self, root: &str) -> usize {
        self.split[&self.family[root]]
    }

    fn of<'a>(&self, mut roots: impl Iterator<Item = &'a String>) -> Option<usize> {
        let first = self.one(roots.next()?);
        roots.all(|root| self.one(root) == first).then_some(first)
    }

    /// Whether the reading contains words of another side.
    fn strangers(&self, reading: &str, split: Option<usize>) -> bool {
        let bones = skeleton(reading);
        let mut long = self.long.iter();
        long.any(|(bone, side)| Some(*side) != split && bones.contains(bone))
    }
}

/// Fewer than are wanted for training, as what the fixtures touch is added there.
fn side(reading: &str) -> usize {
    let hash = sha256::hex(format!("split|{}", skeleton(reading)).as_bytes());
    match u32::from_str_radix(&hash[..8], 16).unwrap_or(0) % 100 {
        0..30 => 0,
        30..65 => 1,
        _ => 2,
    }
}

/// The reading and the spellings of the three forms that `ENDINGS` go with.
fn forms(word: &Word) -> Result<[(String, Accepted); 3]> {
    let with = |endings: [&str; 3]| {
        endings.map(|ending| {
            let surfaces = word
                .surfaces
                .iter()
                .map(|surface| format!("{surface}{ending}"));
            (format!("{}{ending}", word.reading), surfaces.collect())
        })
    };
    match word.forms.as_str() {
        "suru" => Ok(with(["し", "して", "する"])),
        "ichidan" => Ok(with(["", "て", "る"])),
        forms => {
            let pairs: Vec<_> = forms
                .split(';')
                .filter_map(|part| part.split_once('='))
                .collect();
            let [te, dictionary] = pairs[..] else {
                return refused(format!("{}: other forms", word.reading));
            };
            let one = |(reading, surface): (&str, &str)| (reading.into(), vec![surface.into()]);
            Ok([
                (word.reading.clone(), word.surfaces.clone()),
                one(te),
                one(dictionary),
            ])
        }
    }
}

fn words_alone(words: &[Word], found: &mut Vec<Input>) {
    for word in words {
        let category = match word.kind.as_str() {
            "place" | "person" => "name",
            "verb" | "adjective" => continue,
            kind @ ("general" | "loanword" | "technical" | "latin" | "conversation" | "symbol"
            | "homophone") => kind,
            _ => continue,
        };
        let input =
            |reading: &str, surfaces| Input::new(reading.into(), surfaces, category, &[word]);
        found.push(input(&word.reading, word.surfaces.clone()));
        if category == "homophone" {
            for (reading, surfaces) in word
                .forms
                .split(';')
                .filter_map(|part| part.split_once('='))
            {
                found.push(input(
                    reading,
                    surfaces.split('|').map(str::to_owned).collect(),
                ));
            }
        }
    }
}

fn composed(words: &[Word], splits: &Splits, found: &mut Vec<Input>) -> Result<()> {
    let noun = |word: &&Word| {
        ["general", "loanword", "technical", "place", "person"].contains(&word.kind.as_str())
    };
    let nouns: Vec<&Word> = words.iter().filter(noun).collect();
    let verbs = words.iter().filter(|word| word.kind == "verb");
    let verbs = verbs
        .map(|word| Ok((word, forms(word)?)))
        .collect::<Result<Vec<_>>>()?;
    for noun in &nouns {
        let kind = noun.types[0].as_str();
        let name = ["place", "person"].contains(&noun.kind.as_str());
        for (reading, surface) in suffixes(kind).split(' ').filter_map(|s| s.split_once('=')) {
            let whole = format!("{}{reading}", noun.reading);
            let accepted = together(&[&noun.surfaces, &[surface.into()]]);
            let category = if name { "name" } else { "compound" };
            found.push(Input::new(whole, accepted, category, &[noun]));
        }
        if kind == "adjective" {
            for other in &nouns {
                if ["thing", "place", "food", "tool"].contains(&other.types[0].as_str())
                    && other.kind != "place"
                    && splits.one(&noun.root) == splits.one(&other.root)
                {
                    let whole = format!("{}{}", noun.reading, other.reading);
                    let accepted = together(&[&noun.surfaces, &other.surfaces]);
                    found.push(Input::new(whole, accepted, "compound", &[noun, other]));
                }
            }
        }
        for (verb, forms) in &verbs {
            if !verb.types.iter().any(|other| other == kind)
                || splits.one(&noun.root) != splits.one(&verb.root)
            {
                continue;
            }
            let particle = if ["place", "person"].contains(&kind) {
                "に"
            } else {
                "を"
            };
            for ((reading, surfaces), endings) in forms.iter().zip(ENDINGS) {
                for (ending, written) in endings {
                    let whole = format!("{}{particle}{reading}{ending}", noun.reading);
                    let accepted = together(&[
                        &noun.surfaces,
                        &[particle.into()],
                        surfaces,
                        &owned(written),
                    ]);
                    let roots = [*noun, *verb];
                    found.push(Input::new(
                        whole.clone(),
                        accepted.clone(),
                        "sentence",
                        &roots,
                    ));
                    let past = ["ました", "もらいました"].contains(ending);
                    for (time, times, _) in
                        TIMES.iter().filter(|(_, _, p)| p.is_none_or(|p| p == past))
                    {
                        let accepted = together(&[&owned(times), &accepted]);
                        let whole = format!("{time}{whole}");
                        found.push(Input::new(whole, accepted, "sentence", &roots));
                    }
                }
            }
        }
    }
    Ok(())
}

fn numbers(found: &mut Vec<Input>) {
    let mut add = |reading: String, surface: String| {
        found.push(Input::new(reading, vec![surface], "number", &[]));
    };
    for month in 1..13 {
        for day in (1..29).step_by(3) {
            add(format!("{month}がつ{day}にち"), format!("{month}月{day}日"));
        }
    }
    for value in 1..60 {
        add(format!("{value}ふん"), format!("{value}分"));
        add(format!("{}えん", value * 150), format!("{}円", value * 150));
        add(format!("{value}にん"), format!("{value}人"));
        let (one, other) = (value * 7, value + 3);
        add(format!("{one}+{other}="), (one + other).to_string());
        let other = value % 9 + 2;
        add(format!("{value}*{other}="), (value * other).to_string());
    }
    for hour in 0..24 {
        for minute in [0, 10, 15, 30, 45] {
            if minute == 0 {
                add(format!("{hour}じ"), format!("{hour}時"));
            } else {
                add(
                    format!("{hour}じ{minute}ふん"),
                    format!("{hour}時{minute}分"),
                );
            }
        }
    }
}

/// Slips that still give kana. What was meant is accepted; it may not be the only
/// sensible answer.
fn mistakes(whole: &Input, keys: &Keys) -> Vec<Input> {
    let pieces = whole.pieces.as_deref().unwrap_or_default();
    let mut found = Vec::new();
    for at in 0..pieces.len() {
        let (mut left_out, mut twice, mut turned) =
            (pieces.to_vec(), pieces.to_vec(), pieces.to_vec());
        left_out.remove(at);
        twice.insert(at, pieces[at].clone());
        let mut changed = vec![left_out, twice];
        if at + 1 < pieces.len() {
            turned.swap(at, at + 1);
            changed.push(turned);
        }
        for other in changed {
            let reading = joined(&other).0;
            if other.len() >= 3 && reading != whole.reading && keys.units(&reading).is_some() {
                found.push(Input {
                    reading,
                    accepted: whole.accepted.clone(),
                    category: "typo".into(),
                    roots: whole.roots.clone(),
                    ..Input::default()
                });
            }
        }
    }
    found
}

fn fixtures(files: &[(&str, Vec<u8>)], words: &[Word]) -> Result<(Vec<Input>, usize)> {
    let mut found: Vec<(String, Accepted)> = Vec::new();
    let mut held = 0;
    for (name, data) in files {
        let items = Value::parse(data).map_err(|e| Error::Refused(format!("{name}: {e}")))?;
        for item in items.items() {
            let reading = normalized_reading(candidate::text(&item["reading"], "reading")?);
            let at = found.iter().position(|(other, _)| *other == reading);
            let at = at.unwrap_or_else(|| {
                found.push((reading, Vec::new()));
                found.len() - 1
            });
            if item["category"].as_str() == Some("deferred-do-not-delete") {
                held += 1; // Nobody has decided yet, so it is no answer.
                continue;
            }
            for surface in item["accepted"].items().filter_map(Value::as_str) {
                if !found[at].1.iter().any(|other| other == surface) {
                    found[at].1.push(surface.into());
                }
            }
        }
    }
    let bones: Vec<String> = words.iter().map(|word| skeleton(&word.reading)).collect();
    let input = |(reading, accepted): (String, Accepted)| {
        let whole = skeleton(&reading);
        let inside = |bone: &str| count(bone) >= 3 && whole.contains(bone);
        let roots = words.iter().zip(&bones).filter(|(_, bone)| inside(bone));
        let roots: Vec<&Word> = roots.map(|(word, _)| word).collect();
        Input {
            fixture: true,
            ..Input::new(reading, accepted, "fixture", &roots)
        }
    };
    Ok((found.into_iter().map(input).collect(), held))
}

/// What is chosen already, and what it says about the sides.
struct Chosen<'a> {
    seed: i64,
    keys: &'a Keys,
    splits: &'a Splits,
    items: Vec<Input>,
    seen: HashSet<(String, String)>,
    sides: HashMap<(bool, String), Option<usize>>,
    dropped: BTreeMap<String, usize>,
}

impl Chosen<'_> {
    /// Adds it, unless it is there or would tell one side about another.
    fn take(&mut self, mut item: Input) -> bool {
        if item.family.is_empty() {
            item.family = match item.roots.first() {
                Some(root) => self.splits.family[root].clone(),
                None => format!("{}:{}", item.category, item.reading),
            };
        }
        let marks: Vec<(bool, String)> = std::iter::once((false, skeleton(&item.reading)))
            .chain(item.accepted.iter().map(|surface| (true, surface.clone())))
            .collect();
        let place = (item.reading.clone(), item.unfinished.clone());
        if self.seen.contains(&place) {
            *self.dropped.entry("repeated".into()).or_default() += 1;
            return false;
        }
        let other = |mark| self.sides.get(mark).is_some_and(|side| *side != item.split);
        if marks.iter().any(other) || self.splits.strangers(&item.reading, item.split) {
            *self.dropped.entry("leak".into()).or_default() += 1;
            return false;
        }
        if item.keys.is_none() {
            item.pieces = self.keys.units(&item.reading);
            item.keys = item
                .pieces
                .as_deref()
                .filter(|p| !p.is_empty())
                .map(|p| joined(p).1);
        }
        self.seen.insert(place);
        for mark in marks {
            self.sides.insert(mark, item.split);
        }
        item.id = item.record(self.seed)["id"]
            .as_str()
            .unwrap_or_default()
            .into();
        self.items.push(item);
        true
    }

    /// Each side its share, then whatever is there.
    fn fill(&mut self, pools: &mut Pools, category: &str, wanted: usize) {
        let Some(pool) = pools.get_mut(category) else {
            return;
        };
        let mut left = wanted;
        let shares = SPLIT_SHARES.iter().map(|share| wanted * share / 100);
        for (at, mut goal) in shares.chain([wanted; 3]).enumerate() {
            while goal > 0 && left > 0 {
                let Some(item) = pool[at % 3].pop() else {
                    break;
                };
                if self.take(item) {
                    (goal, left) = (goal - 1, left - 1);
                }
            }
        }
    }
}

/// By category and side; the next one to take is the last.
type Pools = HashMap<String, [Vec<Input>; 3]>;

pub struct Made {
    pub records: Vec<Value>,
    pub manifest: Value,
}

fn counts(records: &[Value], name: &str) -> Value {
    let mut found: BTreeMap<String, usize> = BTreeMap::new();
    for record in records {
        *found
            .entry(record[name].as_str().unwrap_or_default().into())
            .or_default() += 1;
    }
    found.into_iter().collect::<Map>().into()
}

pub fn generate(root: &Path, count: i64, seed: i64, prefixes: bool) -> Result<Made> {
    candidate::number(count, "count", 1, MAX_RECORDS as i64)?;
    candidate::number(seed, "seed", 0, i64::MAX)?;
    let count = count as usize;
    let read = |name: &str| paths::limited(root, &root.join(name), paths::MAX_FILE);
    let data = read(VOCABULARY)?;
    let files = FIXTURES
        .iter()
        .map(|name| Ok((*name, read(name)?)))
        .collect::<Result<Vec<_>>>()?;
    let text = std::str::from_utf8(&data);
    let words = vocabulary(text.map_err(|_| Error::Refused(format!("{VOCABULARY}: not UTF-8")))?)?;
    let (fixtures, held) = fixtures(&files, &words)?;
    let splits = Splits::new(&words, &fixtures);
    let keys = Keys::default();

    let mut every = fixtures;
    words_alone(&words, &mut every);
    composed(&words, &splits, &mut every)?;
    numbers(&mut every);
    // One reading, all of its spellings: 公園 the place and 講演 the homophone.
    let mut readings: HashMap<String, usize> = HashMap::new();
    let mut different: Vec<Input> = Vec::new();
    for mut item in every {
        if let Some(&known) = readings.get(&item.reading) {
            let accepted = &mut different[known].accepted;
            for surface in item.accepted {
                if !accepted.contains(&surface) {
                    accepted.push(surface);
                }
            }
            continue;
        }
        item.split = if item.fixture {
            Some(0)
        } else if item.roots.is_empty() {
            Some(side(&item.reading))
        } else {
            splits.of(item.roots.iter())
        };
        readings.insert(item.reading.clone(), different.len());
        different.push(item);
    }
    let mut pools = Pools::new();
    let put = |pools: &mut Pools, item: Input| match item.split {
        Some(split) => {
            pools.entry(item.category.clone()).or_default()[split].push(item);
            Ok(())
        }
        None => refused(format!("{}: of two sides", item.reading)),
    };
    for item in different {
        put(&mut pools, item)?;
    }
    for pool in pools.values_mut().flatten() {
        pool.sort_by_cached_key(|item| {
            Reverse(order(seed, &format!("{}|{}", item.category, item.reading)))
        });
    }
    let whole = if prefixes {
        count - count * PREFIX_SHARE / 100
    } else {
        count
    };
    let mut chosen = Chosen {
        seed,
        keys: &keys,
        splits: &splits,
        items: Vec::new(),
        seen: HashSet::new(),
        sides: HashMap::new(),
        dropped: BTreeMap::new(),
    };
    for (category, share) in SHARES.iter().filter(|(category, _)| *category != "typo") {
        let few = whole < SHARES.len();
        let wanted = if few { 0 } else { (whole * share / 100).max(1) };
        chosen.fill(&mut pools, category, wanted);
    }
    let sources = [
        "general",
        "loanword",
        "technical",
        "compound",
        "sentence",
        "name",
        "conversation",
    ];
    let mut slips = Vec::new();
    for item in chosen
        .items
        .iter()
        .filter(|item| sources.contains(&item.category.as_str()))
    {
        let mut found = mistakes(item, &keys);
        found.sort_by_cached_key(|slip| order(seed, &slip.reading));
        // What is a word of its own is no mistake.
        let found = found.into_iter().take(3);
        slips.extend(found.filter(|slip| !readings.contains_key(&slip.reading)));
    }
    slips.sort_by_cached_key(|slip| Reverse(order(seed, &format!("typo|{}", slip.reading))));
    for mut slip in slips {
        slip.split = splits.of(slip.roots.iter());
        put(&mut pools, slip)?;
    }
    chosen.fill(&mut pools, "typo", whole * 10 / 100);
    for category in REST {
        let wanted = whole.saturating_sub(chosen.items.len());
        chosen.fill(&mut pools, category, wanted);
    }
    if prefixes {
        let mut pool = Vec::new();
        for item in chosen.items.iter().filter(|item| item.category != "typo") {
            for (reading, typed, unfinished) in
                beginnings(item.pieces.as_deref().unwrap_or_default())
            {
                pool.push(Input {
                    reading,
                    accepted: Vec::new(),
                    pieces: None,
                    keys: Some(typed),
                    unfinished,
                    prefix_of: Some(item.id.clone()),
                    id: String::new(),
                    ..item.clone()
                });
            }
        }
        pool.sort_by_cached_key(|item| {
            let parent = item.prefix_of.as_deref().unwrap_or_default();
            let name = format!("prefix|{}|{}|{parent}", item.reading, item.unfinished);
            Reverse(order(seed, &name))
        });
        while chosen.items.len() < count {
            let Some(item) = pool.pop() else {
                break;
            };
            chosen.take(item);
        }
    }
    if chosen.items.len() < count {
        return refused(format!(
            "only {} different inputs can be made of this vocabulary, not {count}",
            chosen.items.len()
        ));
    }
    let records: Vec<Value> = chosen.items.iter().map(|item| item.record(seed)).collect();
    if let Some(found) = leaks(&records).first() {
        return refused(format!("the splits are not independent: {found}"));
    }
    let hashes = files
        .iter()
        .map(|(name, data)| ((*name).to_owned(), sha256::hex(data)));
    let manifest = object! {
        "generator": VERSION,
        "seed": seed,
        "count": count,
        "include_prefixes": prefixes,
        "vocabulary_sha256": sha256::hex(&data),
        "fixtures_sha256": hashes.collect::<Map>(),
        "license": "MIT",
        "origin": "Written for this project; no input of users, no output of other input methods, no outside corpus",
        "categories": counts(&records, "category"),
        "splits": counts(&records, "split"),
        "prefixes": records.iter().filter(|record| !record["prefix_of"].is_null()).count(),
        "unfinished": records.iter().filter(|record| record["unfinished"].as_str() != Some("")).count(),
        "without_answer": records.iter().filter(|record| record["accepted"].items().len() == 0).count(),
        "held_back_answers": held,
        "dropped": chosen.dropped.into_iter().collect::<Map>(),
        "inputs_sha256": sha256::hex(encode(&records).as_bytes()),
    };
    Ok(Made { records, manifest })
}

pub fn encode(records: &[Value]) -> String {
    records
        .iter()
        .map(|record| record.canonical() + "\n")
        .collect()
}

/// Looks at the finished set alone, without knowing how it was made.
pub fn leaks(records: &[Value]) -> Vec<String> {
    let mut found = Vec::new();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let split_of: HashMap<String, String> = records
        .iter()
        .map(|record| (text(&record["id"]), text(&record["split"])))
        .collect();
    if split_of.len() != records.len() {
        found.push("an id is there twice".into());
    }
    let mut sides: HashMap<(&str, String), String> = HashMap::new();
    let mut roots: BTreeMap<String, HashSet<String>> = BTreeMap::new();
    for record in records {
        let split = text(&record["split"]);
        let one = [
            ("reading", skeleton(&text(&record["reading"]))),
            ("family", text(&record["family"])),
        ];
        let words = record["roots"].items().map(|root| ("word", text(root)));
        let spellings = record["accepted"]
            .items()
            .map(|surface| ("spelling", text(surface)));
        for mark in one.into_iter().chain(words).chain(spellings) {
            let side = sides.entry(mark.clone()).or_insert_with(|| split.clone());
            if *side != split {
                found.push(format!("{} {} is in {side} and {split}", mark.0, mark.1));
            }
        }
        for root in record["roots"].items().filter_map(Value::as_str) {
            let reading = root.split('/').nth(1).unwrap_or_default();
            roots
                .entry(split.clone())
                .or_default()
                .insert(skeleton(reading));
        }
        if let Some(parent) = record["prefix_of"].as_str() {
            if split_of.get(parent) != Some(&split) {
                let id = text(&record["id"]);
                found.push(format!("{id}: is not beside what it is the beginning of"));
            }
        }
    }
    for (side, bones) in roots {
        let long: Vec<&String> = bones.iter().filter(|bone| count(bone) >= 3).collect();
        for record in records
            .iter()
            .filter(|record| record["split"].as_str() != Some(&side))
        {
            let reading = skeleton(&text(&record["reading"]));
            if let Some(bone) = long.iter().find(|bone| reading.contains(bone.as_str())) {
                let (id, split) = (text(&record["id"]), text(&record["split"]));
                found.push(format!("{id}: {split}, but contains {bone} of {side}"));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(count: i64, seed: i64, prefixes: bool) -> Made {
        generate(&paths::root().unwrap(), count, seed, prefixes).unwrap()
    }

    #[test]
    fn the_same_options_give_the_same_input_as_ever() {
        let found = made(1000, 42, true);
        // After a change on purpose: raise VERSION, and write this file again.
        let known = include_bytes!("../../../Tests/Fixtures/quality-inputs-smoke.manifest.json");
        assert_eq!(found.manifest, Value::parse(known).unwrap());
        assert!(leaks(&found.records).is_empty());
        for record in &found.records {
            assert!(
                record["source"].as_str() != Some("fixtures")
                    || record["split"].as_str() == Some("train")
            );
        }
        assert_ne!(made(200, 43, false).records, made(200, 42, false).records);
    }

    #[test]
    fn leaks_are_found() {
        let records = made(1000, 42, true).records;
        let held = |record: &&Value| record["split"].as_str() == Some("holdout");
        let whole = records
            .iter()
            .filter(held)
            .find(|r| r["category"].as_str() == Some("sentence") && r["prefix_of"].is_null())
            .unwrap();
        let child = records
            .iter()
            .filter(held)
            .find(|r| !r["prefix_of"].is_null())
            .unwrap();
        let mut blank = whole.clone();
        for (name, value) in [
            ("id", "x"),
            ("split", "train"),
            ("family", "new"),
            ("reading", "まったくべつ"),
        ] {
            blank.set(name, value);
        }
        blank.set("roots", Vec::<&str>::new());
        blank.set("accepted", Vec::<&str>::new());
        let with = |name: &str, value: &Value| {
            let mut one = blank.clone();
            one.set(name, value);
            let mut all = records.clone();
            all.push(one);
            !leaks(&all).is_empty()
        };
        assert!(!with("id", &"x".into()));
        for name in ["reading", "accepted", "family", "roots", "id"] {
            assert!(with(name, &whole[name]), "{name}");
        }
        let near = whole["reading"].as_str().unwrap().replace('ょ', "よ") + "ー";
        assert!(with("reading", &near.into()));
        assert!(with("prefix_of", &child["prefix_of"]) && with("prefix_of", &"gone".into()));
    }

    #[test]
    fn a_damaged_vocabulary_is_refused() {
        let head = "kind\ttype\treading\tsurfaces\tforms\n";
        let row = "general\tthing\tかばん\t鞄\t-\n";
        assert_eq!(vocabulary(&format!("{head}{row}")).unwrap().len(), 1);
        for rows in [
            row.replace("かばん", "カバン"),
            row.replace('鞄', "鞄|"),
            row.repeat(2),
        ] {
            assert!(vocabulary(&format!("{head}{rows}")).is_err());
        }
        assert!(vocabulary(row).is_err());
        let root = paths::root().unwrap();
        assert!(generate(&root, 0, 1, false).is_err() && generate(&root, 10, -1, false).is_err());
        // A vocabulary that gives too little.
        let small = std::env::temp_dir().join(format!("ime-quality-words-{}", std::process::id()));
        for name in [VOCABULARY, FIXTURES[0], FIXTURES[1], paths::LEDGER] {
            let place = small.join(name);
            std::fs::create_dir_all(place.parent().unwrap()).unwrap();
            std::fs::copy(root.join(name), place).unwrap();
        }
        std::fs::write(small.join(VOCABULARY), format!("{head}{row}")).unwrap();
        let few = generate(&small, 2000, 42, false).err().unwrap().to_string();
        assert!(few.starts_with("only "));
        std::fs::remove_dir_all(&small).unwrap();
    }
}
