//! Rules that say what a candidate probably is. They only ever propose: nothing here
//! changes a decision of a person or a rule of the app.
use crate::{
    candidate::{excluded, normalized_reading, Key, NEGATIVE},
    error::Result,
    lexicon::{is_kana, Lexicon, Piece, Script},
    object, paths,
    store::{Proposal, Store},
    value::{Map, Value},
};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use unicode_normalization::UnicodeNormalization;

const PROPOSER: &str = "rules";
/// Changes with what the rules below or the alignment decide; a test holds on to that.
/// Then everything is judged anew, and the older proposals stay.
const VERSION: usize = 1;
/// The rules of version 1 were first written in Python and named by the hashes of those
/// two files. The same rules keep the name, so that what they proposed is still theirs.
const SOURCES: [&str; 2] = [
    "a9820c2d05236b27dec18c431e5d2495ce06defc069553e9c96c61ceae14a536",
    "50f6c8e358713756f74d65bbd2495ef2a9ce37ec147e86cd77da2cffccbf05ad",
];
/// Lists of the app.
pub const LISTS: [(&str, &str); 3] = [
    ("emoji", "Data/emoji.tsv"),
    ("name", "Data/names.tsv"),
    ("loanword", "Data/loanwords.tsv"),
];
/// Made by a part of the app that knows what it is doing, not put together from pieces.
const MADE: [&str; 7] = [
    "calculation",
    "date",
    "address",
    "emoji",
    "kaomoji",
    "symbol",
    "correction",
];
const PARTICLES: [&str; 12] = [
    "は", "が", "を", "に", "で", "と", "も", "の", "や", "か", "へ", "ね",
];
/// Beyond this a word is so rare that being in the dictionary says little.
const RARE: f64 = 20.0;
const NUMBER_WORDS: [&str; 12] = [
    "じゅう",
    "ひゃく",
    "びゃく",
    "ぴゃく",
    "せん",
    "ぜん",
    "まん",
    "おく",
    "ちょう",
    "れい",
    "ぜろ",
    "てん",
];
const KATAKANA: Script = Script::KATAKANA.or(Script::LONG);
const HIRAGANA: Script = Script::HIRAGANA.or(Script::LONG);

/// A label, the reason as a word, and what it rests on.
#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    pub label: &'static str,
    pub reason: String,
    pub evidence: Value,
}

fn verdict(label: &'static str, reason: &str, evidence: Value) -> Verdict {
    Verdict {
        label,
        reason: reason.into(),
        evidence,
    }
}

/// Also ① and ², which are digits in Unicode too.
fn digits(text: &str) -> bool {
    let digit = |c: char| {
        matches!(c, '0'..='9' | '０'..='９' | '²' | '³' | '¹' | '⁰' | '⁴'..='⁹' | '₀'..='₉'
            | '①'..='⑨' | '⑴'..='⑼' | '⒈'..='⒐' | '⓪' | '⓵'..='⓽' | '⓿' | '❶'..='❾' | '➀'..='➈' | '➊'..='➒')
    };
    !text.is_empty() && text.chars().all(digit)
}

fn ideographs(text: &str) -> HashSet<char> {
    let ideograph = |c: &char| matches!(c, '㐀'..='鿿' | '々');
    text.chars().filter(ideograph).collect()
}

fn count(text: &str) -> usize {
    text.chars().count()
}

/// Where each candidate was named first, in the order in which they were named.
#[derive(Default)]
pub struct Table {
    order: Vec<Key>,
    places: HashMap<Key, String>,
}

impl Table {
    fn add(&mut self, key: Key, place: &str) {
        if !self.places.contains_key(&key) {
            self.order.push(key.clone());
            self.places.insert(key, place.into());
        }
    }

    pub fn get(&self, key: &Key) -> Option<&str> {
        self.places.get(key).map(String::as_str)
    }

    fn sorted(&self) -> Value {
        let mut rows: Vec<_> = self.places.iter().collect();
        rows.sort();
        let row = |((reading, surface), place): (&Key, &String)| -> Value {
            [reading, surface, place].into_iter().collect()
        };
        rows.into_iter().map(row).collect()
    }
}

struct Exclusion {
    rule: Key,
    exact: bool,
    place: String,
}

impl Exclusion {
    fn hits(&self, key: &Key) -> bool {
        if self.exact {
            return self.rule == *key;
        }
        excluded(&self.rule, &key.0, &key.1)
    }
}

/// What was said about candidates before: by sources and by lists of the app.
#[derive(Default)]
pub struct Known {
    accepted: Table,
    variants: Table,
    held: Table,
    exclusions: Vec<Exclusion>,
    lists: Table,
}

/// The rows of one of the lists: a reading and its spellings.
pub fn listed(root: &Path, path: &str) -> Result<Vec<(String, Vec<String>)>> {
    let bytes = paths::limited(root, &root.join(path), paths::MAX_FILE)?;
    let text = String::from_utf8_lossy(&bytes);
    let lines = text
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'));
    let row = |line: &str| {
        let mut parts = line.split('\t').map(str::to_owned);
        (parts.next().unwrap_or_default(), parts.collect())
    };
    Ok(lines.map(row).collect())
}

