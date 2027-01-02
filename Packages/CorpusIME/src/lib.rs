//! Original serial lattice search, as a library: `main.rs` offers it on the
//! command line and `ffi.rs` to other languages. Licensed lexical/connection data are input
//! files; no external kana-kanji conversion implementation is linked or called.
use patchwork::Piece;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    ffi::{c_char, c_void, CStr, CString},
    fs,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};
use unicode_normalization::UnicodeNormalization;
mod arrange;
mod cli;
mod corrections;
/// For `Packages/Trainer`; the app does not use it.
pub mod development;
mod emoji;
mod everyday;
mod explain;
mod fast_hash;
mod ffi;
mod finish;
mod inference;
mod kana;
mod language_model;
mod local_costs;
mod mapped;
/// Also for the development tools (`Packages/IMEQuality`).
pub mod morphology;
mod names;
mod options;
mod patchwork;
mod phrases;
mod proper_nouns;
mod protocol;
mod python;
mod rarity;
mod readings;
mod reference;
mod search_bench;
mod sqlite;
mod symbols;
mod v2;
mod validity;
/// The whole conversion, with ranking.
pub mod worker;
pub use cli::run;
use fast_hash::FastMap;
pub use inference::sha256;
use language_model::LanguageModel;
use mapped::{MappedFile, RowIndex};
use reference::{Adaptive, Exactness};
use sqlite::*;

struct MappedMatrix(MappedFile);
impl MappedMatrix {
    fn open(path: &Path) -> Result<Self, String> {
        let file = MappedFile::open(path)?;
        if file.bytes().len() < 4 {
            return Err("Truncated matrix".into());
        }
        Ok(Self(file))
    }
    fn length(&self) -> usize {
        self.0.bytes().len()
    }
    fn u16(&self, offset: usize) -> u16 {
        let bytes = self.0.bytes();
        u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
    }
    fn cost(&self, index: usize) -> f64 {
        self.u16(4 + index * 2) as i16 as f64 / 700.0
    }
}

