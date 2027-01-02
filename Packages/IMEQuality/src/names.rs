//! Proper nouns against the engine and its dictionary (#167, docs/proper-nouns.md):
//! the names of a development set, and the towns of Japan Post's utf_ken_all.
use crate::{
    dataset::ledger::Ledger,
    error::{refused, Error, Result},
    lexicon::{is_kana, Lexicon, Piece},
    object, paths,
    probe::{Answers, Typed},
    sentences::{having, is_kanji, spellings, surfaces, Seen, Variant},
    store::fault,
    today,
    value::Value,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::{Path, PathBuf},
};

/// The kinds of a wrong first candidate, in the order in which they are reported.
pub const KINDS: [&str; 8] = [
    "no-answer",
    "other-kanji",
    "split",
    "kana-left",
    "kanji-for-kana",
    "kana-spelling",
    "letters",
    "other",
];

/// One item of the category `name` of a set.
#[derive(Clone, Debug, PartialEq)]
pub struct Name {
    pub id: String,
    pub source: String,
    pub reading: String,
    pub surface: String,
    /// person, work, facility, organisation or place in the Wikidata sets; empty in
    /// the others.
    pub kind: String,
}

/// The items of the category `name`. The caller has asked `paths` whether the file may
/// be read.
pub fn read(bytes: &[u8], name: &str) -> Result<Vec<Name>> {
    let value = Value::parse(bytes).map_err(|e| Error::Refused(format!("{name}: {e}")))?;
    let rows = value
        .as_list()
        .ok_or_else(|| Error::Refused(format!("{name}: not a list")))?;
    let text = |row: &Value, field: &str| row[field].as_str().unwrap_or_default().to_owned();
    let names: Vec<Name> = rows
        .iter()
        .filter(|row| row["category"].as_str() == Some("name"))
        .map(|row| Name {
            id: text(row, "id"),
            source: text(row, "source"),
            reading: text(row, "reading"),
            surface: text(row, "surface"),
            kind: text(row, "kind"),
        })
        .collect();
    if names
        .iter()
        .any(|n| n.reading.is_empty() || n.surface.is_empty())
    {
        return refused(format!("{name}: a name without reading or surface"));
    }
    if names.is_empty() {
        return refused(format!("{name}: no item of the category name"));
    }
    Ok(names)
}

/// What conversion shows for each reading, typed at once, as `sentences` asks it.
pub fn ask(names: &[Name], probe: &mut dyn Answers) -> Result<Vec<Seen>> {
    let mut shown = Vec::new();
    for (number, name) in names.iter().enumerate() {
        let typed = Typed::Reading(&name.reading);
        let answer = probe.ask(&format!("n{number}"), typed, &["conversion"], 100)?;
        let mut lists = answer["observations"].items();
        let presented = |o: &&Value| o["stage"].as_str() == Some("presented") && fault(o).is_none();
        shown.push(lists.find(presented).and_then(surfaces));
    }
    Ok(shown)
}

/// JMnedict's names, JMdict's terms and the names of the Wikidata list (grouped by
/// their kind, as `wikidata-person`) stand alone; the other sources are sentences, of
/// which no part is marked as the name.
pub fn group(source: &str) -> &str {
    match source {
        "jmnedict" => "jmnedict",
        "jmdict" => "jmdict",
        _ if source.starts_with("wikidata-") => source,
        _ => "sentences",
    }
}

/// Characters copied as they were typed, one piece each, make one piece together.
fn joined(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut found: Vec<Piece> = Vec::new();
    for piece in pieces {
        match found.last_mut() {
            Some(last) if !last.known && !piece.known => {
                last.reading += &piece.reading;
                last.surface += &piece.surface;
                last.end = piece.end;
            }
            _ => found.push(piece),
        }
    }
    found
}

/// The parts in which two spellings of one reading differ, between the places of the
/// reading where both are cut into words: each with whether one side cuts it further.
/// None when the dictionary and the reading cannot cover one of them.
fn parts(
    reading: &str,
    wanted: &str,
    first: &str,
    lexicon: &Lexicon,
) -> Result<Option<Vec<(String, String, bool)>>> {
    let (Some(ours), Some(theirs)) = (
        lexicon.align(reading, wanted)?,
        lexicon.align(reading, first)?,
    ) else {
        return Ok(None);
    };
    let (ours, theirs) = (joined(ours), joined(theirs));
    let ends = |pieces: &[Piece]| -> BTreeSet<usize> { pieces.iter().map(|p| p.end).collect() };
    let cuts: Vec<usize> = ends(&ours).intersection(&ends(&theirs)).copied().collect();
    let mut found = Vec::new();
    let mut low = 0;
    for high in cuts {
        let within = |pieces: &[Piece]| -> (String, usize) {
            let inside: Vec<&Piece> = pieces
                .iter()
                .filter(|p| low <= p.start && p.end <= high)
                .collect();
            (
                inside.iter().map(|p| p.surface.as_str()).collect(),
                inside.len(),
            )
        };
        let ((a, a_pieces), (b, b_pieces)) = (within(&ours), within(&theirs));
        if a != b {
            found.push((a, b, a_pieces > 1 || b_pieces > 1));
        }
        low = high;
    }
    Ok(Some(found))
}