impl Known {
    /// `without`: readings that are held out, whose answers must not be used.
    pub fn load(root: &Path, store: &Store, without: &HashSet<String>) -> Result<Self> {
        let mut known = Self::default();
        let sql = "SELECT kind,key_reading,key_surface,match,name,record FROM current_records ORDER BY source,record,item";
        store.db.each(sql, &[], |row| {
            let key = row.key();
            let place = format!("{}: {}", row.text("name"), row.text("record"));
            if row.text("kind") == "excluded" {
                known.exclusions.push(Exclusion {
                    rule: key,
                    exact: row.text("match") == "exact",
                    place,
                });
            } else if !without.contains(&key.0) {
                let table = match row.text("kind") {
                    "accepted" => &mut known.accepted,
                    "variant" => &mut known.variants,
                    _ => &mut known.held,
                };
                table.add(key, &place);
            }
            Ok(())
        })?;
        for (name, path) in LISTS {
            for (reading, surfaces) in listed(root, path)? {
                let reading = normalized_reading(&reading);
                for surface in surfaces {
                    let key = (reading.clone(), surface.nfc().collect());
                    known.lists.add(key, name);
                }
            }
        }
        Ok(known)
    }

    fn digest(&self) -> String {
        let tables = [&self.accepted, &self.variants, &self.held, &self.lists];
        let tables: Value = tables.into_iter().map(Table::sorted).collect();
        let row = |rule: &Exclusion| {
            let kind = if rule.exact { "exact" } else { "contains" };
            [&rule.rule.0, &rule.rule.1, kind, &rule.place].map(str::to_owned)
        };
        let mut rules: Vec<[String; 4]> = self.exclusions.iter().map(row).collect();
        rules.sort();
        let rules = rules.into_iter().map(Vec::from).collect::<Value>();
        [tables, rules].into_iter().collect::<Value>().digest()
    }
}

pub struct Rules<'a> {
    lexicon: &'a Lexicon,
    known: &'a Known,
    /// The right spellings of a reading.
    answers: HashMap<&'a str, Vec<&'a str>>,
}

fn joined(pieces: &[Piece]) -> String {
    pieces.iter().map(|piece| piece.surface.as_str()).collect()
}

fn shown(pieces: &[Piece]) -> String {
    let words: Vec<&str> = pieces.iter().map(|piece| piece.surface.as_str()).collect();
    words.join("|")
}

fn price(one: f64, other: f64) -> std::cmp::Ordering {
    one.partial_cmp(&other).unwrap_or(std::cmp::Ordering::Equal)
}

impl<'a> Rules<'a> {
    pub fn new(lexicon: &'a Lexicon, known: &'a Known) -> Self {
        let mut answers: HashMap<&str, Vec<&str>> = HashMap::new();
        for (reading, surface) in known.accepted.order.iter().chain(&known.variants.order) {
            answers.entry(reading).or_default().push(surface);
        }
        Self {
            lexicon,
            known,
            answers,
        }
    }

    pub fn judge(&self, key: &Key, origins: &[&str]) -> Result<Verdict> {
        let (known, (reading, surface)) = (self.known, key);
        let excluding = known.exclusions.iter().find(|rule| rule.hits(key));
        let (accepted, variant, list) = (
            known.accepted.get(key),
            known.variants.get(key),
            known.lists.get(key),
        );
        let list_name = list.map(|name| format!("the {name} list"));
        let good = accepted.or(variant).or(list_name.as_deref());
        if let Some(good) = good {
            let against = match excluding {
                Some(rule) => Some(format!("excluded by {}", rule.place)),
                None => self.wrong(reading, surface)?.map(|found| found.reason),
            };
            if let Some(against) = against {
                let evidence = object! {"accepted": good, "against": against};
                return Ok(verdict("unknown", "conflict", evidence));
            }
            if accepted.is_some() {
                return Ok(verdict("valid", "accepted", object! {"record": good}));
            }
            if variant.is_some() {
                let evidence = object! {"record": good};
                return Ok(verdict("valid_variant", "accepted-variant", evidence));
            }
        }
        if let Some(place) = known.held.get(key) {
            return Ok(verdict("unknown", "held", object! {"record": place}));
        }
        if let Some(rule) = excluding {
            let evidence = object! {"record": &rule.place};
            return Ok(verdict("invalid", "excluded", evidence));
        }
        if let Some(name) = list {
            let label = if name == "emoji" {
                "context_dependent"
            } else {
                "valid"
            };
            return Ok(verdict(label, "listed", object! {"list": name}));
        }
        if let Some(made) = MADE.iter().find(|made| origins.contains(made)) {
            let reason = format!("made-by-{made}");
            return Ok(verdict("context_dependent", &reason, Value::map()));
        }
        if surface == reading && Script::of(reading).only(HIRAGANA) {
            return Ok(verdict("valid_variant", "as-typed", Value::map()));
        }
        if origins.contains(&"typed") {
            return Ok(verdict("unknown", "typed-letters", Value::map()));
        }
        let words = self.lexicon.words(reading)?;
        if let Some(&cost) = words.get(surface) {
            return self.word(reading, surface, cost, &words);
        }
        match self.wrong(reading, surface)? {
            Some(found) => Ok(found),
            None => self.composed(reading, surface),
        }
    }

    // Words --------------------------------------------------------------

