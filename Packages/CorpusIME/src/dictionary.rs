//! The words of the dictionary for a reading, with what is added to them and a cache.
use crate::{kana, local_costs, names, proper_nouns, rarity, sqlite::*};
use std::{
    collections::{HashMap, HashSet},
    ffi::{c_char, c_void, CStr, CString},
    path::Path,
    sync::Arc,
};
use unicode_normalization::UnicodeNormalization;

#[derive(Clone)]
pub(crate) struct Word {
    pub(crate) surface: Arc<str>,
    pub(crate) left: u16,
    pub(crate) right: u16,
    pub(crate) lexical: f64,
    pub(crate) prior: f64,
    /// Extra spelling cost of kana where kanji is usual; see `kana`.
    pub(crate) kana: f64,
    pub(crate) word_id: u32,
    pub(crate) structural: u8,
}
pub(crate) struct Lookup {
    pub(crate) words: Vec<Word>,
    pub(crate) more: bool,
}
pub(crate) struct BoundText {
    pub(crate) stmt: *mut c_void,
    pub(crate) text: CString,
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
pub(crate) struct WordCache {
    pub(crate) newer: HashMap<String, Arc<Lookup>>,
    pub(crate) older: HashMap<String, Arc<Lookup>>,
    pub(crate) size: usize,
    pub(crate) limit: usize,
}
impl WordCache {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            newer: HashMap::new(),
            older: HashMap::new(),
            size: 0,
            limit,
        }
    }
    /// About what an entry takes, with its allocations.
    pub(crate) fn weight(key: &str, found: &Lookup) -> usize {
        let words = found.words.iter().map(|w| w.surface.len() + 24);
        160 + key.len() + found.words.capacity() * size_of::<Word>() + words.sum::<usize>()
    }
    pub(crate) fn get(&mut self, key: &str) -> Option<Arc<Lookup>> {
        if let Some(found) = self.newer.get(key) {
            return Some(found.clone());
        }
        let (key, found) = self.older.remove_entry(key)?;
        self.insert(key, found.clone());
        Some(found)
    }
    pub(crate) fn insert(&mut self, key: String, found: Arc<Lookup>) {
        let weight = Self::weight(&key, &found);
        if self.size + weight > self.limit / 2 {
            self.older = std::mem::take(&mut self.newer);
            self.size = 0;
        }
        self.size += weight;
        self.newer.insert(key, found);
    }
    pub(crate) fn clear(&mut self) {
        *self = Self::new(self.limit);
    }
}
pub(crate) struct Database {
    pub(crate) db: *mut c_void,
    pub(crate) stmt: *mut c_void,
    pub(crate) cache: WordCache,
    /// Grammar for added names; none are added without it.
    pub(crate) name: Option<Word>,
    /// Well-known names of several words, with their grammar; see `proper_nouns`.
    pub(crate) proper: Option<(proper_nouns::ProperNouns, proper_nouns::Templates)>,
    /// Contexts of nouns, verbs, adjectives and adverbs.
    pub(crate) content: HashSet<u16>,
    pub(crate) rarity: Option<rarity::Rarity>,
    /// Learned corrections of single words; none without the file.
    pub(crate) local: Option<local_costs::LocalCosts>,
    /// How much of the corrections the present reading gets (its length
    /// decides), and the words they changed at that much. The cache holds the
    /// words without them.
    pub(crate) local_scale: f64,
    pub(crate) scaled: HashMap<String, Arc<Lookup>>,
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
    pub(crate) fn open(path: &Path) -> Result<Self, String> {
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
    pub(crate) fn enable_names(&mut self) -> Result<(), String> {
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
    pub(crate) fn enable_proper_nouns(
        &mut self,
        table: proper_nouns::ProperNouns,
    ) -> Result<(), String> {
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
    pub(crate) fn prefixes(&mut self) -> Result<HashSet<u16>, String> {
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
    pub(crate) fn set_local_size(&mut self, size: usize) {
        if let Some(local) = &self.local {
            self.set_local_scale(local.scale(size));
        }
    }
    pub(crate) fn set_local_scale(&mut self, scale: f64) {
        if scale != self.local_scale {
            self.local_scale = scale;
            self.scaled.clear();
        }
    }
    pub(crate) fn words(&mut self, key: &str) -> Result<Arc<Lookup>, String> {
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
    pub(crate) fn plain_words(&mut self, key: &str) -> Result<Arc<Lookup>, String> {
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
pub(crate) fn sort_words(values: &mut [Word]) {
    values.sort_by(|a, b| {
        a.lexical
            .total_cmp(&b.lexical)
            .then(a.surface.cmp(&b.surface))
            .then(a.left.cmp(&b.left))
            .then(a.right.cmp(&b.right))
    });
}