/// The one part in which two texts differ, without what they begin and end with alike.
fn middle(wanted: &str, first: &str) -> (String, String) {
    let (w, f): (Vec<char>, Vec<char>) = (wanted.chars().collect(), first.chars().collect());
    let front = w.iter().zip(&f).take_while(|(a, b)| a == b).count();
    let most = w.len().min(f.len()) - front;
    let back = w
        .iter()
        .rev()
        .zip(f.iter().rev())
        .take(most)
        .take_while(|(a, b)| a == b)
        .count();
    let part = |text: &[char]| -> String { text[front..text.len() - back].iter().collect() };
    (part(&w), part(&f))
}

/// What kind of difference one part is.
fn kind_of(ours: &str, theirs: &str, cut_otherwise: Option<bool>) -> &'static str {
    let kanji = |text: &str| text.chars().any(is_kanji);
    let letters = |text: &str| !text.is_empty() && !kanji(text) && !is_kana(text);
    if ours.is_empty() || theirs.is_empty() {
        return "other";
    }
    if letters(ours) || letters(theirs) {
        return "letters";
    }
    match (is_kana(ours), is_kana(theirs), cut_otherwise) {
        (true, true, _) => "kana-spelling",
        (false, true, _) => "kana-left",
        (true, false, _) => "kanji-for-kana",
        (false, false, Some(false)) => "other-kanji",
        (false, false, Some(true)) => "split",
        (false, false, None) => "other",
    }
}

/// Why the first candidate is not the spelling wanted; one kind for each part in which
/// they differ, each kind once. Both spellings are cut into words of the dictionary
/// (and characters as typed), and compared between the places of the reading where
/// both are cut:
///
/// - `other-kanji`: kanji on both sides, one word on each: a word of the same reading,
///   as 祥平 for 翔平
/// - `split`: kanji on both sides, cut into words at other places
/// - `kana-left`: kana where kanji is wanted
/// - `kanji-for-kana`: kanji where kana is wanted
/// - `kana-spelling`: kana on both sides, such as katakana and hiragana
/// - `letters`: Latin letters, digits or signs on one side
/// - `other`: nothing in common to cut at; when the dictionary cannot cover one side,
///   the one differing part is taken by its characters alone
pub fn kinds(
    reading: &str,
    wanted: &str,
    first: &str,
    lexicon: &Lexicon,
) -> Result<Vec<&'static str>> {
    let found: Vec<&'static str> = match parts(reading, wanted, first, lexicon)? {
        Some(parts) => parts
            .iter()
            .map(|(a, b, cut)| kind_of(a, b, Some(*cut)))
            .collect(),
        None => {
            let (a, b) = middle(wanted, first);
            vec![kind_of(&a, &b, None)]
        }
    };
    Ok(KINDS
        .into_iter()
        .filter(|kind| found.contains(kind))
        .collect())
}

/// Where a wrong first candidate comes from, one cause for each name, the first that
/// holds in the order in which they are reported.
pub const CAUSES: [&str; 5] = [
    "no-answer",
    "unreachable",
    "whole-word",
    "partly-right",
    "all-wrong",
];

/// Why the first candidate is not the spelling wanted, as one cause:
///
/// - `no-answer`: nothing was shown
/// - `unreachable`: the words of the dictionary (and kana as typed) cannot make the
///   spelling wanted for this reading; the engine cannot find it by joining words
/// - `whole-word`: the first candidate is one entry of the dictionary for the whole
///   reading, as 講師 for 孔子: a word of the same reading wins over joining
/// - `partly-right`: the first candidate begins or ends as the spelling wanted, as
///   青木拓也 for 青木拓矢
/// - `all-wrong`: none of these
pub fn cause(
    reading: &str,
    wanted: &str,
    first: Option<&str>,
    lexicon: &Lexicon,
) -> Result<&'static str> {
    let Some(first) = first else {
        return Ok("no-answer");
    };
    if lexicon.align(reading, wanted)?.is_none() {
        return Ok("unreachable");
    }
    if lexicon.words(reading)?.contains_key(first) {
        return Ok("whole-word");
    }
    let (ours, theirs) = middle(wanted, first);
    let kept = wanted.chars().count() - ours.chars().count();
    if kept > 0 && !theirs.is_empty() {
        return Ok("partly-right");
    }
    Ok("all-wrong")
}

/// The lengths of readings, in characters, in the groups in which they are reported;
/// fixed before the first measurement with them (#167).
pub const LENGTHS: [(&str, usize, usize); 5] = [
    ("1-4", 1, 4),
    ("5-6", 5, 6),
    ("7-8", 7, 8),
    ("9-10", 9, 10),
    ("11+", 11, usize::MAX),
];

fn length_of(reading: &str) -> &'static str {
    let count = reading.chars().count();
    LENGTHS
        .iter()
        .find(|(_, low, high)| (*low..=*high).contains(&count))
        .map_or("1-4", |(name, ..)| name)
}

/// Top1 and Recall@8 with the approved variants, with Wilson's 95% intervals.
#[derive(Default)]
struct Share {
    total: usize,
    top1: usize,
    eight: usize,
}

impl Share {
    fn add(&mut self, rank: Option<usize>) {
        self.total += 1;
        self.top1 += usize::from(rank == Some(1));
        self.eight += usize::from(rank.is_some_and(|r| r <= 8));
    }