    fn word(
        &self,
        reading: &str,
        surface: &str,
        cost: f64,
        words: &HashMap<String, f64>,
    ) -> Result<Verdict> {
        // As Python's round(cost, 1).
        let rounded: f64 = format!("{cost:.1}").parse().unwrap_or(cost);
        let mut evidence = object! {"cost": rounded};
        if self.lexicon.loanword(reading)?.as_deref() == Some(surface) {
            return Ok(verdict("valid", "loanword", evidence));
        }
        if surface.nfkc().all(|c| c.is_ascii()) || is_kana(surface) {
            return Ok(verdict("valid_variant", "dictionary-spelling", evidence));
        }
        // 引越 and 引っ越し share characters; 円陣 and 猿人 share none.
        let own = ideographs(surface);
        let apart = |other: &str| {
            let theirs = ideographs(other);
            !theirs.is_empty() && theirs.is_disjoint(&own)
        };
        let mut others: Vec<_> = words.iter().filter(|(other, _)| apart(other)).collect();
        others.sort_by(|a, b| price(*a.1, *b.1).then(a.0.cmp(b.0)));
        if !others.is_empty() {
            let others = others.into_iter().take(5).map(|(other, _)| other);
            evidence.set("others", others.collect::<Value>());
            return Ok(verdict("context_dependent", "same-reading", evidence));
        }
        if cost > RARE {
            return Ok(verdict("unknown", "rare-word", evidence));
        }
        let label = if own.is_empty() {
            "context_dependent"
        } else {
            "valid"
        };
        Ok(verdict(label, "dictionary-word", evidence))
    }

    // Signs of something wrong -------------------------------------------

    fn wrong(&self, reading: &str, surface: &str) -> Result<Option<Verdict>> {
        let Some(pieces) = self.lexicon.align(reading, surface)? else {
            return Ok(None);
        };
        if pieces.is_empty() || self.lexicon.words(reading)?.contains_key(surface) {
            return Ok(None);
        }
        if let Some(found) = number(&pieces) {
            return Ok(Some(found));
        }
        match self.split(reading, &pieces)? {
            Some(found) => Ok(Some(found)),
            None => self.mixed(reading, &pieces),
        }
    }

    /// でーた → デー多: one borrowed word, cut up. Kanji or letters beside a remainder of
    /// kana that is no word, or that leaves one lone sound.
    fn split(&self, reading: &str, pieces: &[Piece]) -> Result<Option<Verdict>> {
        let mut weaker = None;
        for (word, inside) in self.inside_loanwords(reading, pieces)? {
            let text = joined(inside);
            let script = Script::of(&text);
            if is_kana(&text) || !script.any(KATAKANA.or(HIRAGANA)) {
                continue;
            }
            let evidence = object! {"word": word, "written": &text, "pieces": shown(inside)};
            for (index, piece) in inside.iter().enumerate() {
                let kinds = Script::of(&piece.surface);
                let remainder = kinds.only(KATAKANA) && !piece.known
                    || kinds == Script::LONG
                    || kinds == HIRAGANA;
                // デー多 and サー場, but not パン屋, whatever パンヤ may be.
                let beside = index.saturating_sub(1)..inside.len().min(index + 2);
                let near = || {
                    beside
                        .filter(|&other| other != index)
                        .any(|other| Script::of(&inside[other].surface).only(KATAKANA))
                };
                let lone = count(&piece.reading) == 1
                    && kinds.any(Script::OTHER)
                    && piece.surface != "屋"
                    && near();
                if remainder || lone {
                    return Ok(Some(verdict("invalid", "split-loanword", evidence)));
                }
            }
            // Webサイト is as good as ウェブサイト.
            let shop = inside.last().is_some_and(|last| last.surface == "屋");
            if script.any(KATAKANA) && !ideographs(&text).is_empty() && !shop && weaker.is_none() {
                let reason = "split-loanword-into-words";
                weaker = Some(verdict("low_quality", reason, evidence));
            }
        }
        Ok(weaker)
    }

    /// せみなー → セミなー: one word in both kinds of kana.
    fn mixed(&self, reading: &str, pieces: &[Piece]) -> Result<Option<Verdict>> {
        let mut spans = self.inside_loanwords(reading, pieces)?;
        let words = self.lexicon.words(reading)?;
        let usual = words.iter().min_by(|a, b| {
            let ascii = a.0.is_ascii().cmp(&b.0.is_ascii());
            ascii.then(price(*a.1, *b.1)).then(a.0.cmp(b.0))
        });
        if let Some((word, _)) = usual {
            spans.push((word.clone(), pieces));
        }
        for (word, inside) in spans {
            let text = joined(inside);
            let both = Script::of(&text).all(Script::HIRAGANA.or(Script::KATAKANA));
            if inside.len() > 1 && both && is_kana(&text) && !self.word_with_ending(inside)? {
                let evidence = object! {"word": word, "written": text};
                return Ok(Some(verdict("low_quality", "mixed-kana", evidence)));
            }
        }
        Ok(None)
    }