#[derive(Clone)]
struct Word {
    surface: Arc<str>,
    left: u16,
    right: u16,
    lexical: f64,
    prior: f64,
    /// Extra spelling cost of kana where kanji is usual; see `kana`.
    kana: f64,
    word_id: u32,
    structural: u8,
}
struct Lookup {
    words: Vec<Word>,
    more: bool,
}
struct BoundText {
    stmt: *mut c_void,
    text: CString,
}
impl Drop for BoundText {
    fn drop(&mut self) {
        unsafe {
            sqlite3_reset(self.stmt);
            sqlite3_clear_bindings(self.stmt);
        }
    }
}
/// Words looked up lately, within a limit. What is used again moves to the newer
/// half; when that is full the older half is dropped, never all of it at once.
struct WordCache {
    newer: HashMap<String, Arc<Lookup>>,
    older: HashMap<String, Arc<Lookup>>,
    size: usize,
    limit: usize,
}
impl WordCache {
    fn new(limit: usize) -> Self {
        Self {
            newer: HashMap::new(),
            older: HashMap::new(),
            size: 0,
            limit,
        }
    }
    /// About what an entry takes, with its allocations.
    fn weight(key: &str, found: &Lookup) -> usize {
        let words = found.words.iter().map(|w| w.surface.len() + 24);
        160 + key.len() + found.words.capacity() * size_of::<Word>() + words.sum::<usize>()
    }
    fn get(&mut self, key: &str) -> Option<Arc<Lookup>> {
        if let Some(found) = self.newer.get(key) {
            return Some(found.clone());
        }
        let (key, found) = self.older.remove_entry(key)?;
        self.insert(key, found.clone());
        Some(found)
    }
    fn insert(&mut self, key: String, found: Arc<Lookup>) {
        let weight = Self::weight(&key, &found);
        if self.size + weight > self.limit / 2 {
            self.older = std::mem::take(&mut self.newer);
            self.size = 0;
        }
        self.size += weight;
        self.newer.insert(key, found);
    }
    fn clear(&mut self) {
        *self = Self::new(self.limit);
    }
}
struct Database {
    db: *mut c_void,
    stmt: *mut c_void,
    cache: WordCache,
    /// Grammar for added names; none are added without it.
    name: Option<Word>,
    /// Well-known names of several words, with their grammar; see `proper_nouns`.
    proper: Option<(proper_nouns::ProperNouns, proper_nouns::Templates)>,
    /// Contexts of nouns, verbs, adjectives and adverbs.
    content: HashSet<u16>,
    rarity: Option<rarity::Rarity>,
    /// Learned corrections of single words; none without the file.
    local: Option<local_costs::LocalCosts>,
    /// How much of the corrections the present reading gets (its length
    /// decides), and the words they changed at that much. The cache holds the
    /// words without them.
    local_scale: f64,
    scaled: HashMap<String, Arc<Lookup>>,
}
impl Drop for Database {
    fn drop(&mut self) {
        unsafe {
            sqlite3_finalize(self.stmt);
            sqlite3_close(self.db);
        }
    }
}
impl Database {
    fn open(path: &Path) -> Result<Self, String> {
        let p = CString::new(path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        let mut db = std::ptr::null_mut();
        if unsafe { sqlite3_open_v2(p.as_ptr(), &mut db, 1, std::ptr::null()) } != 0 {
            if !db.is_null() {
                unsafe {
                    sqlite3_close(db);
                }
            }
            return Err("SQLite open failed".into());
        }
        let sql=CString::new("SELECT reading,surface,left_id,right_id,lexical,prior,word_id FROM lexicon WHERE reading>=? ORDER BY reading,surface,left_id,right_id").unwrap();
        let mut stmt = std::ptr::null_mut();
        if unsafe { sqlite3_prepare_v2(db, sql.as_ptr(), -1, &mut stmt, std::ptr::null_mut()) } != 0
        {
            unsafe {
                sqlite3_close(db);
            }
            return Err("SQLite schema failed".into());
        }
        Ok(Self {
            db,
            stmt,
            cache: WordCache::new(24 << 20),
            name: None,
            proper: None,
            rarity: None,
            content: HashSet::new(),
            local: None,
            local_scale: 1.0,
            scaled: HashMap::new(),
        })
    }
    fn enable_names(&mut self) -> Result<(), String> {
        let (reading, surface) = names::TEMPLATE;
        self.name = self
            .words(reading)?
            .words
            .iter()
            .find(|word| word.surface.as_ref() == surface)
            .cloned();
        self.cache.clear();
        Ok(())
    }
    /// Adds the names of `table`, with grammar that the dictionary lends.
    fn enable_proper_nouns(&mut self, table: proper_nouns::ProperNouns) -> Result<(), String> {
        self.proper = None;
        self.cache.clear();
        let mut cheapest = |(reading, surface): (&str, &str)| -> Result<Option<Word>, String> {
            let found = self.plain_words(reading)?;
            let words = found.words.iter().filter(|w| w.surface.as_ref() == surface);
            Ok(words
                .min_by(|a, b| (a.lexical + a.prior).total_cmp(&(b.lexical + b.prior)))
                .cloned())
        };
        let family = cheapest(proper_nouns::FAMILY)?;
        let given = cheapest(proper_nouns::GIVEN)?;
        let other = self.name.clone();
        let (Some(other), Some(family), Some(given)) = (other, family, given) else {
            return Err("Proper noun grammar missing".into());
        };
        let person = Word {
            left: family.left,
            ..given
        };
        let templates = proper_nouns::Templates { person, other };
        self.proper = Some((table, templates));
        self.cache.clear();
        self.scaled.clear();
        Ok(())
    }
    /// UniDic numbers its contexts by part of speech, so the prefixes lie
    /// between two of them.
    fn prefixes(&mut self) -> Result<HashSet<u16>, String> {
        let mut lefts = |reading: &str, surface: &str| -> Result<Vec<u16>, String> {
            let found = self.words(reading)?;
            let words = found.words.iter();
            Ok(words
                .filter(|word| word.surface.as_ref() == surface)
                .map(|word| word.left)
                .collect())
        };
        let (first, last) = (lefts("かく", "各")?, lefts("ご", "御")?);
        Ok(match (first.iter().min(), last.iter().max()) {
            (Some(first), Some(last)) => (*first..=*last)
                .filter(|left| !self.content.contains(left))
                .collect(),
            _ => HashSet::new(),
        })
    }
    /// Gives the corrections as much weight as a reading of `size` kana gets.
    fn set_local_size(&mut self, size: usize) {
        if let Some(local) = &self.local {
            self.set_local_scale(local.scale(size));
        }
    }
    fn set_local_scale(&mut self, scale: f64) {
        if scale != self.local_scale {
            self.local_scale = scale;
            self.scaled.clear();
        }
    }
    fn words(&mut self, key: &str) -> Result<Arc<Lookup>, String> {
        let found = self.plain_words(key)?;
        let Some(local) = &self.local else {
            return Ok(found);
        };
        if self.local_scale == 0.0 || !local.names(key) {
            return Ok(found);
        }
        if let Some(v) = self.scaled.get(key) {
            return Ok(v.clone());
        }
        let mut values = found.words.clone();
        local.apply(key, &mut values, self.local_scale);
        // The same order as the plain words; a stable sort keeps ties as they were.
        sort_words(&mut values);
        let values = Arc::new(Lookup {
            words: values,
            more: found.more,
        });
        self.scaled.insert(key.to_owned(), values.clone());
        Ok(values)
    }
    /// The words of the dictionary read `key`, without learned corrections.
    fn plain_words(&mut self, key: &str) -> Result<Arc<Lookup>, String> {
        if let Some(v) = self.cache.get(key) {
            return Ok(v);
        }
        let binding = BoundText {
            stmt: self.stmt,
            text: CString::new(key).map_err(|e| e.to_string())?,
        };
        unsafe {
            sqlite3_reset(self.stmt);
            sqlite3_clear_bindings(self.stmt);
        }
        // SQLITE_STATIC: the guard clears bindings before its CString drops,
        // including on malformed-dictionary/error paths.
        if unsafe { sqlite3_bind_text(self.stmt, 1, binding.text.as_ptr(), -1, None) } != 0 {
            return Err("SQLite bind failed".into());
        }
        let mut values = Vec::new();
        let mut more = false;
        loop {
            let code = unsafe { sqlite3_step(self.stmt) };
            if code == 101 {
                break;
            }
            if code != 100 {
                return Err("SQLite step failed".into());
            }
            let stored = unsafe { sqlite3_column_text(self.stmt, 0) };
            if stored.is_null() {
                return Err("Null reading".into());
            }
            let stored = unsafe { CStr::from_ptr(stored as *const c_char) }
                .to_str()
                .map_err(|e| e.to_string())?;
            if stored != key {
                more = stored.starts_with(key);
                break;
            }
            let text = unsafe { sqlite3_column_text(self.stmt, 1) };
            if text.is_null() {
                return Err("Null surface".into());
            }
            let surface = unsafe { CStr::from_ptr(text as *const c_char) }
                .to_str()
                .map_err(|e| e.to_string())?;
            if surface.is_empty() {
                return Err("Empty dictionary surface".into());
            }
            let left = unsafe { sqlite3_column_int(self.stmt, 2) };
            let right = unsafe { sqlite3_column_int(self.stmt, 3) };
            let lexical = unsafe { sqlite3_column_double(self.stmt, 4) };
            let prior = unsafe { sqlite3_column_double(self.stmt, 5) };
            let word_id = unsafe { sqlite3_column_int(self.stmt, 6) };
            if !(0..65536).contains(&left)
                || !(0..65536).contains(&right)
                || word_id <= 0
                || !lexical.is_finite()
                || !prior.is_finite()
                || prior < 0.0
            {
                return Err("Invalid dictionary token".into());
            }
            values.push(Word {
                surface: Arc::from(surface.nfc().collect::<String>()),
                left: left as u16,
                right: right as u16,
                lexical,
                prior,
                kana: 0.0,
                word_id: word_id as u32,
                structural: 0,
            });
        }
        unsafe {
            sqlite3_reset(self.stmt);
            sqlite3_clear_bindings(self.stmt);
        }
        values.shrink_to_fit();
        if let Some(rarity) = &self.rarity {
            rarity.weigh(&mut values, &self.content);
        }
        if let Some(template) = &self.name {
            names::add(key, &mut values, template);
            more |= names::continues(key);
        }
        if let Some((table, templates)) = &self.proper {
            table.add(key, &mut values, templates);
            more |= table.continues(key);
        }
        kana::weigh(key, &mut values, &self.content);
        sort_words(&mut values);
        let values = Arc::new(Lookup {
            words: values,
            more,
        });
        self.cache.insert(key.to_owned(), values.clone());
        Ok(values)
    }
}

/// Cheapest first; ties by spelling, then grammar.
fn sort_words(values: &mut [Word]) {
    values.sort_by(|a, b| {
        a.lexical
            .total_cmp(&b.lexical)
            .then(a.surface.cmp(&b.surface))
            .then(a.left.cmp(&b.left))
            .then(a.right.cmp(&b.right))
    });
}

// Additive features: UniDic lexical/connection, conditional NWJC spelling prior,
// Wikipedia character NLL, Wikipedia word association cost, token count,
// kanji count, unknown kana count. All are independent of evaluation labels.
type Features = [f64; 9];
// Next character history, surface cost, end-of-text cost.
type CharacterCost = ([u32; 2], f64, f64);
#[derive(Clone)]
struct Node {
    prev: usize,
    word: Arc<str>,
    /// Where the word starts in the reading, and its grammar.
    start: u16,
    left: u16,
    structural: u8,
    features: Features,
    score: f64,
    right: u16,
    last: u32,
    content_last: u32,
    meaning: u64,
    history: [u32; 2],
    hash: u64,
    numeral: bool,
    counter: bool,
}
#[derive(Serialize)]
struct Alternative {
    surface: String,
    features: Features,
    score: f64,
    /// Characters of the reading and the surface of each phrase.
    phrases: Vec<(usize, String)>,
    /// Only when asked for: the words of the path, for learning local costs.
    #[serde(skip_serializing_if = "Option::is_none")]
    words: Option<Vec<explain::PathWord>>,
    /// v2 only: how its path is made, by `v2::ranking::TYPED_FEATURES`.
    #[serde(skip_serializing_if = "Option::is_none")]
    typed: Option<Vec<f64>>,
}
fn normalize(s: &str) -> String {
    s.nfc()
        .map(|c| {
            if ('ァ'..='ヶ').contains(&c) {
                char::from_u32(c as u32 - 96).unwrap()
            } else {
                c
            }
        })
        .collect()
}
fn rendered(arena: &[Node], mut id: usize) -> String {
    let mut pieces = Vec::new();
    while id != 0 {
        pieces.push(arena[id].word.as_ref());
        id = arena[id].prev;
    }
    let mut out = String::new();
    for p in pieces.iter().rev() {
        out.push_str(p);
    }
    out
}
/// Whether two paths spell the same text, without building either string.
fn same_text(arena: &[Node], mut a: usize, mut b: usize) -> bool {
    let (mut left, mut right): (&[u8], &[u8]) = (&[], &[]);
    loop {
        while left.is_empty() && a != 0 {
            left = arena[a].word.as_bytes();
            a = arena[a].prev;
        }
        while right.is_empty() && b != 0 {
            right = arena[b].word.as_bytes();
            b = arena[b].prev;
        }
        if left.is_empty() || right.is_empty() {
            return left.is_empty() && right.is_empty();
        }
        let size = left.len().min(right.len());
        let (left_rest, left_tail) = left.split_at(left.len() - size);
        let (right_rest, right_tail) = right.split_at(right.len() - size);
        if left_tail != right_tail {
            return false;
        }
        (left, right) = (left_rest, right_rest);
        if left.is_empty() && right.is_empty() && a == b {
            return true;
        }
    }
}
/// Slot of `value` in `values`, appending it on first use.
fn slot<T: Copy + Eq + std::hash::Hash>(
    slots: &mut FastMap<T, usize>,
    values: &mut Vec<T>,
    value: T,
) -> usize {
    *slots.entry(value).or_insert_with(|| {
        values.push(value);
        values.len() - 1
    })
}
fn text_hash(mut h: u64, s: &str) -> u64 {
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    h
}
fn numeral_digit(c: char) -> Option<u128> {
    "〇一二三四五六七八九"
        .chars()
        .position(|a| a == c)
        .map(|i| i as u128)
        .or(match c {
            '零' => Some(0),
            '壱' => Some(1),
            '弐' => Some(2),
            '参' => Some(3),
            _ => None,
        })
}
fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || ('０'..='９').contains(&c)
}
/// Whether a spelling of kana would run on from a typed number, as in 20に → 202.
fn continues_number(surface: &str, before: bool, after: bool) -> bool {
    let figure = |c: Option<char>| c.is_some_and(|c| c != '〇' && c.is_numeric());
    before && figure(surface.chars().next()) || after && figure(surface.chars().next_back())
}
/// Beside a typed number a kanji numeral is seldom meant (20二), but it may
/// begin a word that is put together: 第2四半期. Units (5万) are no such numerals.
const NUMERAL_BESIDE_NUMBER: f64 = 12.0;
/// 「きゅうに」 is 「急に」 and 「ごご」 is 「午後」: whoever means 92 or 55 types the
/// figures, or says 「きゅうじゅうに」. Each further digit costs it: 「きゅうにご」.
const SPELLED_DIGITS: f64 = 20.0;
/// 「きゅうけい」 is 「休憩」, not 「9系」; 「くじ」 may be 「9時」.
const DIGIT_WITHOUT_COUNTER: f64 = 8.0;
/// Whether a path ends in a digit that was not typed as one.
fn after_digit(node: &Node, reading: &[char]) -> bool {
    is_one_digit(&node.word) && !is_digit(reading[node.start as usize])
}
fn is_one_digit(surface: &str) -> bool {
    let mut chars = surface.chars();
    let digit = |c| is_digit(c) || numeral_digit(c).is_some();
    chars.next().is_some_and(digit) && chars.next().is_none()
}
fn arabic_number(text: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    if text.chars().all(|c| numeral_digit(c).is_some()) {
        return Some(
            text.chars()
                .map(|c| char::from_u32(48 + numeral_digit(c).unwrap() as u32).unwrap())
                .collect(),
        );
    }
    let (mut total, mut section, mut number) = (0u128, 0u128, 0u128);
    let (mut have_digits, mut have_section) = (false, false);
    let (mut small, mut large) = (10000u128, u128::MAX);
    for c in text.chars() {
        if let Some(d) = numeral_digit(c) {
            number = number.checked_mul(10)?.checked_add(d)?;
            have_digits = true;
            continue;
        }
        let unit = match c {
            '十' | '拾' => 10,
            '百' => 100,
            '千' => 1000,
            '万' => 10000,
            '億' => 100000000,
            '兆' => 1000000000000,
            _ => return None,
        };
        if unit < 10000 {
            if unit >= small {
                return None;
            }
            section =
                section.checked_add((if have_digits { number } else { 1 }).checked_mul(unit)?)?;
            number = 0;
            have_digits = false;
            have_section = true;
            small = unit;
        } else {
            if unit >= large {
                return None;
            }
            let amount = if have_digits || have_section {
                section.checked_add(number)?
            } else {
                1
            };
            total = total.checked_add(amount.checked_mul(unit)?)?;
            section = 0;
            number = 0;
            have_digits = false;
            have_section = false;
            large = unit;
            small = 10000;
        }
    }
    Some(total.checked_add(section)?.checked_add(number)?.to_string())
}
fn number_variant(arena: &[Node], mut id: usize) -> Option<String> {
    let mut pieces = Vec::new();
    while id != 0 {
        pieces.push((&arena[id].word, arena[id].numeral, arena[id].counter));
        id = arena[id].prev;
    }
    pieces.reverse();
    let mut output = String::new();
    let mut changed = false;
    let mut i = 0;
    while i < pieces.len() {
        if pieces[i].1 {
            let mut text = String::new();
            let mut end = i;
            while end < pieces.len() && pieces[end].1 {
                text.push_str(pieces[end].0);
                end += 1;
            }
            if end < pieces.len() && pieces[end].2 {
                if let Some(digits) = arabic_number(&text) {
                    output.push_str(&digits);
                    changed = true;
                } else {
                    output.push_str(&text);
                }
            } else {
                output.push_str(&text);
            }
            i = end;
        } else {
            output.push_str(pieces[i].0);
            i += 1;
        }
    }
    changed.then_some(output)
}
#[derive(Default, Deserialize)]
struct NumberGrammar {
    numbers: HashSet<u16>,
    counters: HashSet<u16>,
}
/// Leaves out 「忘れル」 and 「アした」, but not 「ア行」, which costs little more than
/// the best path.
fn without_lone_katakana(mut ids: Vec<usize>, arena: &[Node]) -> Vec<usize> {
    let Some(best) = ids.first().map(|id| arena[*id].score) else {
        return ids;
    };
    ids.retain(|id| {
        let (mut words, mut at) = (Vec::new(), *id);
        while at != 0 {
            words.push(&*arena[at].word);
            at = arena[at].prev;
        }
        words.reverse();
        patchwork::lone_katakana(&words.concat())
            .is_none_or(|allowed| arena[*id].score - best <= allowed)
    });
    ids
}
fn collect_arena(arena: &mut Vec<Node>, positions: &mut [Vec<usize>]) {
    let mut live = vec![false; arena.len()];
    live[0] = true;
    for id in positions.iter().flatten() {
        let mut c = *id;
        while !live[c] {
            live[c] = true;
            c = arena[c].prev;
        }
    }
    let mut map = vec![0; arena.len()];
    let (mut old, mut next) = (0, 0);
    arena.retain_mut(|n| {
        let keep = live[old];
        if keep {
            map[old] = next;
            n.prev = map[n.prev];
            next += 1;
        }
        old += 1;
        keep
    });
    for id in positions.iter_mut().flatten() {
        *id = map[*id];
    }
}
struct WordModel {
    file: MappedFile,
    words: usize,
    pairs: RowIndex,
    total: f64,
}
// Retain the best three quarters globally, then representatives of alternative
// content-class histories. Return in original score order, with a hard bound.
fn diverse_prefixes(
    ids: Vec<usize>,
    capacity: usize,
    signature: impl Fn(usize) -> u64,
) -> Vec<usize> {
    if ids.len() <= capacity {
        return ids;
    }
    let primary = capacity * 3 / 4;
    let mut selected = vec![false; ids.len()];
    selected[..primary].fill(true);
    let mut seen: HashSet<u64> = ids[..primary].iter().map(|i| signature(*i)).collect();
    let mut size = primary;
    for (position, id) in ids.iter().enumerate().skip(primary) {
        if seen.insert(signature(*id)) {
            selected[position] = true;
            size += 1;
            if size == capacity {
                break;
            }
        }
    }
    for value in &mut selected {
        if size == capacity {
            break;
        }
        if !*value {
            *value = true;
            size += 1;
        }
    }
    ids.into_iter()
        .zip(selected)
        .filter_map(|(id, keep)| keep.then_some(id))
        .collect()
}