    fn value(&self) -> Value {
        let interval = |part: usize| -> Value {
            match crate::stats::wilson(part, self.total) {
                Some((low, high)) => vec![Value::from(low), Value::from(high)].into(),
                None => Value::Null,
            }
        };
        object! {
            "total": self.total,
            "top1": self.top1,
            "recall@8": self.eight,
            "top1Interval": interval(self.top1),
            "recall@8Interval": interval(self.eight),
        }
    }
}

/// Top1 and Recall@8, exact and with the approved variants of the spelling, in each
/// group; whether each name that stands alone is one entry of the dictionary; and why
/// the first candidate is wrong, by approved variants. The names that stand alone are
/// also counted by their kind, by the length of their reading and by whether they are
/// one entry, with Wilson's intervals (`breakdown`).
pub fn score(names: &[Name], shown: &[Seen], rows: &[Variant], lexicon: &Lexicon) -> Result<Value> {
    let approved = having(rows, &["approved"]);
    let mut groups: BTreeMap<&str, Tally> = BTreeMap::new();
    let mut shares: BTreeMap<String, Share> = BTreeMap::new();
    let mut items = Vec::new();
    for (name, seen) in names.iter().zip(shown) {
        let alone = group(&name.source) != "sentences";
        let single = if alone {
            Some(lexicon.words(&name.reading)?.contains_key(&name.surface))
        } else {
            None
        };
        let right: HashSet<String> = spellings(&name.surface, &approved);
        let list = seen.as_deref().unwrap_or_default();
        let exact = list
            .iter()
            .position(|w| *w == name.surface)
            .map(|at| at + 1);
        let rank = list.iter().position(|w| right.contains(w)).map(|at| at + 1);
        let first = list.first();
        let why = match (rank, first) {
            (Some(1), _) => vec![],
            (_, None) => vec!["no-answer"],
            (_, Some(first)) => kinds(&name.reading, &name.surface, first, lexicon)?,
        };
        let because = match rank {
            Some(1) => None,
            _ => Some(cause(
                &name.reading,
                &name.surface,
                first.map(String::as_str),
                lexicon,
            )?),
        };
        for place in ["all", group(&name.source)] {
            groups
                .entry(place)
                .or_default()
                .add(single, exact, rank, &why, because);
        }
        let kind = if name.kind.is_empty() {
            group(&name.source).to_owned()
        } else {
            name.kind.clone()
        };
        if let Some(one) = single {
            let entry = if one { "one" } else { "joined" };
            for place in [
                "all".to_owned(),
                format!("kind:{kind}"),
                format!("length:{}", length_of(&name.reading)),
                format!("entry:{entry}"),
                format!("kind:{kind}/entry:{entry}"),
                format!("entry:{entry}/length:{}", length_of(&name.reading)),
            ] {
                shares.entry(place).or_default().add(rank);
            }
        }
        items.push(object! {
            "id": name.id.as_str(),
            "source": name.source.as_str(),
            "reading": name.reading.as_str(),
            "surface": name.surface.as_str(),
            "single": single,
            "rank": rank,
            "first": first.map(String::as_str),
            "kind": kind.as_str(),
            "kinds": why.into_iter().map(Value::from).collect::<Vec<_>>(),
            "cause": because,
        });
    }
    let mut found = Value::map();
    found.set("names", names.len());
    found.set(
        "failed",
        shown
            .iter()
            .take(names.len())
            .filter(|s| s.is_none())
            .count(),
    );
    let mut counted = Value::map();
    for (name, tally) in &groups {
        counted.set(name, tally.value());
    }
    found.set("groups", counted);
    let mut broken = Value::map();
    for (name, share) in &shares {
        broken.set(name, share.value());
    }
    found.set("breakdown", broken);
    found.set("items", items);
    Ok(found)
}

#[derive(Default)]
struct Tally {
    total: usize,
    /// Of the names that stand alone.
    alone: usize,
    single: usize,
    exact: [usize; 2],
    approved: [usize; 2],
    /// One entry, and right at the top; and within the first eight.
    single_right: [usize; 2],
    /// Right at the top though not one entry: made by joining words.
    joined: usize,
    /// Not one entry, and within the first eight.
    joined_eight: usize,
    /// Not one entry, and the first candidate wrong.
    joined_wrong: usize,
    wrong: usize,
    kinds: BTreeMap<&'static str, usize>,
    causes: BTreeMap<&'static str, usize>,
}