    /// Neighbouring pieces that together are read as one borrowed word.
    fn inside_loanwords<'p>(
        &self,
        reading: &str,
        pieces: &'p [Piece],
    ) -> Result<Vec<(String, &'p [Piece])>> {
        let read: Vec<char> = reading.chars().collect();
        let mut found = Vec::new();
        for first in 0..pieces.len() {
            for last in first + 1..pieces.len() {
                let span: String = read[pieces[first].start..pieces[last].end].iter().collect();
                let inside = &pieces[first..=last];
                let Some(word) = self.lexicon.loanword(&span)? else {
                    continue;
                };
                if !self.lexicon.words(&span)?.contains_key(&joined(inside))
                    && !self.word_with_ending(inside)?
                {
                    found.push((word, inside));
                }
            }
        }
        // The longest first: ブランチ rather than ランチ.
        found.sort_by_key(|(word, _)| std::cmp::Reverse(count(word)));
        Ok(found)
    }

    /// コンビに, 好きー, and (みせ)でバッグ: a word and something small beside it.
    fn word_with_ending(&self, pieces: &[Piece]) -> Result<bool> {
        let [first, last] = pieces else {
            return Ok(false);
        };
        let particle = |piece: &Piece| PARTICLES.contains(&piece.surface.as_str());
        if first.start > 0
            && particle(first)
            && self.lexicon.loanword(&last.reading)?.as_ref() == Some(&last.surface)
        {
            return Ok(true);
        }
        if !first.known || count(&first.reading) < 2 {
            return Ok(false);
        }
        let written = Script::OTHER.or(Script::HIRAGANA);
        Ok(
            particle(last) && self.lexicon.loanword(&first.reading)?.is_some()
                || last.surface == "ー" && Script::of(&first.surface) == written,
        )
    }

    // The rest -----------------------------------------------------------

    fn composed(&self, reading: &str, surface: &str) -> Result<Verdict> {
        let Some(pieces) = self.lexicon.align(reading, surface)? else {
            return Ok(verdict("unknown", "not-in-dictionary", Value::map()));
        };
        for answer in self.answers.get(reading).into_iter().flatten() {
            let Some(right) = self.lexicon.align(reading, answer)? else {
                continue;
            };
            if !right
                .iter()
                .map(|p| p.start)
                .eq(pieces.iter().map(|p| p.start))
            {
                continue;
            }
            let pairs = pieces.iter().zip(&right);
            let different: Vec<_> = pairs.filter(|(a, b)| a.surface != b.surface).collect();
            let word = |piece: &Piece| piece.known && Script::of(&piece.surface).any(Script::OTHER);
            if different
                .iter()
                .all(|(one, other)| word(one) && word(other) && count(&one.reading) > 1)
            {
                let instead = different
                    .iter()
                    .map(|(one, other)| vec![&other.surface, &one.surface]);
                let evidence = object! {"accepted": *answer, "instead": instead.collect::<Value>()};
                let reason = "other-word-in-place";
                return Ok(verdict("context_dependent", reason, evidence));
            }
        }
        let evidence = object! {"pieces": shown(&pieces)};
        Ok(verdict("unknown", "composed", evidence))
    }
}

/// 1がつ10にち → 1月102値: kana that turned into one more digit.
fn number(pieces: &[Piece]) -> Option<Verdict> {
    pieces.windows(2).find_map(|pair| {
        let (one, other) = (&pair[0], &pair[1]);
        let (read, written) = if digits(&one.reading) {
            (one, other)
        } else {
            (other, one)
        };
        let changed = digits(&read.reading)
            && digits(&read.surface)
            && digits(&written.surface)
            && is_kana(&written.reading)
            && !NUMBER_WORDS
                .iter()
                .any(|word| written.reading.starts_with(word));
        changed.then(|| {
            let evidence = object! {"pieces": shown(pieces), "kana": &written.reading, "digit": &written.surface};
            verdict("invalid", "number-changed", evidence)
        })
    })
}

fn version(lexicon: &str, known: &Known) -> String {
    let sources: Value = SOURCES.into_iter().collect();
    let parts = [lexicon.into(), known.digest().into(), sources];
    let digest = parts.into_iter().collect::<Value>().digest();
    format!("{VERSION}-{}", &digest[..16])
}

fn held_out(store: &Store) -> Result<HashSet<String>> {
    let sql = "SELECT DISTINCT key_reading FROM input_readings WHERE split='holdout'";
    let rows = store.db.all(sql, &[])?;
    let reading = |row: &crate::sqlite::Row| row.text("key_reading").to_owned();
    Ok(rows.iter().map(reading).collect())
}

/// Everything a run brought up, with where it came from.
fn seen(store: &Store, run: &str) -> Result<Vec<(Key, Vec<String>)>> {
    let mut found: Vec<(Key, Vec<String>)> = Vec::new();
    let sql = "SELECT DISTINCT key_reading,key_surface,origin FROM observations JOIN retrievals ON id=retrieval WHERE run=? ORDER BY 1,2,3";
    store.db.each(sql, &[run.into()], |row| {
        let (key, origin) = (row.key(), row.text("origin").to_owned());
        match found.last_mut().filter(|(last, _)| *last == key) {
            Some((_, origins)) => origins.push(origin),
            None => found.push((key, vec![origin])),
        }
        Ok(())
    })?;
    Ok(found)
}