struct SemanticModel {
    labels: Vec<u16>,
    costs: Vec<f32>,
    width: usize,
}
impl SemanticModel {
    fn open(path: &Path) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        if bytes.len() < 20 || &bytes[..8] != b"ORESEM7\0" {
            return Err("Invalid semantic model header".into());
        }
        let n = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let classes = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        if n > 2_000_000
            || !(2..=4096).contains(&classes)
            || bytes.len() != 20 + 2 * n + 4 * (classes + 1) * (classes + 1)
        {
            return Err("Invalid semantic model shape".into());
        }
        let labels: Vec<u16> = bytes[20..20 + 2 * n]
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes(b.try_into().unwrap()))
            .collect();
        let costs: Vec<f32> = bytes[20 + 2 * n..]
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        if labels.iter().any(|v| *v as usize > classes) || costs.iter().any(|v| !v.is_finite()) {
            return Err("Invalid semantic values".into());
        }
        Ok(Self {
            labels,
            costs,
            width: classes + 1,
        })
    }
    fn label(&self, word: u32) -> u16 {
        self.labels.get(word as usize).copied().unwrap_or(0)
    }
    fn cost(&self, a: u32, b: u32) -> f64 {
        let a = self.label(a) as usize;
        let b = self.label(b) as usize;
        if a == 0 || b == 0 {
            0.0
        } else {
            self.costs[a * self.width + b] as f64
        }
    }
}
impl WordModel {
    fn open(path: &Path) -> Result<Self, String> {
        let file = MappedFile::open(path)?;
        let bytes = file.bytes();
        if bytes.len() < 16 || &bytes[..8] != b"OREWORD5" {
            return Err("Invalid word model".into());
        }
        let n = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let k = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        if n > 2_000_000 || k > 20_000_000 || bytes.len() != 16 + 4 * n + 12 * k {
            return Err("Invalid word model size".into());
        }
        let total = (0..n).map(|word| Self::stored(bytes, word)).sum::<f64>();
        if total == 0.0 {
            return Err("Empty word model".into());
        }
        let pairs = RowIndex::new(&file, 16 + 4 * n, k, |key, count| {
            key >> 32 < n as u64 && (key & 0xffffffff) < n as u64 && count != 0
        })?;
        Ok(Self {
            file,
            words: n,
            pairs,
            total,
        })
    }
    fn stored(bytes: &[u8], word: usize) -> f64 {
        let at = 16 + 4 * word;
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as f64
    }
    fn count(&self, word: u32) -> f64 {
        if (word as usize) < self.words {
            Self::stored(self.file.bytes(), word as usize)
        } else {
            0.0
        }
    }
    fn cost(&self, a: u32, b: u32) -> f64 {
        if a == 0 || b == 0 {
            return 0.0;
        }
        let (ca, cb) = (self.count(a), self.count(b));
        if ca == 0.0 || cb == 0.0 {
            return 0.0;
        }
        let pair = self
            .pairs
            .get(&self.file, (a as u64) << 32 | b as u64)
            .unwrap_or(0) as f64;
        -((pair * self.total / cb + 20.0) / (ca + 20.0))
            .ln()
            .clamp(-5.0, 8.0)
    }
}
struct Engine {
    db: Database,
    matrix: MappedMatrix,
    width: usize,
    height: usize,
    language: Option<LanguageModel>,
    words: Option<WordModel>,
    content: Option<WordModel>,
    semantic: Option<SemanticModel>,
    content_lefts: HashSet<u16>,
    weights: Features,
    beam: usize,
    pool: usize,
    arena: Vec<Node>,
    number: Option<Word>,
    unknown_runs: bool,
    unknown_threshold: Option<f64>,
    base_weights: Features,
    short_weights: Option<Features>,
    short_length: usize,
    number_grammar: NumberGrammar,
    phrase_grammar: phrases::Grammar,
    numeric_aliases: bool,
    diverse_beam: bool,
    /// Words considered for one reading, commonest first.
    homophones: usize,
    /// Most steps of a search that are kept at once.
    nodes: usize,
    /// The request being answered, 0 for none, and the latest one given up.
    /// Requests are numbered upwards, so giving one up includes earlier ones.
    request: u64,
    given_up: Arc<AtomicU64>,
    /// For a diagnosis only: what the search is held to, what it found that
    /// way, when it must give up, and how the last search was done.
    diagnosis: explain::Diagnosis,
    /// Whether the candidates carry the words of their paths.
    paths: bool,
    /// How exactly the search is done, and how its beam narrows; see `reference`.
    exactness: Exactness,
    adaptive: Adaptive,
    /// How often the last search narrowed its beam, and whether it was done
    /// again with the fixed beam for want of candidates.
    narrowings: std::cell::Cell<usize>,
    widened: bool,
    /// The most steps a search held at once since this was last set to 0,
    /// to measure the room searches take.
    peak_nodes: usize,
    /// While v2 searches its own lattice: its edges by where they start, in
    /// place of those that `edges` looks up. `None` otherwise.
    given_edges: Option<Vec<Vec<GivenEdge>>>,
    /// How v2 decodes; see `v2::Settings`.
    v2: v2::Settings,
}
/// An edge of v2's lattice as the search takes it.
struct GivenEdge {
    end: usize,
    word: Word,
    /// Its place among the spellings of its reading, for a smaller search.
    rank: usize,
    /// Offered only when the search asks for unknown words.
    unknown: bool,
}
/// What a search answers when its request was given up. Not a failure.
const CANCELLED: &str = "Cancelled";
/// What it answers when it would need more than `nodes`.
const TOO_LARGE: &str = "Search resource limit";
/// Room for the steps of ordinary text, kept from one search to the next.
const KEPT_NODES: usize = 1 << 18;
impl Engine {
    fn open(path: &Path, weights: Features, beam: usize, pool: usize) -> Result<Self, String> {
        if !(32..=8192).contains(&beam)
            || !(100..=8192).contains(&pool)
            || weights.iter().any(|v| !v.is_finite() || v.abs() > 100.0)
        {
            return Err("Invalid configuration".into());
        }
        let manifest: serde_json::Value = serde_json::from_slice(
            &fs::read(path.join("manifest.json")).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        if manifest["external_engine_assets_used"] != false {
            return Err("Independent corpus data manifest required".into());
        }
        let matrix = MappedMatrix::open(&path.join("matrix.bin"))?;
        let width = matrix.u16(0) as usize;
        let height = matrix.u16(2) as usize;
        if width == 0
            || height == 0
            || width > 40000
            || height > 40000
            || matrix.length() != 4 + 2 * width * height
        {
            return Err("Invalid matrix".into());
        }
        let mut db = Database::open(&path.join("lexicon.sqlite3"))?;
        db.enable_names()?;
        // Obtain a number's grammar state from the selected UniDic data. No
        // external conversion-engine context IDs or evaluation-specific words are used.
        let mut number = db
            .words("いち")?
            .words
            .iter()
            .filter(|w| w.surface.as_ref() == "一")
            .min_by(|a, b| a.lexical.total_cmp(&b.lexical))
            .cloned();
        let content_lefts = if path.join("content-lefts.json").exists() {
            serde_json::from_slice(
                &fs::read(path.join("content-lefts.json")).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?
        } else {
            HashSet::new()
        };
        db.content = content_lefts.clone();
        db.cache.clear();
        let number_grammar = if path.join("number-grammar.json").exists() {
            serde_json::from_slice(
                &fs::read(path.join("number-grammar.json")).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?
        } else {
            NumberGrammar::default()
        };
        if !number_grammar.numbers.is_empty() {
            number = db
                .words("いち")?
                .words
                .iter()
                .filter(|w| w.surface.as_ref() == "一" && number_grammar.numbers.contains(&w.left))
                .min_by(|a, b| a.lexical.total_cmp(&b.lexical))
                .cloned();
        }
        if number
            .as_ref()
            .is_some_and(|w| w.left as usize >= height || w.right as usize >= width)
        {
            return Err("Invalid numeral grammar state".into());
        }
        let phrase_grammar = phrases::Grammar {
            content: content_lefts.clone(),
            prefixes: db.prefixes()?,
            numbers: number_grammar.numbers.iter().copied().collect(),
            counters: number_grammar.counters.iter().copied().collect(),
        };
        Ok(Self {
            db,
            matrix,
            width,
            height,
            language: None,
            words: None,
            content: None,
            semantic: None,
            content_lefts,
            weights,
            beam,
            pool,
            arena: Vec::new(),
            number,
            unknown_runs: false,
            unknown_threshold: None,
            base_weights: weights,
            short_weights: None,
            short_length: 8,
            number_grammar,
            phrase_grammar,
            numeric_aliases: false,
            diverse_beam: false,
            homophones: usize::MAX,
            nodes: 1_000_000,
            request: 0,
            given_up: Arc::new(AtomicU64::new(0)),
            diagnosis: explain::Diagnosis::default(),
            paths: false,
            exactness: Exactness::Beam,
            adaptive: Adaptive::default(),
            narrowings: std::cell::Cell::new(0),
            widened: false,
            peak_nodes: 0,
            given_edges: None,
            v2: v2::Settings::default(),
        })
    }
    /// Does `work`, and with `hidden` input (protected or private) leaves nothing
    /// of it: the words are looked up into caches of its own, which go with it.
    /// The shared ones are neither read nor changed, not even in their order.
    fn apart<T>(&mut self, hidden: bool, work: impl FnOnce(&mut Self) -> T) -> T {
        if !hidden {
            return work(self);
        }
        let own = WordCache::new(self.db.cache.limit);
        let cache = std::mem::replace(&mut self.db.cache, own);
        let scaled = std::mem::take(&mut self.db.scaled);
        let scale = self.db.local_scale;
        let done = work(self);
        self.db.cache = cache;
        self.db.scaled = scaled;
        self.db.local_scale = scale;
        done
    }
    /// Nothing is left of the words that were looked up until now.
    fn forget(&mut self) {
        self.db.cache.clear();
        self.db.scaled = HashMap::new();
        self.db.local_scale = 1.0;
    }
    fn cancelled(&self) -> bool {
        (self.request != 0 && self.given_up.load(Ordering::Relaxed) >= self.request)
            || self.diagnosis.overdue()
    }
    fn phrases(&self, arena: &[Node], mut id: usize, end: usize) -> Vec<(usize, String)> {
        let (mut pieces, mut end) = (Vec::new(), end);
        while id != 0 {
            let n = &arena[id];
            pieces.push(phrases::Piece {
                surface: &n.word,
                reading: end - n.start as usize,
                left: n.left,
                structural: n.structural,
            });
            end = n.start as usize;
            id = n.prev;
        }
        pieces.reverse();
        phrases::split(&pieces, &self.phrase_grammar)
    }
    /// Leaves out what cuts up a borrowed word that the best path knows.
    fn whole_words(
        &mut self,
        mut ids: Vec<usize>,
        arena: &[Node],
        reading: &[char],
    ) -> Result<Vec<usize>, String> {
        let pieces = |mut id: usize| {
            let (mut found, mut end) = (Vec::new(), reading.len());
            while id != 0 {
                let node = &arena[id];
                found.push(Piece {
                    start: node.start as usize,
                    end,
                    surface: &node.word,
                    cost: node.score - arena[node.prev].score,
                    known: node.structural == 0,
                });
                (end, id) = (node.start as usize, node.prev);
            }
            found.reverse();
            found
        };
        let words = ids.first().map(|id| patchwork::borrowed(&pieces(*id)));
        let words = words.unwrap_or_default();
        if words.is_empty() {
            return Ok(ids);
        }
        let mut known = Vec::new();
        for word in &words {
            let key: String = reading[word.start..word.end].iter().collect();
            known.push((word.start, word.end, self.db.words(&key)?));
        }
        let spelled = |start, end, text: &str| {
            known.iter().any(|(s, e, found)| {
                (*s, *e) == (start, end) && found.words.iter().any(|w| &*w.surface == text)
            })
        };
        ids.retain(|id| !patchwork::cuts(&pieces(*id), &words, spelled));
        Ok(ids)
    }
    fn connection(&self, right: u16, left: u16) -> f64 {
        assert!(
            (right as usize) < self.width && (left as usize) < self.height,
            "Invalid matrix context"
        );
        self.matrix
            .cost(right as usize + self.width * left as usize)
    }
    fn score(&self, features: &Features) -> f64 {
        features.iter().zip(self.weights).map(|(a, b)| a * b).sum()
    }
    fn prune(&self, ids: Vec<usize>, arena: &[Node], finals: bool, reading: &[char]) -> Vec<usize> {
        match self.exactness {
            // The end is narrowed only once it is complete, so that the search can
            // still skip paths that a full pool already beats.
            Exactness::Beam if finals => self.prune_beam(ids, arena, finals),
            Exactness::Beam => self.narrowed(self.prune_beam(ids, arena, finals), arena, finals),
            Exactness::Reference(k) => self.prune_exactly(ids, arena, finals, k, reading),
            #[cfg(test)]
            Exactness::Every(k) => reference::every(ids, arena, finals, k),
        }
    }
    fn prune_beam(&self, ids: Vec<usize>, arena: &[Node], finals: bool) -> Vec<usize> {
        let mut ordered: Vec<(f64, usize)> = ids.iter().map(|id| (arena[*id].score, *id)).collect();
        ordered.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        // A hash only selects a collision bucket. Exact rendered surfaces decide
        // identity; right/word/history retain all future-score dependencies.
        let mut groups: FastMap<(u64, u16, u32, u32, u64), Vec<usize>> = FastMap::default();
        let mut output = Vec::new();
        for (_, id) in ordered {
            let n = &arena[id];
            let key = (
                n.hash,
                if finals { 0 } else { n.right },
                if finals || self.weights[4] == 0.0 {
                    0
                } else {
                    n.last
                },
                if finals || self.weights[8] == 0.0 {
                    0
                } else if let Some(model) = &self.semantic {
                    model.label(n.content_last) as u32
                } else {
                    n.content_last
                },
                if self.diverse_beam && !finals {
                    n.meaning
                } else {
                    0
                },
            );
            let bucket = groups.entry(key).or_default();
            let same = |other: &usize| {
                let p = &arena[*other];
                (p.prev == n.prev && p.word == n.word) || same_text(arena, *other, id)
            };
            if bucket.iter().any(same) {
                continue;
            }
            bucket.push(id);
            output.push(id);
            if !self.diverse_beam && output.len() == if finals { self.pool } else { self.beam } {
                break;
            }
        }
        if self.diverse_beam {
            diverse_prefixes(output, if finals { self.pool } else { self.beam }, |i| {
                arena[i].meaning
            })
        } else {
            output
        }
    }
    fn candidates(
        &mut self,
        input: &str,
        limit: usize,
    ) -> Result<(Vec<String>, Vec<Alternative>), String> {
        let (surfaces, alternatives) = self.candidate_paths(input, limit)?;
        let surfaces = finish::with_added(surfaces, &normalize(input), limit);
        Ok((surfaces, alternatives))
    }
    /// Use the weights for a reading of this length, which is returned.
    fn weigh(&mut self, normalized: &str) -> usize {
        let size = normalized
            .chars()
            .filter(|c| ('ぁ'..='ヿ').contains(c))
            .count();
        self.weights = if size <= self.short_length {
            self.short_weights.unwrap_or(self.base_weights)
        } else {
            self.base_weights
        };
        self.db.set_local_size(size);
        size
    }
    fn candidate_paths(
        &mut self,
        input: &str,
        limit: usize,
    ) -> Result<(Vec<String>, Vec<Alternative>), String> {
        let normalized = normalize(input);
        let size = self.weigh(&normalized);
        self.diagnosis.unknown_runs = self.unknown_runs;
        if let Some(threshold) = self.unknown_threshold {
            let previous = self.unknown_runs;
            self.unknown_runs = false;
            let baseline = self.search(input, limit);
            self.unknown_runs = previous;
            let baseline = baseline?;
            let whole_kana = normalized
                .chars()
                .all(|c| ('ぁ'..='ゖ').contains(&c) || c == 'ー');
            let unfamiliar = (4..=8).contains(&size)
                && whole_kana
                && self.db.words(&normalized)?.words.is_empty();
            if unfamiliar
                && baseline
                    .1
                    .first()
                    .is_some_and(|a| a.score / size as f64 > threshold)
            {
                self.unknown_runs = true;
                let result = self.search(input, limit);
                self.unknown_runs = previous;
                self.diagnosis.unknown_runs = true;
                return result;
            }
            Ok(baseline)
        } else {
            self.search(input, limit)
        }
    }
    /// One long text must not leave its room behind, but taking and returning it
    /// for every search would make the allocator hold on to even more.
    fn keep(&mut self, mut arena: Vec<Node>) {
        arena.clear();
        arena.shrink_to(KEPT_NODES);
        self.arena = arena;
    }
    /// Text that needs too much room is searched again with fewer possibilities
    /// at a time, which finds a slightly worse answer instead of none.
    /// Every word that may begin at `pos`: from the dictionary, at most
    /// `homophones` for each reading, then letters, numbers and kana as they are.
    fn edges(
        &mut self,
        chars: &[char],
        pos: usize,
        homophones: usize,
    ) -> Result<Vec<(usize, Word)>, String> {
        if let Some(given) = &self.given_edges {
            let found = given.get(pos).map(Vec::as_slice).unwrap_or(&[]);
            return Ok(found
                .iter()
                .filter(|e| e.rank < homophones && (self.unknown_runs || !e.unknown))
                .map(|e| (e.end, e.word.clone()))
                .collect());
        }
        let mut key = String::new();
        let mut edges = Vec::new();
        for (end, c) in chars.iter().enumerate().skip(pos).take(64) {
            key.push(*c);
            let found = self.db.words(&key)?;
            for w in found.words.iter().take(homophones) {
                if w.left as usize >= self.height || w.right as usize >= self.width {
                    return Err("Dictionary ID out of matrix bounds".into());
                }
                edges.push((end + 1, w.clone()));
            }
            if !found.more {
                break;
            }
        }
        let c = chars[pos];
        let kana = ('ぁ'..='ヿ').contains(&c);
        if self.unknown_runs && ('ぁ'..='ゖ').contains(&c) {
            let mut end = pos + 1;
            while end < chars.len()
                && end - pos < 64
                && (('ぁ'..='ゖ').contains(&chars[end]) || chars[end] == 'ー')
            {
                end += 1;
            }
            if end - pos >= 2 {
                let text: String = chars[pos..end].iter().collect();
                let katakana: String = text
                    .chars()
                    .map(|c| {
                        if ('ぁ'..='ゖ').contains(&c) {
                            char::from_u32(c as u32 + 96).unwrap()
                        } else {
                            c
                        }
                    })
                    .collect();
                for surface in [text, katakana] {
                    edges.push((
                        end,
                        Word {
                            surface: Arc::from(surface),
                            left: 0,
                            right: 0,
                            lexical: 8.0 + 1.5 * (end - pos) as f64,
                            prior: 0.0,
                            kana: 0.0,
                            word_id: 0,
                            structural: 1,
                        },
                    ));
                }
            }
        }
        edges.push((
            pos + 1,
            Word {
                surface: Arc::from(c.to_string()),
                left: 0,
                right: 0,
                lexical: if kana { 20.0 } else { 0.1 },
                prior: 0.0,
                kana: 0.0,
                word_id: 0,
                structural: if kana { 1 } else { 2 },
            },
        ));
        if c.is_ascii_alphanumeric() {
            let mut end = pos + 1;
            while end < chars.len()
                && (chars[end].is_ascii_alphanumeric() || "._-".contains(chars[end]))
            {
                end += 1;
            }
            if end > pos + 1 {
                edges.push((
                    end,
                    Word {
                        surface: Arc::from(chars[pos..end].iter().collect::<String>()),
                        left: 0,
                        right: 0,
                        lexical: 0.1,
                        prior: 0.0,
                        kana: 0.0,
                        word_id: 0,
                        structural: 2,
                    },
                ));
            }
        }
        if is_digit(c) {
            let mut end = pos + 1;
            while end < chars.len() && is_digit(chars[end]) {
                end += 1;
            }
            if let Some(number) = &self.number {
                let mut word = number.clone();
                word.surface = Arc::from(chars[pos..end].iter().collect::<String>());
                word.lexical = 1.0;
                word.prior = 0.0;
                word.word_id = 0;
                word.structural = 3;
                edges.push((end, word));
            }
        }
        Ok(edges)
    }
    fn search(
        &mut self,
        input: &str,
        limit: usize,
    ) -> Result<(Vec<String>, Vec<Alternative>), String> {
        let (beam, homophones) = (self.beam, self.homophones);
        self.narrowings.set(0);
        self.widened = false;
        let mut result = self.search_once(input, limit);
        // A narrowed beam that leaves too few candidates searches again, once,
        // with the fixed beam.
        if self.narrowings.get() > 0
            && result.is_ok()
            && self.diagnosis.finals < self.adaptive.pool_floor
        {
            let adaptive = std::mem::take(&mut self.adaptive);
            self.widened = true;
            result = self.search_once(input, limit);
            self.adaptive = adaptive;
        }
        // The reference says that it ran out of room instead of answering otherwise.
        while self.exactness == Exactness::Beam
            && self.beam > 8
            && result.as_ref().is_err_and(|e| e == TOO_LARGE)
        {
            self.beam /= 4;
            self.homophones = self.homophones.min(100);
            result = self.search_once(input, limit);
        }
        self.diagnosis.reduced = self.beam != beam;
        (self.beam, self.homophones) = (beam, homophones);
        result
    }
    fn search_once(
        &mut self,
        input: &str,
        limit: usize,
    ) -> Result<(Vec<String>, Vec<Alternative>), String> {
        let reading = normalize(input);
        let chars: Vec<char> = reading.chars().collect();
        if chars.is_empty()
            || chars.len() > 256
            || reading.contains('\0')
            || !(1..=100).contains(&limit)
        {
            return Err("Invalid input".into());
        }
        let mut arena = std::mem::take(&mut self.arena);
        arena.clear();
        arena.push(Node {
            prev: 0,
            word: Arc::from(""),
            start: 0,
            left: 0,
            structural: 0,
            features: [0.0; 9],
            score: 0.0,
            right: 0,
            last: 0,
            content_last: 0,
            meaning: 14695981039346656037,
            history: [0, 0],
            hash: 14695981039346656037,
            numeral: false,
            counter: false,
        });
        let mut at = vec![Vec::new(); chars.len() + 1];
        at[0].push(0);
        let mut limits = vec![f64::INFINITY; chars.len() + 1];
        // For the cutoff: the best score made at each place, and how many paths reached it.
        let cutoff = self.cutoff();
        let mut bests = vec![f64::INFINITY; chars.len() + 1];
        let mut reached = vec![0usize; chars.len() + 1];
        let exact = self.exactness != Exactness::Beam;
        let mut exact_threshold = vec![reference::FIRST_PRUNE; chars.len() + 1];
        let mut next_collection = 200000;
        for pos in 0..chars.len() {
            // One position is the most that is done after giving up.
            if self.cancelled() {
                self.keep(arena);
                return Err(CANCELLED.into());
            }
            let previous = self.prune(std::mem::take(&mut at[pos]), &arena, false, &chars);
            let homophones = self.homophones;
            let edges = self.edges(&chars, pos, homophones)?;
            let c = chars[pos];
            // Costs depend on a predecessor only through these few distinct states.
            let mut histories = Vec::new();
            let mut lasts = Vec::new();
            let mut content_lasts = Vec::new();
            let mut history_slots = FastMap::default();
            let mut last_slots = FastMap::default();
            let mut content_slots = FastMap::default();
            let states: Vec<[usize; 3]> = previous
                .iter()
                .map(|id| {
                    let n = &arena[*id];
                    [
                        slot(&mut history_slots, &mut histories, n.history),
                        slot(&mut last_slots, &mut lasts, n.last),
                        slot(&mut content_slots, &mut content_lasts, n.content_last),
                    ]
                })
                .collect();
            // The end-of-text cost applies only to edges reaching the end, and one
            // surface can span different reading lengths.
            let mut characters: FastMap<(Arc<str>, bool), Vec<CharacterCost>> = FastMap::default();
            let mut word_costs: Vec<f64> = Vec::new();
            let mut content_costs: Vec<f64> = Vec::new();
            let mut local: Vec<(f64, usize, usize, Features)> = Vec::new();
            let spelled_digits: Vec<bool> = previous
                .iter()
                .map(|id| *id != 0 && after_digit(&arena[*id], &chars))
                .collect();
            let typed_before = !is_digit(c) && pos > 0 && is_digit(chars[pos - 1]);
            // Only when a diagnosis holds the search to one spelling.
            let spelled = self.diagnosis.spelled(&previous, &arena);
            for (dest, mut w) in edges {
                let allowed = spelled
                    .as_ref()
                    .map(|s| self.diagnosis.allowed(s, &w.surface, dest == chars.len()));
                let typed_after = !is_digit(c) && dest < chars.len() && is_digit(chars[dest]);
                if continues_number(&w.surface, typed_before, typed_after) {
                    continue;
                }
                if (typed_before || typed_after)
                    && w.surface.chars().all(|c| numeral_digit(c).is_some())
                {
                    w.lexical += NUMERAL_BESIDE_NUMBER;
                }
                let finals = dest == chars.len();
                let text = (w.surface.clone(), finals);
                if !characters.contains_key(&text) {
                    let costs = histories
                        .iter()
                        .map(|history| match &self.language {
                            Some(m) => {
                                let (next, cost) = m.advance(*history, &w.surface);
                                (next, cost, if finals { m.next(next, 0) } else { 0.0 })
                            }
                            None => ([0, 0], 0.0, 0.0),
                        })
                        .collect();
                    characters.insert(text.clone(), costs);
                }
                let character_costs = &characters[&text];
                word_costs.clear();
                word_costs.extend(lasts.iter().map(|last| {
                    self.words
                        .as_ref()
                        .map(|m| m.cost(*last, w.word_id))
                        .unwrap_or(0.0)
                }));
                let kanji = w
                    .surface
                    .chars()
                    .filter(|c| ('\u{3400}'..='\u{9fff}').contains(c))
                    .count() as f64;
                let is_content = w.word_id != 0 && self.content_lefts.contains(&w.left);
                let label = match &self.semantic {
                    Some(m) => m.label(w.word_id) as u32,
                    None => w.word_id,
                };
                let scores_content = is_content && (self.semantic.is_none() || label != 0);
                content_costs.clear();
                if scores_content {
                    content_costs.extend(content_lasts.iter().map(|last| {
                        match (&self.semantic, &self.content) {
                            (Some(m), _) => m.cost(*last, w.word_id),
                            (None, Some(m)) => m.cost(*last, w.word_id),
                            (None, None) => 0.0,
                        }
                    }));
                }
                let numeral = self.number_grammar.numbers.contains(&w.left)
                    && w.surface
                        .chars()
                        .all(|c| numeral_digit(c).is_some() || "十拾百千万億兆".contains(c));
                let counter = self.number_grammar.counters.contains(&w.left);
                let beside_digit = if !is_digit(c) && is_one_digit(&w.surface) {
                    SPELLED_DIGITS
                } else if counter || w.structural != 0 {
                    0.0
                } else {
                    DIGIT_WITHOUT_COUNTER
                };
                let limit = limits[dest];
                // Inside the reading, once the floor has reached this place, a path
                // beyond the best one made here so far plus the margin is not made.
                let cut = match cutoff {
                    Some((margin, floor)) if !finals && reached[dest] >= floor => {
                        bests[dest] + margin
                    }
                    _ => f64::INFINITY,
                };
                local.clear();
                let mut cut_off = false;
                for (index, (id, state)) in previous.iter().zip(&states).enumerate() {
                    let n = &arena[*id];
                    let (_, char_cost, end_cost) = character_costs[state[0]];
                    // Keep this order of additions: it fixes rounding and ties.
                    let mut f = n.features;
                    f[0] += w.lexical;
                    if spelled_digits[index] {
                        f[0] += beside_digit;
                    }
                    f[1] += if w.structural == 1 || w.structural == 2 {
                        0.0
                    } else {
                        self.connection(n.right, w.left)
                    };
                    f[2] += w.prior;
                    if w.kana != 0.0 && !kana::is_usual(&n.word, &w.surface) {
                        f[2] += w.kana;
                    }
                    f[3] += char_cost;
                    f[4] += word_costs[state[1]];
                    f[5] += if w.structural == 2 { 0.0 } else { 1.0 };
                    f[6] += kanji;
                    f[7] += if w.structural == 1 { 1.0 } else { 0.0 };
                    if scores_content {
                        f[8] += content_costs[state[2]];
                    }
                    if finals {
                        let right = if w.structural == 2 { n.right } else { w.right };
                        f[1] += self.connection(right, 0);
                        if self.language.is_some() {
                            f[3] += end_cost;
                        }
                    }
                    let score = self.score(&f);
                    if score < limit {
                        if score <= cut {
                            local.push((score, *id, index, f));
                        } else {
                            cut_off = true;
                        }
                    }
                }
                if let Some(allowed) = &allowed {
                    local.retain(|(_, _, index, _)| allowed[*index]);
                }
                local.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                // At most pool distinct prefixes can contribute to the requested
                // N-best final surfaces for this fixed edge.
                let mut distinct = if exact { usize::MAX } else { self.pool }.min(local.len());
                if let (Some((margin, floor)), false, Some(first)) = (cutoff, finals, local.first())
                {
                    // This edge's own best can lower the cutoff for the rest of it.
                    bests[dest] = bests[dest].min(first.0);
                    let free = floor.saturating_sub(reached[dest]).min(distinct);
                    let beyond = local[free..distinct]
                        .iter()
                        .position(|p| p.0 > bests[dest] + margin);
                    if let Some(beyond) = beyond {
                        distinct = free + beyond;
                        cut_off = true;
                    }
                    reached[dest] += distinct;
                }
                // Too few at the end then searches again with the fixed beam, as
                // after narrowing.
                if cut_off {
                    self.narrowings.set(self.narrowings.get() + 1);
                }
                for (score, id, index, features) in local.iter().take(distinct) {
                    let n = &arena[*id];
                    let node = Node {
                        prev: *id,
                        word: w.surface.clone(),
                        start: pos as u16,
                        left: w.left,
                        structural: w.structural,
                        features: *features,
                        score: *score,
                        right: if w.structural == 2 { n.right } else { w.right },
                        last: if w.word_id == 0 { n.last } else { w.word_id },
                        content_last: if scores_content {
                            w.word_id
                        } else {
                            n.content_last
                        },
                        meaning: if is_content && label != 0 {
                            n.meaning.wrapping_mul(1099511628211) ^ label as u64
                        } else {
                            n.meaning
                        },
                        history: character_costs[states[*index][0]].0,
                        hash: text_hash(n.hash, &w.surface),
                        numeral,
                        counter,
                    };
                    arena.push(node);
                    at[dest].push(arena.len() - 1);
                }
                let capacity = if finals { self.pool } else { self.beam };
                let threshold = if exact {
                    exact_threshold[dest]
                } else if self.diverse_beam {
                    self.beam.max(self.pool) * 6
                } else {
                    capacity * 2
                };
                if at[dest].len() > threshold {
                    at[dest] = self.prune(std::mem::take(&mut at[dest]), &arena, finals, &chars);
                    // A full set of distinct, better paths already exists, so a
                    // later path at or beyond its worst score can never survive.
                    exact_threshold[dest] = reference::FIRST_PRUNE.max(at[dest].len() * 2);
                    if !exact && !self.diverse_beam && at[dest].len() == capacity {
                        limits[dest] = arena[at[dest][capacity - 1]].score;
                    }
                }
            }
            if arena.len() >= next_collection.min(self.nodes) {
                self.peak_nodes = self.peak_nodes.max(arena.len());
                collect_arena(&mut arena, &mut at);
                next_collection = 200000.max(arena.len() * 2);
                if arena.len() >= self.nodes {
                    return Err(TOO_LARGE.into());
                }
            }
        }
        let ids = self.prune(std::mem::take(&mut at[chars.len()]), &arena, true, &chars);
        self.diagnosis.finals = ids.len();
        let watched = self.diagnosis.watched(&ids, &arena);
        let ids = self.whole_words(ids, &arena, &chars)?;
        let whole = watched.map(|id| ids.contains(&id));
        let ids = without_lone_katakana(ids, &arena);
        if self.diagnosis.looking() {
            // Of the last search only: kana runs and a smaller beam search again.
            self.diagnosis.found = watched.map(|id| explain::Found {
                path: explain::path(&arena, id, &chars),
                whole_words: whole == Some(true),
                kept: ids.contains(&id),
            });
        }
        // After the rules, so that the ranker gets the floor of what they leave.
        let ids = self.narrowed(ids, &arena, true);
        let mut alternatives: Vec<Alternative> = ids
            .iter()
            .map(|id| Alternative {
                surface: rendered(&arena, *id),
                features: arena[*id].features,
                score: arena[*id].score,
                phrases: self.phrases(&arena, *id, chars.len()),
                words: self.paths.then(|| explain::steps(&arena, *id, &chars)),
                typed: None,
            })
            .collect();
        if self.numeric_aliases {
            let mut aliases = Vec::new();
            for (id, original) in ids.iter().zip(&alternatives) {
                if let Some(surface) = number_variant(&arena, *id) {
                    let mut f = original.features;
                    f[2] += 0.5;
                    if let Some(m) = &self.language {
                        let (h, c) = m.advance([0, 0], &surface);
                        f[3] = c + m.next(h, 0);
                    }
                    f[6] = surface
                        .chars()
                        .filter(|c| ('\u{3400}'..='\u{9fff}').contains(c))
                        .count() as f64;
                    aliases.push(Alternative {
                        phrases: phrases::respelled(&original.phrases, &surface)
                            .unwrap_or_default(),
                        surface,
                        features: f,
                        score: self.score(&f),
                        words: None,
                        typed: None,
                    });
                }
            }
            alternatives.extend(aliases);
            alternatives
                .sort_by(|a, b| a.score.total_cmp(&b.score).then(a.surface.cmp(&b.surface)));
            let mut seen = HashSet::new();
            alternatives.retain(|a| seen.insert(a.surface.clone()));
            alternatives.truncate(self.pool);
        }
        let mut result: Vec<String> = alternatives
            .iter()
            .map(|a| a.surface.nfc().collect())
            .collect();
        let mut seen = HashSet::new();
        result.retain(|s| seen.insert(s.clone()));
        result.truncate(100);
        let katakana: String = reading
            .chars()
            .map(|c| {
                if ('ぁ'..='ゖ').contains(&c) {
                    char::from_u32(c as u32 + 96).unwrap()
                } else {
                    c
                }
            })
            .collect();
        for (s, slot) in [(&reading, 9), (&katakana, 99)] {
            if let Some(i) = result.iter().position(|v| v == s) {
                if i <= slot {
                    continue;
                }
                result.remove(i);
            }
            result.insert(slot.min(result.len()), s.clone());
        }
        result.truncate(limit);
        self.peak_nodes = self.peak_nodes.max(arena.len());
        self.keep(arena);
        Ok((result, alternatives))
    }
}
#[cfg(test)]
mod tests {
    use super::protocol::requests;
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::{ffi::c_int, io};
    extern "C" {
        fn sqlite3_exec(
            db: *mut c_void,
            sql: *const c_char,
            cb: *mut c_void,
            arg: *mut c_void,
            error: *mut *mut c_char,
        ) -> c_int;
    }
    static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
    pub struct Fixture {
        pub path: std::path::PathBuf,
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
    pub fn dictionary() -> Fixture {
        fixture("INSERT INTO lexicon VALUES ('あ','亜',0,0,0,0,1),('あ','阿',0,0,1,0,2),('い','胃',0,0,0,0,3);")
    }
    pub fn fixture(sql: &str) -> Fixture {
        let path = std::env::temp_dir().join(format!(
            "corpus-ime-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::write(
            path.join("manifest.json"),
            b"{\"external_engine_assets_used\":false}",
        )
        .unwrap();
        let mut b = Vec::new();
        b.extend(2u16.to_le_bytes());
        b.extend(2u16.to_le_bytes());
        for cost in [0i16, 700, 1400, 2100] {
            b.extend(cost.to_le_bytes());
        }
        fs::write(path.join("matrix.bin"), b).unwrap();
        let name = CString::new(path.join("lexicon.sqlite3").to_str().unwrap()).unwrap();
        let mut db = std::ptr::null_mut();
        assert_eq!(
            unsafe { sqlite3_open_v2(name.as_ptr(), &mut db, 6, std::ptr::null()) },
            0
        );
        let schema=CString::new(format!("CREATE TABLE lexicon(reading TEXT,surface TEXT,left_id INT,right_id INT,lexical REAL,prior REAL,word_id INT,PRIMARY KEY(reading,surface,left_id,right_id)) WITHOUT ROWID;{sql}")).unwrap();
        assert_eq!(
            unsafe {
                sqlite3_exec(
                    db,
                    schema.as_ptr(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            },
            0
        );
        unsafe {
            sqlite3_close(db);
        }
        Fixture { path }
    }
    pub fn weights() -> Features {
        [1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
    }
    #[test]
    fn path_text_comparison_ignores_word_boundaries() {
        let mut arena = Vec::new();
        for (prev, word) in [
            (0, ""),
            (0, "東"),
            (1, "京都"),
            (0, "東京"),
            (3, "都"),
            (3, "部"),
            (1, "都"),
        ] {
            arena.push(Node {
                start: 0,
                left: 0,
                structural: 0,
                prev,
                word: Arc::from(word),
                features: [0.0; 9],
                score: 0.0,
                right: 0,
                last: 0,
                content_last: 0,
                meaning: 0,
                history: [0, 0],
                hash: 0,
                numeral: false,
                counter: false,
            });
        }
        for a in 0..arena.len() {
            for b in 0..arena.len() {
                assert_eq!(
                    same_text(&arena, a, b),
                    rendered(&arena, a) == rendered(&arena, b),
                    "{a} {b}"
                );
            }
        }
        assert!(same_text(&arena, 2, 4));
    }
    #[test]
    fn nfc_and_katakana_keep_ascii_and_symbols() {
        assert_eq!(normalize("カ\u{3099}A？😀"), "がA？😀");
    }
    #[test]
    fn diversity_keeps_global_head_and_alternative_histories_in_score_order() {
        assert_eq!(
            diverse_prefixes((0..40).collect(), 8, |i| (i / 10) as u64),
            vec![0, 1, 2, 3, 4, 5, 10, 20]
        );
        assert_eq!(
            diverse_prefixes((0..40).collect(), 8, |_| 1),
            (0..8).collect::<Vec<_>>()
        );
        assert_eq!(
            diverse_prefixes(vec![4, 2, 9], 8, |i| i as u64),
            vec![4, 2, 9]
        );
    }
    #[test]
    fn semantic_model_rejects_corruption_and_ignores_unknown_words() {
        let f = fixture("");
        let path = f.path.join("semantic.bin");
        let mut bytes = b"ORESEM7\0".to_vec();
        bytes.extend(3u32.to_le_bytes());
        bytes.extend(2u32.to_le_bytes());
        bytes.extend(2u32.to_le_bytes());
        for label in [0u16, 1, 2] {
            bytes.extend(label.to_le_bytes());
        }
        for value in [0f32, 0., 0., 0., -1., 2., 0., 3., -2.] {
            bytes.extend(value.to_le_bytes());
        }
        fs::write(&path, &bytes).unwrap();
        let model = SemanticModel::open(&path).unwrap();
        assert_eq!(model.cost(1, 2), 2.0);
        assert_eq!(model.cost(2, 1), 3.0);
        assert_eq!(model.cost(1, 999), 0.0);
        let mut broken = bytes.clone();
        broken[22..24].copy_from_slice(&3u16.to_le_bytes());
        fs::write(&path, broken).unwrap();
        assert!(SemanticModel::open(&path).is_err());
        let mut broken = bytes.clone();
        broken[26..30].copy_from_slice(&f32::NAN.to_le_bytes());
        fs::write(&path, broken).unwrap();
        assert!(SemanticModel::open(&path).is_err());
        fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
        assert!(SemanticModel::open(&path).is_err());
    }
    #[test]
    fn semantic_context_crosses_noncontent_words() {
        let f = fixture("INSERT INTO lexicon VALUES ('あ','亜',1,0,0,0,1),('あ','阿',1,0,0,0,2),('の','の',0,0,0,0,3),('い','伊',1,0,0,0,4);");
        let mut e = Engine::open(&f.path, weights(), 32, 100).unwrap();
        e.content_lefts.insert(1);
        e.semantic = Some(SemanticModel {
            labels: vec![0, 1, 2, 0, 1],
            costs: vec![0., 0., 0., 0., -2., 2., 0., 2., -2.],
            width: 3,
        });
        e.base_weights[8] = 1.0;
        let (_, alternatives) = e.candidates("あのい", 100).unwrap();
        let cost = |s: &str| {
            alternatives
                .iter()
                .find(|a| a.surface == s)
                .unwrap()
                .features[8]
        };
        assert_eq!(cost("亜の伊"), -2.0);
        assert_eq!(cost("阿の伊"), 2.0);
    }
    #[test]
    fn uni_matrix_orientation_and_scale() {
        let f = fixture("");
        let e = Engine::open(&f.path, weights(), 32, 100).unwrap();
        assert_eq!(e.connection(1, 0), 1.0);
        assert_eq!(e.connection(0, 1), 2.0);
    }
    #[test]
    fn lexical_priors_and_eos_are_both_applied() {
        let f =
            fixture("INSERT INTO lexicon VALUES ('あ','亜',0,1,0,0,1),('あ','阿',0,0,0.5,0,2);");
        let mut e = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let (v, _) = e.candidates("あ", 100).unwrap();
        assert_eq!(v[0], "阿");
    }
    #[test]
    fn borrowed_words_are_not_cut_up() {
        let f = fixture(
            "INSERT INTO lexicon VALUES ('げーと','ゲート',0,0,1,0,1),('げー','ゲー',0,0,10,0,2),('と','都',0,0,15,0,3),('と','と',0,0,1,0,4),
             ('ぱんや','パンヤ',0,0,9,0,5),('ぱん','パン',0,0,2,0,6),('や','屋',0,0,2,0,7),('や','野',0,0,3,0,8),('はぶらし','ハブラシ',0,0,1,0,9),('はぶらし','歯ブラシ',0,0,40,0,10);",
        );
        let mut e = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let mut found = |reading| e.candidates(reading, 100).unwrap().0;
        let gate = found("げーと");
        assert_eq!(gate[0], "ゲート");
        assert!(!gate.contains(&"ゲー都".into()));
        assert!(gate.contains(&"げーと".into()));
        // The best path is not one word in katakana.
        let baker = found("ぱんや");
        assert_eq!(baker[0], "パン屋");
        assert!(baker.contains(&"パン野".into()) && baker.contains(&"パンヤ".into()));
        assert!(found("はぶらし").contains(&"歯ブラシ".into()));
    }
    #[test]
    fn every_limit_is_a_prefix_and_literals_survive() {
        let f = fixture("INSERT INTO lexicon VALUES ('あ','亜',0,0,1,0,1),('あ','阿',0,0,2,0,2);");
        let mut e = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let full = e.candidates("あ", 100).unwrap().0;
        assert!(full.contains(&"あ".into()) && full.contains(&"ア".into()));
        for limit in 1..=100 {
            assert_eq!(
                e.candidates("あ", limit).unwrap().0,
                full.iter().take(limit).cloned().collect::<Vec<_>>()
            );
        }
    }
    #[test]
    fn end_cost_applies_when_one_surface_spans_two_reading_lengths() {
        let f = fixture(
            "INSERT INTO lexicon VALUES ('あ','亜',0,0,1,0,1),('ああ','亜',0,0,1,0,2),('ああ','阿',0,0,1,0,3);",
        );
        let mut model = b"ORELM3\0\0".to_vec();
        for size in [2u32, 0, 0] {
            model.extend(size.to_le_bytes());
        }
        model.extend(10f64.to_le_bytes());
        for (key, cost) in [(0u64, 3f32), ('亜' as u64, 2.0)] {
            model.extend(key.to_le_bytes());
            model.extend(cost.to_le_bytes());
        }
        let path = f.path.join("context.bin");
        fs::write(&path, model).unwrap();
        let mut e = Engine::open(&f.path, weights(), 32, 100).unwrap();
        e.language = Some(LanguageModel::open(&path).unwrap());
        let alternatives = e.candidates("ああ", 100).unwrap().1;
        assert!(alternatives.iter().any(|a| a.surface == "亜"));
        for a in alternatives {
            let expected = e.language.as_ref().unwrap().costs(&a.surface)[1];
            assert!((a.features[3] - expected).abs() < 1e-8, "{}", a.surface);
        }
    }
    #[test]
    fn sqlite_error_path_resets_binding() {
        let f =
            fixture("INSERT INTO lexicon VALUES ('あ','亜',0,0,1,0,1),('い','伊',65536,0,1,0,2);");
        let mut db = Database::open(&f.path.join("lexicon.sqlite3")).unwrap();
        assert!(db.words("い").is_err());
        assert_eq!(db.words("あ").unwrap().words[0].surface.as_ref(), "亜");
    }
    #[test]
    fn local_costs_change_only_the_words_they_name_and_paths_are_told() {
        let f = dictionary();
        let table = f.path.join("local-costs.json");
        fs::write(
            &table,
            "{\"format\":\"oreoreime-local-costs-1\",\"words\":[[\"あ\",\"亜\",0,2.0]]}",
        )
        .unwrap();
        let args = |more: &[&str]| -> Vec<String> {
            let mut v = vec![
                "--dictionary".to_string(),
                f.path.to_string_lossy().into(),
                "--weights".into(),
                "[1,1,0,0,0,0,0,0,0]".into(),
            ];
            v.extend(more.iter().map(|s| s.to_string()));
            v
        };
        let mut plain = options::open(&args(&[])).unwrap();
        let (before, _) = plain.candidates("あい", 100).unwrap();
        assert_eq!(before[0], "亜胃");
        let mut learned =
            options::open(&args(&["--local-costs", table.to_str().unwrap()])).unwrap();
        let (after, alternatives) = learned.candidates("あい", 100).unwrap();
        assert_eq!(after[0], "阿胃");
        assert!(alternatives.iter().all(|a| a.words.is_none()));
        learned.paths = true;
        let (_, alternatives) = learned.candidates("あい", 100).unwrap();
        let words = alternatives[0].words.as_ref().unwrap();
        assert_eq!(words[0], ("あ".into(), "阿".into(), 0, 0));
        assert_eq!(words[1].1, "胃");
        fs::write(
            &table,
            "{\"format\":\"oreoreime-local-costs-1\",\"words\":[[\"あ\",\"亜\",0,99]]}",
        )
        .unwrap();
        assert!(options::open(&args(&["--local-costs", table.to_str().unwrap()])).is_err());
    }
    #[test]
    fn proper_nouns_join_the_search_after_the_words_of_their_reading() {
        let f = fixture(
            "INSERT INTO lexicon VALUES ('あ','亜',0,0,0,0,1),('ぐーぐる','グーグル',1,1,4,0,2),\
             ('さとう','佐藤',0,1,5,0,3),('たろう','太郎',1,0,5,0,4);",
        );
        let table = f.path.join("entries.tsv");
        fs::write(
            &table,
            "# oreoreime-proper-nouns-1\nあ\t婀\twork\t0\nさとうたろう\t佐藤太朗\tperson\t2\n",
        )
        .unwrap();
        let args = |more: &[&str]| -> Vec<String> {
            let mut v = vec![
                "--dictionary".to_string(),
                f.path.to_string_lossy().into(),
                "--weights".into(),
                "[1,1,0,0,0,0,0,0,0]".into(),
            ];
            v.extend(more.iter().map(|s| s.to_string()));
            v
        };
        let mut plain = options::open(&args(&[])).unwrap();
        let (before, _) = plain.candidates("さとうたろう", 100).unwrap();
        assert!(!before.iter().any(|c| c == "佐藤太朗"));
        let mut named = options::open(&args(&["--proper-nouns", table.to_str().unwrap()])).unwrap();
        let (after, _) = named.candidates("さとうたろう", 100).unwrap();
        assert_eq!(after[0], "佐藤太朗");
        let found = named.db.words("さとうたろう").unwrap();
        // The left context of the family name, the right one of the given name.
        assert_eq!((found.words[0].left, found.words[0].right), (0, 0));
        assert_eq!(found.words[0].word_id, 4);
        assert!(named.db.words("さとう").unwrap().more);
        let (single, _) = named.candidates("あ", 100).unwrap();
        assert_eq!(&single[..2], ["亜", "婀"]);
        let lexical: Vec<f64> = named
            .db
            .words("あ")
            .unwrap()
            .words
            .iter()
            .map(|w| w.lexical)
            .collect();
        assert_eq!(lexical, [0.0, 1.5]);
        // Without the grammar that the dictionary lends, nothing is added.
        let bare = dictionary();
        let mut without = vec![
            "--dictionary".to_string(),
            bare.path.to_string_lossy().into(),
        ];
        without.extend(["--proper-nouns".to_string(), table.to_string_lossy().into()]);
        assert!(options::open(&without).is_err());
        fs::write(
            &table,
            "# oreoreime-proper-nouns-1\nさとう\t佐藤\tthing\t2\n",
        )
        .unwrap();
        assert!(options::open(&args(&["--proper-nouns", table.to_str().unwrap()])).is_err());
    }
    /// All that the look-ups have left: the two halves with what is in them, the
    /// size, the corrected words, and how much they were corrected.
    pub fn left(e: &Engine) -> String {
        let names = |words: &HashMap<String, Arc<Lookup>>| {
            let mut names: Vec<String> = words.keys().cloned().collect();
            names.sort();
            names
        };
        let (db, cache) = (&e.db, &e.db.cache);
        let halves = (names(&cache.newer), names(&cache.older), cache.size);
        format!("{halves:?} {:?} {}", names(&db.scaled), db.local_scale)
    }
    #[test]
    fn protected_and_private_input_leaves_no_words() {
        let f = dictionary();
        let table = f.path.join("local-costs.json");
        let words =
            r#"{"format":"oreoreime-local-costs-1","words":[["あ","亜",0,2.0],["い","胃",0,1.0]]}"#;
        fs::write(&table, words).unwrap();
        let settings = |engine: &str| {
            let args = [
                "--dictionary",
                f.path.to_str().unwrap(),
                "--weights",
                "[1,1,0,0,0,0,0,0,0]",
                "--local-costs",
                table.to_str().unwrap(),
                "--engine",
                engine,
            ];
            args.map(str::to_owned)
        };
        for name in ["v1", "v2"] {
            let mut e = options::open(&settings(name)).unwrap();
            let ask = |e: &mut Engine, asked: &str, mark: &str| {
                let request = format!(r#"{{"limit":9,"engine":"{name}",{asked}{mark}}}"#);
                let request = serde_json::from_str(&request).unwrap();
                let mut found = protocol::respond(e, request, true).unwrap();
                found.as_object_mut().unwrap().remove("searchMilliseconds");
                if let Some(explanation) = found["explanation"].as_object_mut() {
                    explanation.remove("milliseconds");
                }
                found
            };
            ask(&mut e, r#""reading":"い""#, "");
            // What was used before stays, in the half where it was.
            e.db.cache.older = std::mem::take(&mut e.db.cache.newer);
            let before = left(&e);
            assert!(before.contains('い') && !before.contains('あ'), "{before}");
            let asked = [
                r#""reading":"いあ""#,
                r#""reading":"いあ","final":true"#,
                r#""reading":"い","among":["あ"]"#,
                r#""reading":"亜","written":true"#,
                r#""reading":"いあ","explain":"胃亜","paths":true"#,
            ];
            let mut marked = Vec::new();
            for asked in asked {
                for mark in [r#","protected":true"#, r#","private":true"#] {
                    marked.push(ask(&mut e, asked, mark));
                    assert_eq!(left(&e), before, "{name} {asked}{mark}");
                }
            }
            // Nor after one that fails or is given up.
            let wrong = r#"{"reading":"いあ","limit":0,"final":true,"private":true}"#;
            assert!(protocol::respond(&mut e, serde_json::from_str(wrong).unwrap(), true).is_err());
            e.given_up.store(7, Ordering::Relaxed);
            ask(&mut e, r#""reading":"いあ","id":7"#, r#","private":true"#);
            assert_eq!(left(&e), before, "{name}");
            // The mark changes no answer.
            for (asked, marked) in asked.iter().zip(marked.chunks(2)) {
                let plain = ask(&mut e, asked, "");
                assert!(marked.iter().all(|m| *m == plain), "{name} {asked}");
            }
            assert!(left(&e).contains('あ'));
            e.forget();
            assert!(!left(&e).contains('あ') && !left(&e).contains('い'));
            assert_eq!(e.db.cache.size, 0);
            let (asked, marked) = (asked[0], &marked[0]);
            assert_eq!(ask(&mut e, asked, ""), *marked, "{name}");
        }
    }
    #[test]
    fn local_costs_by_length_leave_short_readings_as_without_them() {
        let f = dictionary();
        let table = f.path.join("local-costs.json");
        fs::write(
            &table,
            "{\"format\":\"oreoreime-local-costs-1\",\"words\":[[\"あ\",\"亜\",0,2.0]]}",
        )
        .unwrap();
        let open = |more: &[&str]| {
            let mut v = vec![
                "--dictionary".to_string(),
                f.path.to_string_lossy().into(),
                "--weights".into(),
                "[1,1,0,0,0,0,0,0,0]".into(),
            ];
            v.extend(more.iter().map(|s| s.to_string()));
            options::open(&v)
        };
        let path = table.to_str().unwrap();
        let everything = |e: &mut Engine, input: &str| {
            let (surfaces, alternatives) = e.candidates(input, 100).unwrap();
            (surfaces, serde_json::to_string(&alternatives).unwrap())
        };
        let mut plain = open(&[]).unwrap();
        let mut full = open(&["--local-costs", path]).unwrap();
        // Settings that are 0 are the same as none.
        let mut zero = open(&[
            "--local-costs",
            path,
            "--local-costs-min-length",
            "0",
            "--local-costs-ramp",
            "0",
        ])
        .unwrap();
        let mut long = open(&["--local-costs", path, "--local-costs-min-length", "3"]).unwrap();
        for input in ["あい", "あいあい", "あい", "あいあいあ", "あ"] {
            let (expected, corrected) =
                (everything(&mut plain, input), everything(&mut full, input));
            assert_eq!(everything(&mut zero, input), corrected);
            let size = input.chars().count();
            // Below the length, exactly what the search finds without the table.
            let want = if size < 3 { &expected } else { &corrected };
            assert_eq!(&everything(&mut long, input), want, "{input}");
        }
        assert_eq!(everything(&mut full, "あい").0[0], "阿胃");
        // Comparing readings leaves the corrections out, and the next search has them again.
        let readings = ["あい".to_string(), "あいあい".into()];
        assert_eq!(plain.compare(&readings), full.compare(&readings));
        assert_eq!(everything(&mut full, "あい").0[0], "阿胃");
        // A quarter of the correction is not enough to make 亜 dearer than 阿.
        let mut ramp = open(&[
            "--local-costs",
            path,
            "--local-costs-min-length",
            "2",
            "--local-costs-ramp",
            "3",
        ])
        .unwrap();
        assert_eq!(everything(&mut ramp, "あい").0[0], "亜胃");
        for wrong in [
            vec!["--local-costs-min-length", "3"],
            vec!["--local-costs", path, "--local-costs-min-length", "-1"],
            vec!["--local-costs", path, "--local-costs-ramp", "65"],
        ] {
            assert!(open(&wrong).is_err(), "{wrong:?}");
        }
    }
    #[test]
    fn dictionary_ids_must_fit_selected_matrix() {
        let f = fixture("INSERT INTO lexicon VALUES ('あ','亜',3,0,1,0,1);");
        let mut e = Engine::open(&f.path, weights(), 32, 100).unwrap();
        assert!(e.candidates("あ", 100).is_err());
    }
    #[test]
    fn rejects_wrong_origin_marker_and_truncated_matrix() {
        let f = fixture("");
        fs::write(f.path.join("manifest.json"), b"{}").unwrap();
        assert!(Engine::open(&f.path, weights(), 32, 100).is_err());
        fs::write(
            f.path.join("manifest.json"),
            b"{\"external_engine_assets_used\":false}",
        )
        .unwrap();
        fs::write(f.path.join("matrix.bin"), [0, 0]).unwrap();
        assert!(Engine::open(&f.path, weights(), 32, 100).is_err());
    }
    #[test]
    fn readings_are_found_from_the_spelling() {
        let f = fixture("INSERT INTO lexicon VALUES('かんじ','漢字',1,1,1,0,1),('かんじ','感じ',1,1,1,0,2),('おとこじ','漢字',1,1,9,0,1),('を','を',1,1,1,0,3),('かく','書く',1,1,1,0,4);");
        let e = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let read = |text: &str| e.readings(text, 5).unwrap();
        assert_eq!(read("漢字を書く"), ["かんじをかく", "おとこじをかく"]);
        assert_eq!(e.readings("漢字", 1).unwrap(), ["かんじ"]);
        // Characters outside the dictionary stay as they are, except for kanji.
        assert_eq!(read("ABCを書く、カナ!")[0], "ABCをかく、かな!");
        assert!(read("鬱を書く").is_empty());
        for text in ["".to_owned(), "a\0".into(), "漢".repeat(101)] {
            assert!(e.readings(&text, 5).is_err());
        }
        assert!(e.readings("漢字", 0).is_err());
    }
    #[test]
    fn readings_are_compared_without_changing_conversion() {
        let f = fixture(
            "INSERT INTO lexicon VALUES ('かんじ','漢字',1,1,1,0,1),('かんじ','感じ',1,1,2,0,2);",
        );
        let mut e = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let before = e.candidates("かんじん", 100).unwrap().0;
        let found = e.compare(&["かんじん".into(), "かんじ".into()]).unwrap();
        assert_eq!((found.len(), found[1].0.as_str()), (2, "漢字"));
        assert!(found[1].1 < found[0].1);
        assert_eq!(e.candidates("かんじん", 100).unwrap().0, before);
        assert!(e.compare(&[]).is_err());
        assert!(e.compare(&["あ".repeat(25)]).is_err());
        assert!(e.compare(&vec!["あ".into(); 161]).is_err());
        assert!(e.compare(&["あ".into(), "".into()]).is_err());
        assert_eq!(e.candidates("かんじん", 100).unwrap().0, before);
    }
    #[test]
    fn the_cache_drops_its_older_half_and_keeps_what_is_used() {
        let word = |n: usize| Word {
            surface: Arc::from("語".repeat(n)),
            left: 0,
            right: 0,
            lexical: 0.0,
            prior: 0.0,
            kana: 0.0,
            word_id: 1,
            structural: 0,
        };
        let found = Arc::new(Lookup {
            words: vec![word(3); 4],
            more: false,
        });
        let one = WordCache::weight("k00", &found);
        let mut cache = WordCache::new(one * 20);
        for i in 0..200 {
            cache.insert(format!("k{i:02}"), found.clone());
            assert!(cache.get("k00").is_some());
            assert!(cache.size <= cache.limit / 2);
            assert!(cache.newer.len() + cache.older.len() <= 20);
        }
        assert!(cache.get("k199").is_some() && cache.get("k100").is_none());
        // One entry larger than everything is still usable.
        let large = Arc::new(Lookup {
            words: vec![word(3); 1000],
            more: false,
        });
        cache.insert("large".into(), large);
        assert!(cache.get("large").is_some() && cache.get("k199").is_some());
    }
    #[test]
    fn text_that_needs_too_much_room_gets_a_simpler_answer() {
        let mut sql = String::from("INSERT INTO lexicon VALUES ('あ','亜',0,0,0,0,1)");
        for i in 0..60 {
            sql += &format!(",('あ','亜{i}',{},{},{i},0,{})", i % 2, i % 2, i + 2);
        }
        let f = fixture(&(sql + ";"));
        let mut e = Engine::open(&f.path, weights(), 512, 512).unwrap();
        let text = "あ".repeat(12);
        let ordinary = e.candidates(&text, 10).unwrap().0;
        e.nodes = 20_000;
        let simple = e.candidates(&text, 10).unwrap().0;
        assert_eq!((simple[0].as_str(), e.beam), (ordinary[0].as_str(), 512));
        assert!(e.arena.is_empty() && e.arena.capacity() <= KEPT_NODES);
        e.nodes = 100;
        assert_eq!(e.candidates(&text, 10).err().unwrap(), TOO_LARGE);
        e.nodes = 1_000_000;
        assert_eq!(e.candidates(&text, 10).unwrap().0, ordinary);
    }
    #[test]
    fn a_request_given_up_stops_and_the_next_one_is_unchanged() {
        let f =
            fixture("INSERT INTO lexicon VALUES ('かん','漢',1,1,1,0,1),('じん','人',1,1,1,0,2);");
        let mut e = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let before = e.candidates("かんじん", 100).unwrap().0;
        e.request = 5;
        e.given_up.store(5, Ordering::Relaxed);
        assert_eq!(e.candidates("かんじん", 100).err().unwrap(), CANCELLED);
        let readings = ["かん".to_string(), "じん".to_string()];
        assert_eq!(e.compare(&readings).unwrap_err(), CANCELLED);
        // Earlier requests are given up too, later ones are not.
        e.request = 4;
        assert!(e.cancelled());
        e.request = 6;
        assert_eq!(e.candidates("かんじん", 100).unwrap().0, before);
    }
    #[test]
    fn giving_up_overtakes_the_requests_before_it() {
        let lines = "{\"reading\":\"あ\",\"limit\":1,\"id\":1}\n{\"cancel\":1}\n{\"cancel\":0}\n{\"reading\":\"い\",\"limit\":1}\n{\"cancel\":0,\"forget\":true}\nnonsense\n";
        let given_up = Arc::new(AtomicU64::new(0));
        let found: Vec<_> = requests(io::Cursor::new(lines), given_up.clone())
            .iter()
            .collect();
        assert_eq!(given_up.load(Ordering::Relaxed), 1);
        // To forget is noted in its turn.
        let asked = found.iter().map(|asked| match asked {
            Ok(protocol::Asked::Answer(request)) => Some(request.id),
            Ok(protocol::Asked::Forget) => Some(99),
            Err(_) => None,
        });
        assert_eq!(
            asked.collect::<Vec<_>>(),
            [Some(1), Some(0), Some(99), None]
        );
    }
    #[test]
    fn protocol_rejects_invalid_input_without_search() {
        let f = fixture("");
        let mut e = Engine::open(&f.path, weights(), 32, 100).unwrap();
        for s in ["".into(), "a\0".into(), "あ".repeat(257)] {
            assert!(e.candidates(&s, 100).is_err());
        }
        assert!(e.candidates("あ", 0).is_err());
        assert!(e.candidates("あ", 101).is_err());
    }
    #[test]
    fn word_association_uses_independent_counts() {
        let mut bytes = b"OREWORD5".to_vec();
        for value in [4u32, 1, 0, 100, 50, 1000] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend((1u64 << 32 | 2).to_le_bytes());
        bytes.extend(40u32.to_le_bytes());
        let f = fixture("");
        let path = f.path.join("words.bin");
        fs::write(&path, &bytes).unwrap();
        let m = WordModel::open(&path).unwrap();
        assert!(m.cost(1, 2) < m.cost(1, 3));
        assert_eq!(m.cost(0, 2), 0.0);
        assert_eq!(m.cost(1, 100), 0.0);
    }
    #[test]
    fn mapped_asymmetric_matrix_uses_correct_axis_and_signed_values() {
        let f = fixture("");
        let mut bytes = Vec::new();
        bytes.extend(3u16.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        for n in [-700i16, 0, 700, 1400, 2100, 2800] {
            bytes.extend(n.to_le_bytes());
        }
        fs::write(f.path.join("matrix.bin"), bytes).unwrap();
        let engine = Engine::open(&f.path, weights(), 32, 100).unwrap();
        assert_eq!(engine.connection(0, 0), -1.0);
        assert_eq!(engine.connection(2, 1), 4.0);
    }
    #[test]
    fn empty_surface_is_rejected_and_next_lookup_still_works() {
        let f = fixture("INSERT INTO lexicon VALUES ('あ','',0,0,1,0,1),('い','伊',0,0,1,0,2);");
        let mut db = Database::open(&f.path.join("lexicon.sqlite3")).unwrap();
        assert!(db.words("あ").is_err());
        assert_eq!(db.words("い").unwrap().words[0].surface.as_ref(), "伊");
    }
    #[test]
    fn numeral_parser_combines_units_instead_of_concatenating_digits() {
        for (source, target) in [
            ("二十", "20"),
            ("三千五百六", "3506"),
            ("二〇二六", "2026"),
            ("壱万弐千", "12000"),
            ("〇万", "0"),
            ("零百", "0"),
            (
                "一兆二千三百四十五億六千七百八十九万一千二百三十四",
                "1234567891234",
            ),
        ] {
            assert_eq!(arabic_number(source).as_deref(), Some(target));
        }
        for source in ["", "一万億", "二百百", "一郎"] {
            assert!(arabic_number(source).is_none());
        }
    }
    #[test]
    fn typed_numbers_do_not_grow() {
        let f = fixture(
            "INSERT INTO lexicon VALUES ('に','2',0,0,0,0,1),('に','②',0,0,0,0,2),('に','二',0,0,0,0,3),('に','に',0,0,8,0,4),('にわ','2話',0,0,0,0,5),('にわ','二羽',0,0,1,0,6),('まん','万',0,0,1,0,7),('し','四',0,0,1,0,8),('はんき','半期',0,0,1,0,9);",
        );
        let mut e = Engine::open(&f.path, weights(), 64, 100).unwrap();
        for (reading, right, wrong) in [
            ("20に", "20に", vec!["202", "20②"]),
            ("２０に", "２０に", vec!["２０2", "２０②"]),
            ("に3", "に3", vec!["23", "②3"]),
            ("20にわ", "20二羽", vec!["202話"]),
            ("5まん3", "5万3", vec![]),
            ("2しはんき", "2四半期", vec![]),
            ("に", "2", vec![]),
            ("にわ", "2話", vec![]),
        ] {
            let found = e.candidates(reading, 100).unwrap().0;
            assert!(found.iter().any(|s| s == right), "{reading}: {found:?}");
            assert!(
                found.iter().position(|s| s == right)
                    <= found
                        .iter()
                        .position(|s| s.contains('二') && s != right)
                        .or(Some(100)),
                "{reading}: {found:?}"
            );
            assert!(
                !found.iter().any(|s| wrong.contains(&s.as_str())),
                "{reading}: {found:?}"
            );
        }
    }
    #[test]
    fn numeral_aliases_require_counter_state_and_keep_original_surface() {
        let f=fixture("INSERT INTO lexicon VALUES ('に','二',0,0,1,0,1),('じゅう','十',0,0,1,0,2),('こ','個',1,1,1,0,3),('ろう','郎',0,0,1,0,4);");
        fs::write(
            f.path.join("number-grammar.json"),
            b"{\"numbers\":[0],\"counters\":[1]}",
        )
        .unwrap();
        let mut e = Engine::open(&f.path, weights(), 64, 100).unwrap();
        e.numeric_aliases = true;
        let values = e.candidates("にじゅうこ", 100).unwrap().0;
        assert!(values.contains(&"二十個".into()) && values.contains(&"20個".into()));
        assert!(!values.contains(&"210個".into()));
        let values = e.candidates("にろう", 100).unwrap().0;
        assert!(values.contains(&"二郎".into()));
        assert!(!values.contains(&"2郎".into()));
    }
}