impl Tally {
    fn add(
        &mut self,
        single: Option<bool>,
        exact: Option<usize>,
        rank: Option<usize>,
        why: &[&'static str],
        because: Option<&'static str>,
    ) {
        self.total += 1;
        self.alone += usize::from(single.is_some());
        self.single += usize::from(single == Some(true));
        for (counts, rank) in [(&mut self.exact, exact), (&mut self.approved, rank)] {
            counts[0] += usize::from(rank == Some(1));
            counts[1] += usize::from(rank.is_some_and(|r| r <= 8));
        }
        let eight = rank.is_some_and(|r| r <= 8);
        self.single_right[0] += usize::from(single == Some(true) && rank == Some(1));
        self.single_right[1] += usize::from(single == Some(true) && eight);
        self.joined += usize::from(single == Some(false) && rank == Some(1));
        self.joined_eight += usize::from(single == Some(false) && eight);
        self.joined_wrong += usize::from(single == Some(false) && rank != Some(1));
        self.wrong += usize::from(rank != Some(1));
        for kind in why {
            *self.kinds.entry(kind).or_default() += 1;
        }
        if let Some(cause) = because {
            *self.causes.entry(cause).or_default() += 1;
        }
    }

    fn value(&self) -> Value {
        let mut kinds = Value::map();
        for kind in KINDS {
            kinds.set(kind, self.kinds.get(kind).copied().unwrap_or_default());
        }
        let mut causes = Value::map();
        for cause in CAUSES {
            causes.set(cause, self.causes.get(cause).copied().unwrap_or_default());
        }
        object! {
            "total": self.total,
            "alone": self.alone,
            "single": self.single,
            "exact": object! {"top1": self.exact[0], "recall@8": self.exact[1]},
            "approved": object! {"top1": self.approved[0], "recall@8": self.approved[1]},
            "singleRight": object! {"top1": self.single_right[0], "recall@8": self.single_right[1]},
            "joinedRight": self.joined,
            "joinedRecall@8": self.joined_eight,
            "joinedWrong": self.joined_wrong,
            "wrong": self.wrong,
            "kinds": kinds,
            "causes": causes,
        }
    }
}

fn count(value: &Value) -> String {
    value.as_int().unwrap_or_default().to_string()
}

pub fn describe(result: &Value, show: usize) -> String {
    let mut lines = vec![format!(
        "{} names; {} could not be asked",
        count(&result["names"]),
        count(&result["failed"])
    )];
    for (name, tally) in result["groups"].pairs() {
        let kinds = KINDS
            .iter()
            .map(|kind| format!("{kind} {}", count(&tally["kinds"][*kind])))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!(
            "{name:10} {:>4} names; exact top1 {:>4} recall@8 {:>4}; approved top1 {:>4} recall@8 {:>4}",
            count(&tally["total"]),
            count(&tally["exact"]["top1"]),
            count(&tally["exact"]["recall@8"]),
            count(&tally["approved"]["top1"]),
            count(&tally["approved"]["recall@8"]),
        ));
        if tally["alone"].as_int().unwrap_or_default() > 0 {
            lines.push(format!(
                "{:10} {:>4} stand alone, {:>4} one entry (top1 {:>4}, recall@8 {:>4}); not one entry: top1 {:>4}, recall@8 {:>4}, wrong {:>4}",
                "",
                count(&tally["alone"]),
                count(&tally["single"]),
                count(&tally["singleRight"]["top1"]),
                count(&tally["singleRight"]["recall@8"]),
                count(&tally["joinedRight"]),
                count(&tally["joinedRecall@8"]),
                count(&tally["joinedWrong"]),
            ));
        }
        lines.push(format!(
            "{:10} {:>4} wrong first, with {kinds}",
            "",
            count(&tally["wrong"])
        ));
        let causes = CAUSES
            .iter()
            .map(|cause| format!("{cause} {}", count(&tally["causes"][*cause])))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!("{:10} causes: {causes}", ""));
    }
    let percent = |ends: &Value| match (
        ends.as_list()
            .and_then(|l| l.first())
            .and_then(Value::as_f64),
        ends.as_list()
            .and_then(|l| l.get(1))
            .and_then(Value::as_f64),
    ) {
        (Some(low), Some(high)) => format!("{:.1}-{:.1}%", low * 100.0, high * 100.0),
        _ => "-".into(),
    };
    for (name, share) in result["breakdown"].pairs() {
        lines.push(format!(
            "  {name:32} {:>5} names; top1 {:>5} ({}), recall@8 {:>5} ({})",
            count(&share["total"]),
            count(&share["top1"]),
            percent(&share["top1Interval"]),
            count(&share["recall@8"]),
            percent(&share["recall@8Interval"]),
        ));
    }
    for kind in KINDS {
        let has = |item: &&Value| item["kinds"].items().any(|k| k.as_str() == Some(kind));
        for item in result["items"].items().filter(has).take(show) {
            let text = |field: &str| item[field].as_str().unwrap_or("-").to_owned();
            let rank = item["rank"].as_int().map_or("-".into(), |r| r.to_string());
            let single = item["single"]
                .as_bool()
                .map_or("-", |one| if one { "yes" } else { "no" });
            lines.push(format!(
                "  {kind:15} {} {}  wanted {}  first {}  rank {rank}  one entry {single}",
                text("source"),
                text("reading"),
                text("surface"),
                text("first"),
            ));
        }
    }
    lines.join("\n")
}

// Towns ----------------------------------------------------------------------

/// The fields of one line of CSV; a field may be quoted.
fn fields(line: &str) -> Vec<String> {
    let mut found = vec![String::new()];
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => found.push(String::new()),
            _ => found.last_mut().expect("one field at least").push(c),
        }
    }
    found
}

fn hiragana(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'ァ'..='ヶ' => char::from_u32(u32::from(c) - 0x60).unwrap_or(c),
            _ => c,
        })
        .collect()
}