/// Adds a proposal for each candidate of a run that nobody decided about.
/// `fingerprint` is the hash of the dictionary.
pub fn classify(
    root: &Path,
    store: &Store,
    run: &str,
    lexicon: &Lexicon,
    fingerprint: &str,
    dry_run: bool,
) -> Result<Value> {
    let away = held_out(store)?;
    let known = Known::load(root, store, &away)?;
    let (rules, name) = (Rules::new(lexicon, &known), version(fingerprint, &known));
    let mut reviewed = HashSet::new();
    let decided = "SELECT key_reading,key_surface FROM approved_labels";
    store.db.each(decided, &[], |row| {
        reviewed.insert(row.key());
        Ok(())
    })?;
    let mut before = HashMap::new();
    let sql = "SELECT key_reading,key_surface,origins FROM proposals WHERE proposer=? AND proposer_version=? ORDER BY rowid";
    store
        .db
        .each(sql, &[PROPOSER.into(), (&name).into()], |row| {
            before.insert(row.key(), row.text("origins").to_owned());
            Ok(())
        })?;
    let (mut added, mut old, mut settled, mut held) = (0usize, 0usize, 0usize, 0usize);
    let found = seen(store, run)?;
    let work = || {
        for (key, origins) in &found {
            let shown = origins.join(" ");
            if away.contains(&key.0) {
                held += 1;
            } else if reviewed.contains(key) {
                settled += 1;
            } else if before.get(key) == Some(&shown) {
                old += 1;
            } else {
                let origins: Vec<&str> = origins.iter().map(String::as_str).collect();
                let found = rules.judge(key, &origins)?;
                if !dry_run {
                    store.add_proposal(&Proposal {
                        reading: &key.0,
                        surface: &key.1,
                        label: found.label,
                        proposer: PROPOSER,
                        version: &name,
                        reason: &found.reason,
                        evidence: &found.evidence,
                        origins: &shown,
                        confidence: Value::Null,
                    })?;
                }
                added += 1;
            }
        }
        Ok(())
    };
    if dry_run {
        let mut work = work;
        work()?;
    } else {
        store.db.transaction(work)?;
    }
    let status = store
        .db
        .first("SELECT status FROM runs WHERE id=?", &[run.into()])?;
    let status = status.map(|row| row["status"].clone());
    Ok(object! {
        "run": run, "status": status, "version": name, "strategy": PROPOSER, "dry_run": dry_run,
        "added": added, "known": old, "reviewed": settled, "held_out": held,
        "proposals": summary(store, run)?,
    })
}

/// Everything of a run that is still to be decided. Some older databases may hold what a
/// language model proposed: where it answered, that stands in for the proposal of the
/// rules; where it failed, that of the rules counts.
const QUEUE: &str = "
    WITH places AS (SELECT key_reading,key_surface,min(CASE WHEN stage IN ('presented','corrected') THEN rank END) AS rank,count(DISTINCT input) AS inputs
                    FROM observations JOIN retrievals ON id=retrieval WHERE run=? GROUP BY key_reading,key_surface)
    SELECT key_reading AS reading,key_surface AS surface,proposals.label,proposals.reason,evidence,rank,inputs,proposals.id AS proposal
    FROM places JOIN current_proposals AS proposals USING(key_reading,key_surface) LEFT JOIN approved_labels AS done USING(key_reading,key_surface)
    WHERE done.label IS NULL AND key_reading NOT IN (SELECT key_reading FROM input_readings WHERE split='holdout')
      AND NOT (proposals.proposer='model' AND proposals.reason IN ('model-failed','model-timeout','model-bad-answer'))
      AND NOT (proposals.proposer='rules' AND EXISTS (SELECT 1 FROM current_proposals AS asked WHERE asked.key_reading=proposals.key_reading AND asked.key_surface=proposals.key_surface
                                                        AND asked.proposer='model' AND asked.reason NOT IN ('model-failed','model-timeout','model-bad-answer')
                                                        AND (proposals.label='unknown' OR asked.label=proposals.label)))";

fn summary(store: &Store, run: &str) -> Result<Value> {
    let sql = format!("SELECT label,reason,count(*) AS candidates,sum(rank IS NOT NULL) AS presented,sum(rank<=8) AS first_page FROM ({QUEUE}) GROUP BY label,reason ORDER BY label,count(*) DESC,reason");
    let rows = store.db.all(&sql, &[run.into()])?;
    Ok(rows.iter().map(crate::sqlite::Row::object).collect())
}

/// Which proposals to look at.
pub struct Wanted<'a> {
    pub label: Option<&'a str>,
    pub reason: Option<&'a str>,
    /// Negative: all of them.
    pub limit: i64,
    /// `pending`, `abstained` or `rejected`; without it whatever was decided.
    pub status: Option<&'a str>,
}