/// The (reading, town) pairs of utf_ken_all.csv, each once. Notes about the area in
/// brackets are dropped; notes that are not names (「以下に掲載がない場合」, a whole
/// village), lists and towns whose reading has digits or other signs are left out.
pub fn towns(text: &str) -> Result<BTreeSet<(String, String)>> {
    let mut pairs = BTreeSet::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let row = fields(line);
        let [_, _, _, _, _, reading, _, city, town, ..] = &row[..] else {
            return refused(format!("not a row of utf_ken_all.csv: {line}"));
        };
        let whole = town.strip_suffix("一円").filter(|rest| !rest.is_empty());
        if town.contains("場合") || whole.is_some_and(|rest| city.ends_with(rest)) {
            continue;
        }
        let town = town.split('（').next().unwrap_or_default();
        let reading = hiragana(reading.split('（').next().unwrap_or_default());
        let plain = |c: char| matches!(c, 'ぁ'..='ゖ' | 'ー');
        let listed = town.contains(['、', '〜']) || town.chars().any(|c| c.is_numeric());
        if town.is_empty() || listed || reading.is_empty() || !reading.chars().all(plain) {
            continue;
        }
        pairs.insert((reading, town.to_owned()));
    }
    Ok(pairs)
}

/// How many pairs are not one entry of the dictionary, and of those how many have the
/// spelling under another reading, or are made of two or more of its words alone.
pub fn count_towns(pairs: &BTreeSet<(String, String)>, lexicon: &Lexicon) -> Result<Value> {
    let mut missing: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    let mut single = 0;
    for (reading, town) in pairs {
        if lexicon.words(reading)?.contains_key(town) {
            single += 1;
            continue;
        }
        let class = if !lexicon.readings(town)?.is_empty() {
            "other-reading"
        } else {
            match lexicon.align(reading, town)? {
                Some(pieces) if pieces.iter().all(|p| p.known) && pieces.len() == 2 => "two-words",
                Some(pieces) if pieces.iter().all(|p| p.known) => "more-words",
                _ => "not-words",
            }
        };
        missing.entry(class).or_default().push((reading, town));
    }
    let mut classes = Value::map();
    for class in ["other-reading", "two-words", "more-words", "not-words"] {
        let found = missing.get(class).map(Vec::as_slice).unwrap_or_default();
        // Spread over the sorted list, so that not only あ comes.
        let step = (found.len() / 10).max(1);
        let some: Vec<Value> = found
            .iter()
            .step_by(step)
            .take(10)
            .map(|(reading, town)| Value::from(format!("{reading} {town}")))
            .collect();
        classes.set(class, object! {"count": found.len(), "examples": some});
    }
    let total = pairs.len();
    Ok(object! {
        "pairs": total,
        "single": single,
        "missing": total - single,
        "classes": classes,
    })
}

pub fn describe_towns(result: &Value) -> String {
    let mut lines = vec![format!(
        "{} (reading, town) pairs: {} one entry of the dictionary, {} not",
        count(&result["pairs"]),
        count(&result["single"]),
        count(&result["missing"])
    )];
    for (class, found) in result["classes"].pairs() {
        let some: Vec<&str> = found["examples"]
            .items()
            .filter_map(Value::as_str)
            .collect();
        lines.push(format!(
            "  {class:13} {:>6}  {}",
            count(&found["count"]),
            some.join(", ")
        ));
    }
    lines.join("\n")
}

/// Opens a set that the ledger keeps as a release holdout: notes the use first, at this
/// commit and for `purpose`, and gives where it is. Another engine may measure it
/// again for the same purpose at the same commit; once it is finished, never.
pub fn open_release(root: &Path, given: &Path, purpose: &str) -> Result<PathBuf> {
    let place = paths::compared(given)?;
    let sha256 = crate::hash::file(&place).map_err(crate::error::about(&place))?;
    let mut ledger = Ledger::read(root)?;
    match ledger.sets.get(&sha256) {
        Some(set) if set.role == "release" => {}
        _ => {
            return refused(format!(
                "{}: --release is for a release holdout of dataset-uses.json",
                place.display()
            ))
        }
    }
    ledger.open(
        &sha256,
        &today::commit(root)?,
        purpose,
        "ime-quality-rs proper-nouns",
    )?;
    ledger.write(root)?;
    Ok(place)
}

/// Resamples of the paired difference, and its seed (docs/proper-nouns.md).
pub const RESAMPLES: usize = 1999;
pub const SEED: u64 = 167;

/// Whether each name of an output of `proper-nouns` is first, and in the first eight,
/// by its id, with its kind.
fn ranks(output: &Value) -> Result<BTreeMap<String, (String, bool, bool)>> {
    let Some(items) = output["items"].as_list() else {
        return refused("an output of proper-nouns has items");
    };
    let mut found = BTreeMap::new();
    for item in items {
        let (Some(id), Some(kind)) = (item["id"].as_str(), item["kind"].as_str()) else {
            return refused("an item without id or kind");
        };
        let rank = item["rank"].as_int();
        let at = (rank == Some(1), rank.is_some_and(|r| (1..=8).contains(&r)));
        found.insert(id.to_owned(), (kind.to_owned(), at.0, at.1));
    }
    Ok(found)
}

fn share(part: usize, whole: usize) -> Value {
    let ends = crate::stats::wilson(part, whole);
    object! {
        "count": part,
        "rate": if whole == 0 { 0.0 } else { part as f64 / whole as f64 },
        "wilson": ends.map_or(Value::Null, |(low, high)| Value::List(vec![low.into(), high.into()])),
    }
}

/// Two outputs of `proper-nouns` on the same set: top1 and recall@8 of each, with
/// Wilson's intervals, and the paired difference of top1 (candidate less reference)
/// with its bootstrap interval, overall and by kind.
pub fn compare(reference: &Value, candidate: &Value) -> Result<Value> {
    if reference["sha256"].as_str() != candidate["sha256"].as_str() {
        return refused("the two outputs are not of the same set");
    }
    let (before, after) = (ranks(reference)?, ranks(candidate)?);
    if before.len() != after.len() || before.keys().any(|id| !after.contains_key(id)) {
        return refused("the two outputs do not have the same names");
    }
    let mut kinds: Vec<String> = before.values().map(|(k, _, _)| k.clone()).collect();
    kinds.sort();
    kinds.dedup();
    let mut groups = vec![("all".to_owned(), None)];
    groups.extend(kinds.into_iter().map(|k| (k.clone(), Some(k))));
    let mut result = object! {
        "set": reference["set"].clone(),
        "sha256": reference["sha256"].clone(),
        "reference": reference["engine"]["engine"].clone(),
        "candidate": candidate["engine"]["engine"].clone(),
        "resamples": RESAMPLES,
        "seed": SEED as i64,
    };
    let mut by = Value::map();
    for (name, kind) in groups {
        let ids: Vec<&String> = before
            .iter()
            .filter(|(_, (k, _, _))| kind.as_ref().is_none_or(|wanted| k == wanted))
            .map(|(id, _)| id)
            .collect();
        let whole = ids.len();
        let count = |side: &BTreeMap<String, (String, bool, bool)>, eight: bool| {
            ids.iter()
                .filter(|id| {
                    let (_, first, within) = &side[id.as_str()];
                    if eight {
                        *within
                    } else {
                        *first
                    }
                })
                .count()
        };
        let rows: Vec<(&str, i64, i64)> = ids
            .iter()
            .map(|id| {
                let diff = i64::from(after[id.as_str()].1) - i64::from(before[id.as_str()].1);
                (id.as_str(), diff, 1)
            })
            .collect();
        let difference: i64 = rows.iter().map(|r| r.1).sum();
        let ends = crate::stats::bootstrap(&rows, SEED, RESAMPLES, 0.95);
        by.set(
            &name,
            object! {
                "names": whole,
                "reference": object! {"top1": share(count(&before, false), whole), "recall@8": share(count(&before, true), whole)},
                "candidate": object! {"top1": share(count(&after, false), whole), "recall@8": share(count(&after, true), whole)},
                "better": rows.iter().filter(|r| r.1 > 0).count(),
                "worse": rows.iter().filter(|r| r.1 < 0).count(),
                "difference": difference,
                "interval": ends.map_or(Value::Null, |(low, high)| Value::List(vec![low.into(), high.into()])),
                "increased": ends.is_some_and(|(low, _)| difference > 0 && low > 0.0),
            },
        );
    }
    result.set("groups", by);
    Ok(result)
}