/// What to look at first: contradictions, then what could be taken away, then by where
/// it is shown and by how many inputs bring it up.
pub fn queue(store: &Store, run: &str, wanted: &Wanted) -> Result<Vec<Map>> {
    let negative = NEGATIVE.map(|label| format!("'{label}'")).join(",");
    // Only what was decided after the last withdrawal counts.
    let since = |decision: &str, more: &str| {
        format!("(SELECT 1 FROM reviews WHERE key_reading=found.reading AND key_surface=found.surface AND decision='{decision}' {more}
                AND sequence>(SELECT coalesce(max(sequence),0) FROM reviews AS back WHERE back.key_reading=found.reading AND back.key_surface=found.surface AND back.decision='withdrawn'))")
    };
    let rejected = since("rejected", "AND reviews.label=found.label");
    let abstained = since("abstained", "");
    let state = match wanted.status {
        None => "1".into(),
        Some("abstained") => format!("EXISTS {abstained}"),
        Some("rejected") => format!("EXISTS {rejected}"),
        Some(_) => format!("NOT EXISTS {rejected} AND NOT EXISTS {abstained}"),
    };
    let sql = format!("SELECT * FROM ({QUEUE}) AS found WHERE {state} AND (? IS NULL OR label=?) AND (? IS NULL OR reason=?)
                                ORDER BY reason<>'conflict',rank IS NULL,label NOT IN ({negative}),min(rank,9),inputs DESC,rank,reading,surface LIMIT ?");
    let values = [
        run.into(),
        wanted.label.into(),
        wanted.label.into(),
        wanted.reason.into(),
        wanted.reason.into(),
        wanted.limit.into(),
    ];
    let rows = store.db.all(&sql, &values)?;
    let row = |row: crate::sqlite::Row| row.object().as_map().cloned().unwrap_or_default();
    Ok(rows.into_iter().map(row).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::{add_record, add_source, show, start, with_inputs};

    /// Reading, spelling, cost, and 0 for the usual spelling.
    #[rustfmt::skip]
    const WORDS: &[(&str, &str, f64, f64)] = &[
        ("でーた", "データ", 2.8, 0.0), ("でー", "デー", 3.1, 0.2), ("た", "多", 14.0, 6.3), ("た", "他", 11.0, 4.5), ("さーばー", "サーバー", 2.1, 0.0), ("さーばー", "server", 5.8,
        6.1), ("さーば", "サーバ", 4.5, 0.0),("さー", "サー", 7.3, 1.0), ("ば", "馬", 16.0, 3.9), ("ば", "場", 14.5, 4.2), ("えんじん", "エンジン", 3.9, 0.0), ("えんじん", "円陣", 14.3,
        4.3), ("えんじん", "猿人", 14.3, 5.3), ("えん", "エン", 9.0, 3.0), ("じん", "人", 9.0, 0.0),("かーてん", "カーテン", 2.6, 0.0), ("かー", "カー", 5.0, 0.0), ("てん", "点", 8.0,
        0.0), ("ぱんや", "パンヤ", 4.4, 0.0), ("ぱん", "パン", 2.0, 0.0), ("や", "屋", 9.0, 2.0), ("こんびに", "コンビニ", 2.0, 0.0), ("こんび", "コンビ", 4.0, 0.0), ("に", "に", 8.6,
        0.0),("に", "2", 4.7, 3.0), ("ち", "血", 13.0, 2.6), ("にち", "日", 6.0, 0.0), ("がつ", "月", 6.0, 0.0), ("せみなー", "セミナー", 2.0, 0.0), ("なー", "なー", 12.0, 1.0),
        ("すきー", "スキー", 2.0, 0.0), ("すき", "好き", 8.0, 0.0), ("めがね", "メガネ", 8.9, 0.6), ("め", "目", 9.0, 0.0),("が", "が", 8.0, 0.0), ("ね", "ね", 8.0, 0.0), ("でばっぐ",
        "デバッグ", 3.0, 0.0), ("で", "で", 8.0, 0.0), ("で", "出", 14.0, 4.0), ("ばっぐ", "バッグ", 3.0, 0.0), ("みせ", "店", 8.0, 0.0), ("はこ", "箱", 9.0, 0.0), ("はこ", "函",
        14.0, 5.0), ("はこ", "運", 14.0, 9.0), ("を", "を", 8.0, 0.0),("みる", "見る", 9.0, 0.0), ("みる", "観る", 11.0, 4.0), ("ひっこし", "引っ越し", 9.0, 0.0), ("ひっこし", "引越",
        9.0, 2.0), ("しらべ", "調べ", 9.0, 0.0), ("まれ", "稀有", 24.0, 3.0), ("ふぃるたー", "フィルター", 3.0, 0.0), ("だす", "出す", 9.0, 0.0),("うぇぶさいと", "ウェブサイト", 3.0, 0.0),
        ("うぇぶ", "Web", 5.0, 3.0), ("さいと", "サイト", 3.0, 0.0)
    ];

    #[derive(Default)]
    struct Facts(Known);

    impl Facts {
        fn with(table: &str, reading: &str, surface: &str) -> Self {
            let mut facts = Self::default();
            facts.add(table, reading, surface);
            facts
        }

        fn add(&mut self, table: &str, reading: &str, surface: &str) {
            let key = (reading.to_owned(), surface.to_owned());
            let table = match table {
                "accepted" => &mut self.0.accepted,
                "variant" => &mut self.0.variants,
                "held" => &mut self.0.held,
                "loanword" => &mut self.0.lists,
                _ => {
                    return self.0.exclusions.push(Exclusion {
                        rule: key,
                        exact: false,
                        place: "rule".into(),
                    })
                }
            };
            table.add(key, "x");
        }

        fn judge(&self, reading: &str, surface: &str, origins: &[&str]) -> Verdict {
            let lexicon = crate::lexicon::tests::of(WORDS);
            let key = (reading.into(), surface.into());
            Rules::new(&lexicon, &self.0).judge(&key, origins).unwrap()
        }

        fn expect(&self, label: &str, reason: &str, pairs: &[(&str, &str)]) {
            for (reading, surface) in pairs {
                let found = self.judge(reading, surface, &["search"]);
                let found = (found.label, found.reason.as_str());
                assert_eq!(found, (label, reason), "{reading} → {surface}");
            }
        }
    }

    /// Whoever changes one of these raises VERSION: the older proposals say otherwise.
    #[test]
    fn what_the_rules_of_this_version_say() {
        assert_eq!(VERSION, 1);
        let none = Facts::default();
        none.expect(
            "invalid",
            "split-loanword",
            &[
                ("でーた", "デー多"),
                ("さーばー", "サー馬ー"),
                ("さーばー", "サー場ー"),
                ("でーたをみる", "デー多を見る"),
            ],
        );
        none.expect(
            "low_quality",
            "split-loanword-into-words",
            &[("かーてん", "カー点")],
        );
        none.expect(
            "valid",
            "loanword",
            &[
                ("さーばー", "サーバー"),
                ("さーば", "サーバ"),
                ("えんじん", "エンジン"),
            ],
        );
        none.expect(
            "context_dependent",
            "same-reading",
            &[("えんじん", "円陣"), ("えんじん", "猿人")],
        );
        none.expect(
            "valid",
            "dictionary-word",
            &[("ひっこし", "引越"), ("ひっこし", "引っ越し")],
        );
        none.expect(
            "valid_variant",
            "dictionary-spelling",
            &[("さーばー", "server")],
        );
        none.expect(
            "valid_variant",
            "as-typed",
            &[("さーばー", "さーばー"), ("ひっこし", "ひっこし")],
        );
        none.expect(
            "unknown",
            "composed",
            &[
                ("ぱんや", "パン屋"),
                ("こんびに", "コンビに"),
                ("すきー", "好きー"),
                ("めがね", "目がね"),
                ("うぇぶさいと", "Webサイト"),
                ("みせでばっぐをみる", "店でバッグを見る"),
            ],
        );
        none.expect(
            "invalid",
            "number-changed",
            &[("1がつ10にち", "1月102血"), ("1がつ10にち", "1月102ち")],
        );
        none.expect(
            "unknown",
            "composed",
            &[
                ("1がつ10にち", "1月10日"),
                ("1がつ10にち", "1月10に血"),
                ("はこをみる", "函を観る"),
            ],
        );
        none.expect("low_quality", "mixed-kana", &[("せみなー", "セミなー")]);
        none.expect("unknown", "not-in-dictionary", &[("ぴよぴよ", "雛雛")]);
        none.expect("unknown", "rare-word", &[("まれ", "稀有")]);
        let evidence = none.judge("でーた", "デー多", &["search"]).evidence;
        assert_eq!(
            evidence,
            object! {"word": "データ", "written": "デー多", "pieces": "デー|多"}
        );
        for made in MADE {
            let found = none.judge("でーた", "デー多", &["search", made]);
            assert_eq!(
                (found.label, found.reason),
                ("context_dependent", format!("made-by-{made}"))
            );
        }
        assert_eq!(none.judge("かんい", "kan'i", &["typed"]).label, "unknown");
    }

    #[test]
    fn what_was_said_before_comes_first() {
        let place = Facts::with("accepted", "はこをみる", "箱を見る");
        place.expect(
            "context_dependent",
            "other-word-in-place",
            &[("はこをみる", "函を観る")],
        );
        let mut facts = Facts::with("accepted", "はこ", "運");
        facts.add("variant", "かーてん", "カー点");
        facts.add("held", "でーた", "デー多");
        facts.add("loanword", "ふぃるたー", "filter");
        facts.add("excluded", "でーた", "デー他");
        facts.expect("valid", "accepted", &[("はこ", "運")]);
        facts.expect("unknown", "held", &[("でーた", "デー多")]);
        facts.expect("valid", "listed", &[("ふぃるたー", "filter")]);
        facts.expect(
            "invalid",
            "excluded",
            &[("でーた", "デー他"), ("でーたをみる", "デー他を見る")],
        );
        // Contradictions go to people.
        facts.add("accepted", "でーた", "デー他");
        facts.add("variant", "さーばー", "サー馬ー");
        facts.expect(
            "unknown",
            "conflict",
            &[("でーた", "デー他"), ("さーばー", "サー馬ー")],
        );
    }

    fn collected() -> (Store, i64) {
        let inputs = [
            ["i1", "でーた", "train"],
            ["i2", "さーばー", "development"],
            ["i3", "かーてん", "holdout"],
        ];
        let (store, source) = with_inputs("made up", true, &inputs);
        add_record(&store, source, "i3", ["accepted", "かーてん", "カーテン"]);
        start(&store, "r");
        show(&store, "r", "i1", "でーた", &["データ", "デー多"]);
        show(
            &store,
            "r",
            "i2",
            "さーばー",
            &["サーバー", "サー馬ー", "さーばー"],
        );
        show(&store, "r", "i3", "かーてん", &["カーテン", "カー点"]);
        (store, source)
    }

    fn judged(store: &Store, run: &str, dry_run: bool) -> [i64; 4] {
        let root = paths::root().unwrap();
        let lexicon = crate::lexicon::tests::of(WORDS);
        let found = classify(&root, store, run, &lexicon, "lexicon", dry_run).unwrap();
        ["added", "known", "reviewed", "held_out"].map(|name| found[name].as_int().unwrap())
    }

    fn labels(store: &Store, surface: &str) -> Vec<String> {
        let sql = "SELECT label FROM proposals WHERE key_surface=? ORDER BY rowid";
        let rows = store.db.all(sql, &[surface.into()]).unwrap();
        rows.iter()
            .map(|row| row.text("label").to_owned())
            .collect()
    }

    fn waiting(store: &Store, run: &str, label: Option<&str>) -> Vec<String> {
        let wanted = Wanted {
            label,
            reason: None,
            limit: 50,
            status: None,
        };
        let rows = queue(store, run, &wanted).unwrap();
        rows.into_iter()
            .map(|row| Value::from(row)["surface"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn it_only_proposes_and_again_gives_the_same() {
        let (store, source) = collected();
        let before = store.counts().unwrap();
        assert_eq!(judged(&store, "r", true), [5, 0, 0, 2]);
        assert_eq!(store.counts().unwrap(), before);
        assert_eq!(judged(&store, "r", false), [5, 0, 0, 2]);
        assert_eq!(judged(&store, "r", false), [0, 5, 0, 2]);
        let mut after = before;
        after.set("proposals", 5i64);
        assert_eq!(store.counts().unwrap(), after);
        // What is held out is neither labelled nor used.
        assert!(labels(&store, "カー点").is_empty() && labels(&store, "カーテン").is_empty());
        let known = Known::load(&paths::root().unwrap(), &store, &held_out(&store).unwrap());
        assert!(known
            .unwrap()
            .accepted
            .get(&("かーてん".into(), "カーテン".into()))
            .is_none());
        // New facts add a proposal; the old one stays.
        let more = add_source(&store, "more", true);
        assert_ne!(more, source);
        add_record(&store, more, "x", ["accepted", "でーた", "デー多"]);
        judged(&store, "r", false);
        assert_eq!(labels(&store, "デー多"), ["invalid", "unknown"]);
        assert_eq!(waiting(&store, "r", None)[0], "デー多");
    }

    #[test]
    fn letters_after_a_held_out_reading_are_held_out_too() {
        let (store, source) = collected();
        for (id, reading, unfinished) in [("i4", "かーて", "n"), ("i5", "か", "tt")] {
            let input = object! {"id": id, "reading": reading, "unfinished": unfinished, "category": "c", "family": "i3", "split": "holdout", "roots": Vec::<String>::new()};
            store.add_inputs(source, &[input]).unwrap();
        }
        start(&store, "t");
        show(&store, "t", "i4", "かーてn", &["カーテn"]);
        show(&store, "t", "i5", "かっt", &["カッt"]);
        assert_eq!(judged(&store, "t", false), [0, 0, 0, 2]);
        assert!(waiting(&store, "t", None).is_empty());
    }

    #[test]
    fn decisions_of_people_stay() {
        let (store, _) = collected();
        let review = crate::store::Review {
            id: "1",
            reading: "でーた",
            surface: "デー多",
            decision: "approved",
            label: Some("context_dependent"),
            scope: None,
            proposal: None,
            reviewer: "someone",
            reason: "a day",
            created: None,
        };
        store.add_review(&review).unwrap();
        assert_eq!(judged(&store, "r", false), [4, 0, 1, 2]);
        assert!(labels(&store, "デー多").is_empty());
        assert!(!waiting(&store, "r", None).contains(&"デー多".to_owned()));
    }

    #[test]
    fn the_order_to_look_at_them() {
        let (store, _) = collected();
        start(&store, "s");
        show(&store, "s", "i1", "でーた", &["データ", "デー多"]);
        show(&store, "s", "i2", "さーばー", &["サー馬ー"]);
        judged(&store, "s", false);
        assert_eq!(waiting(&store, "s", None), ["サー馬ー", "デー多", "データ"]);
        assert_eq!(waiting(&store, "s", Some("valid")), ["データ"]);
    }

    /// With the dictionary of the engine, where it is built.
    #[test]
    fn nothing_known_to_be_right_is_refused() {
        let root = paths::root().unwrap();
        let Ok(path) = crate::lexicon::configured(&root) else {
            return;
        };
        let Ok(lexicon) = Lexicon::open(&path) else {
            return;
        };
        let store = Store::in_memory().unwrap();
        crate::importers::repository(&store, &root).unwrap();
        let known = Known::load(&root, &store, &HashSet::new()).unwrap();
        let none = Known::default();
        let rules = Rules::new(&lexicon, &none);
        let bad = |key: &Key| NEGATIVE.contains(&rules.judge(key, &["search"]).unwrap().label);
        let lists = known.lists.order.iter();
        let lists = lists.filter(|key| known.lists.get(key) != Some("emoji"));
        let right = known.accepted.order.iter().chain(&known.variants.order);
        let right: Vec<&Key> = right.chain(lists).collect();
        assert!(right.len() > 10_000);
        let wrong: Vec<_> = right.into_iter().filter(|key| bad(key)).collect();
        assert!(wrong.is_empty(), "{wrong:?}");
        // And most of what was excluded by hand is found.
        let hand: Vec<_> = known.exclusions.iter().filter(|rule| rule.exact).collect();
        let found = hand.iter().filter(|rule| bad(&rule.rule)).count();
        assert!(found as f64 / hand.len() as f64 > 0.9);
    }
}