pub fn describe_comparison(result: &Value) -> String {
    let mut lines = vec![format!(
        "{}: reference -> candidate, top1 (recall@8); paired difference of top1 and its 95% interval",
        result["set"].as_str().unwrap_or("-")
    )];
    for (name, group) in result["groups"].pairs() {
        let number = |v: &Value| v.as_int().unwrap_or_default();
        let interval = match group["interval"].as_list() {
            Some([low, high]) => format!(
                "{:+.4}..{:+.4}",
                low.as_f64().unwrap_or_default(),
                high.as_f64().unwrap_or_default()
            ),
            _ => "-".into(),
        };
        lines.push(format!(
            "  {name:13} {:>5} names  {} -> {} ({} -> {})  {:+} (better {}, worse {})  {interval}{}",
            number(&group["names"]),
            number(&group["reference"]["top1"]["count"]),
            number(&group["candidate"]["top1"]["count"]),
            number(&group["reference"]["recall@8"]["count"]),
            number(&group["candidate"]["recall@8"]["count"]),
            number(&group["difference"]),
            number(&group["better"]),
            number(&group["worse"]),
            if group["increased"].as_bool() == Some(true) { "  increased" } else { "" },
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_outputs_are_compared_name_by_name() {
        let output = |ranks: &[Option<i64>]| {
            let items: Vec<Value> = ranks
                .iter()
                .enumerate()
                .map(|(n, rank)| {
                    let kind = if n < 3 { "person" } else { "place" };
                    object! {"id": format!("q{n}"), "kind": kind, "rank": rank.map_or(Value::Null, Value::from)}
                })
                .collect();
            object! {"set": "x.json", "sha256": "s", "items": Value::List(items)}
        };
        let before = output(&[Some(2), None, Some(1), Some(1), Some(9)]);
        let after = output(&[Some(1), Some(1), Some(1), Some(3), Some(8)]);
        let found = compare(&before, &after).unwrap();
        let all = &found["groups"]["all"];
        assert_eq!(all["reference"]["top1"]["count"].as_int(), Some(2));
        assert_eq!(all["candidate"]["top1"]["count"].as_int(), Some(3));
        assert_eq!(all["candidate"]["recall@8"]["count"].as_int(), Some(5));
        assert_eq!(all["difference"].as_int(), Some(1));
        assert_eq!(
            (all["better"].as_int(), all["worse"].as_int()),
            (Some(2), Some(1))
        );
        assert_eq!(found["groups"]["person"]["difference"].as_int(), Some(2));
        assert!(compare(&before, &output(&[Some(1)])).is_err());
    }
    use crate::lexicon::tests::of;

    fn lexicon() -> Lexicon {
        of(&[
            ("おおたに", "大谷", 5.0, 0.0),
            ("しょうへい", "翔平", 9.0, 0.0),
            ("しょうへい", "祥平", 8.0, 0.0),
            ("しょう", "翔", 9.0, 0.0),
            ("へい", "平", 9.0, 0.0),
            ("しょう", "昇", 5.0, 0.0),
            ("だぼ", "ダボ", 5.0, 0.0),
            ("だ", "駄", 5.0, 0.0),
            ("ぼ", "簿", 5.0, 0.0),
            ("かすが", "春日", 5.0, 0.0),
            ("ちょう", "町", 5.0, 0.0),
            ("かすがい", "春日井", 5.0, 0.0),
            ("おおて", "大手", 5.0, 0.0),
            ("おおてまち", "大手町", 5.0, 0.0),
            ("ご", "五", 5.0, 0.0),
            ("こ", "個", 5.0, 0.0),
        ])
    }

    #[test]
    fn a_wrong_first_candidate_is_told_by_what_differs() {
        let words = lexicon();
        let kinds = |wanted: &str, first: &str, reading: &str| {
            super::kinds(reading, wanted, first, &words).unwrap()
        };
        let kind =
            |wanted: &str, first: &str, reading: &str| kinds(wanted, first, reading).join(" ");
        let name = "おおたにしょうへい";
        assert_eq!(kind("大谷翔平", "大谷祥平", name), "other-kanji");
        assert_eq!(kind("大谷翔平", "大谷昇平", name), "split");
        assert_eq!(kind("大谷翔平", "大谷しょうへい", name), "kana-left");
        assert_eq!(kind("ダボ", "駄簿", "だぼ"), "kanji-for-kana");
        assert_eq!(kind("ダボ", "だぼ", "だぼ"), "kana-spelling");
        assert_eq!(kind("大谷翔平", "大谷将平", name), "other");
        assert_eq!(kind("五個", "5個", "ごこ"), "letters");
        assert_eq!(
            kinds("大谷翔平", "おおたに祥平", name),
            ["other-kanji", "kana-left"]
        );
    }

    #[test]
    fn names_are_scored_in_their_groups() {
        let names: Vec<Name> = [
            ("jmnedict", "おおたにしょうへい", "大谷翔平"),
            ("jmnedict", "しょうへい", "翔平"),
            ("jmdict", "だぼ", "ダボ"),
            ("rohan", "かすがちょう", "春日町"),
            ("jmnedict", "かすがちょう", "春日町"),
        ]
        .iter()
        .enumerate()
        .map(|(at, (source, reading, surface))| Name {
            id: at.to_string(),
            source: (*source).into(),
            reading: (*reading).into(),
            surface: (*surface).into(),
            kind: String::new(),
        })
        .collect();
        let list = |words: &[&str]| Some(words.iter().map(|w| (*w).to_owned()).collect());
        let shown = vec![
            list(&["大谷祥平", "大谷翔平"]),
            list(&["祥平", "翔平"]),
            None,
            list(&["春日町"]),
            list(&["春日町"]),
        ];
        let found = score(&names, &shown, &[], &lexicon()).unwrap();
        let all = &found["groups"]["all"];
        assert_eq!(found["failed"].as_int(), Some(1));
        assert_eq!(all["total"].as_int(), Some(5));
        assert_eq!(all["alone"].as_int(), Some(4));
        assert_eq!(all["wrong"].as_int(), Some(3));
        assert_eq!(all["single"].as_int(), Some(2));
        assert_eq!(all["exact"]["top1"].as_int(), Some(2));
        assert_eq!(all["exact"]["recall@8"].as_int(), Some(4));
        assert_eq!(all["joinedRight"].as_int(), Some(1));
        assert_eq!(all["joinedWrong"].as_int(), Some(1));
        assert_eq!(all["singleRight"]["top1"].as_int(), Some(0));
        assert_eq!(all["singleRight"]["recall@8"].as_int(), Some(1));
        assert_eq!(all["joinedRecall@8"].as_int(), Some(2));
        assert_eq!(group("wikidata-work"), "wikidata-work");
        assert_eq!(group("wikipedia"), "sentences");
        assert_eq!(all["kinds"]["other-kanji"].as_int(), Some(2));
        assert_eq!(all["kinds"]["no-answer"].as_int(), Some(1));
        assert_eq!(found["groups"]["jmnedict"]["total"].as_int(), Some(3));
        assert_eq!(found["groups"]["sentences"]["alone"].as_int(), Some(0));
        assert_eq!(found["items"].as_list().unwrap()[3]["single"], Value::Null);
        assert!(describe(&found, 3).contains("wanted 大谷翔平  first 大谷祥平"));
        // 大谷祥平 and 祥平 come first: one begins as wanted, one is a whole entry.
        assert_eq!(all["causes"]["partly-right"].as_int(), Some(1));
        assert_eq!(all["causes"]["whole-word"].as_int(), Some(1));
        assert_eq!(all["causes"]["no-answer"].as_int(), Some(1));
        let broken = &found["breakdown"];
        assert_eq!(broken["all"]["total"].as_int(), Some(4));
        assert_eq!(broken["kind:jmnedict"]["total"].as_int(), Some(3));
        assert_eq!(broken["kind:jmdict/entry:one"]["total"].as_int(), Some(1));
        assert_eq!(broken["length:9-10"]["total"].as_int(), Some(1));
        assert_eq!(broken["length:5-6"]["top1"].as_int(), Some(1));
        assert_eq!(broken["entry:one"]["recall@8"].as_int(), Some(1));
        let ends = &broken["all"]["top1Interval"];
        assert!(
            ends.as_list()
                .and_then(|l| l.first())
                .and_then(Value::as_f64)
                .unwrap()
                < 0.25
                && 0.25
                    < ends
                        .as_list()
                        .and_then(|l| l.get(1))
                        .and_then(Value::as_f64)
                        .unwrap()
        );
        assert!(describe(&found, 3).contains("partly-right 1"));
    }

    #[test]
    fn a_wrong_first_candidate_has_one_cause() {
        let words = lexicon();
        let cause = |reading: &str, wanted: &str, first: Option<&str>| {
            super::cause(reading, wanted, first, &words).unwrap()
        };
        let name = "おおたにしょうへい";
        assert_eq!(cause(name, "大谷翔平", None), "no-answer");
        assert_eq!(cause(name, "大谷昌平", Some("大谷翔平")), "unreachable");
        assert_eq!(cause("しょうへい", "翔平", Some("祥平")), "whole-word");
        assert_eq!(cause(name, "大谷翔平", Some("大谷祥平")), "partly-right");
        assert_eq!(
            cause(name, "大谷翔平", Some("おおたにしょうへい")),
            "all-wrong"
        );
        assert_eq!(length_of("おおたにしょうへい"), "9-10");
        assert_eq!(length_of("か"), "1-4");
        assert_eq!(length_of("あいうえおかきくけこさ"), "11+");
    }

    #[test]
    fn only_the_names_of_a_set_are_read() {
        let bytes = r#"[{"category":"name","id":"a","source":"jmnedict","reading":"か","surface":"加"},
            {"category":"general","id":"b","source":"x","reading":"き","surface":"木"}]"#;
        let names = read(bytes.as_bytes(), "set").unwrap();
        assert_eq!(names.len(), 1);
        assert_eq!(names[0].surface, "加");
        assert!(read(b"[]", "set").is_err());
        assert!(read(
            br#"[{"category":"name","reading":"","surface":"x"}]"#,
            "set"
        )
        .is_err());
    }

    #[test]
    fn towns_are_read_and_counted() {
        let text = "\u{feff}01101,\"060  \",\"0600000\",\"ホッカイドウ\",\"サッポロシ\",\"イカニケイサイガナイバアイ\",\"北海道\",\"札幌市\",\"以下に掲載がない場合\",0,0,0,0,0,0
13101,\"100  \",\"1000004\",\"トウキョウト\",\"チヨダク\",\"オオテマチ（ツギノビルヲノゾク）\",\"東京都\",\"千代田区\",\"大手町（次のビルを除く）\",0,0,1,0,0,0
13101,\"100  \",\"1000005\",\"トウキョウト\",\"チヨダク\",\"オオテマチ\",\"東京都\",\"千代田区\",\"大手町\",0,0,1,0,0,0
23206,\"486  \",\"4860000\",\"アイチケン\",\"カスガイシ\",\"カスガチョウ\",\"愛知県\",\"春日井市\",\"春日町\",0,0,0,0,0,0
23206,\"486  \",\"4860001\",\"アイチケン\",\"カスガイシ\",\"カスガイ\",\"愛知県\",\"春日井市\",\"春日居\",0,0,0,0,0,0
01210,\"06903\",\"0690361\",\"ホッカイドウ\",\"イワミザワシ\",\"カミホロムイキタ１ジョウ\",\"北海道\",\"岩見沢市\",\"上幌向北一条\",0,0,1,0,0,0
13364,\"100  \",\"1000301\",\"トウキョウト\",\"トシマムラ\",\"トシマムライチエン\",\"東京都\",\"利島村\",\"利島村一円\",0,0,0,0,0,0
";
        let pairs = towns(text).unwrap();
        let listed: Vec<(&str, &str)> = pairs
            .iter()
            .map(|(r, t)| (r.as_str(), t.as_str()))
            .collect();
        assert_eq!(
            listed,
            [
                ("おおてまち", "大手町"),
                ("かすがい", "春日居"),
                ("かすがちょう", "春日町")
            ]
        );
        let found = count_towns(&pairs, &lexicon()).unwrap();
        assert_eq!(found["single"].as_int(), Some(1));
        assert_eq!(found["missing"].as_int(), Some(2));
        assert_eq!(found["classes"]["two-words"]["count"].as_int(), Some(1));
        assert_eq!(found["classes"]["not-words"]["count"].as_int(), Some(1));
        assert!(describe_towns(&found).contains("かすがちょう 春日町"));
        assert!(towns("a,b").is_err());
    }
}
