//! Readings of written text, for converting it again: the ordinary search turned
//! round. Words are looked up by their spelling and joined at the least cost.
use crate::{
    normalize,
    sqlite::{
        sqlite3_bind_text, sqlite3_column_double, sqlite3_column_int, sqlite3_column_text,
        sqlite3_finalize, sqlite3_prepare_v2, sqlite3_step,
    },
    BoundText, Engine,
};
use std::{
    collections::HashMap,
    ffi::{c_char, c_void, CStr, CString},
};
use unicode_normalization::UnicodeNormalization;

const LONGEST: usize = 100;
/// The longest spelling that is looked up as one word.
const WORD: usize = 16;
/// Paths kept at each character.
const BEAM: usize = 48;
/// Cost of a character that is read as it is written, and of each following one.
const LITERAL: f64 = 22.0;
const LITERAL_NEXT: f64 = 4.0;
/// Everyday words that the dictionary expects to be read in another way.
const EVERYDAY: [(&str, &str); 14] = [
    ("今日", "きょう"),
    ("明日", "あした"),
    ("昨日", "きのう"),
    ("一昨日", "おととい"),
    ("明後日", "あさって"),
    ("私", "わたし"),
    ("日本", "にほん"),
    ("日本語", "にほんご"),
    ("上手", "じょうず"),
    ("何時", "なんじ"),
    ("件", "けん"),
    ("家", "いえ"),
    ("気", "き"),
    ("手", "て"),
];

struct Spelled {
    reading: String,
    left: u16,
    right: u16,
    cost: f64,
}
#[derive(Clone)]
struct Path {
    reading: String,
    right: u16,
    cost: f64,
    literal: bool,
}

/// What a character stands for by itself; kanji have no such reading.
fn literal(c: char) -> Option<String> {
    let kanji = matches!(c, '々' | '〆' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}');
    (!kanji && !c.is_control()).then(|| normalize(&c.to_string()))
}

impl Engine {
    fn spelled(&self, surface: &str) -> Result<Vec<Spelled>, String> {
        let sql = CString::new(
            "SELECT reading,left_id,right_id,lexical FROM lexicon WHERE surface=? ORDER BY lexical",
        )
        .unwrap();
        let mut stmt: *mut c_void = std::ptr::null_mut();
        let text = CString::new(surface).map_err(|e| e.to_string())?;
        if unsafe {
            sqlite3_prepare_v2(
                self.db.db,
                sql.as_ptr(),
                -1,
                &mut stmt,
                std::ptr::null_mut(),
            )
        } != 0
        {
            return Err("SQLite schema failed".into());
        }
        struct Finalized(*mut c_void);
        impl Drop for Finalized {
            fn drop(&mut self) {
                unsafe {
                    sqlite3_finalize(self.0);
                }
            }
        }
        let _statement = Finalized(stmt);
        // Dropped before the statement, which releases the bound text.
        let binding = BoundText { stmt, text };
        if unsafe { sqlite3_bind_text(stmt, 1, binding.text.as_ptr(), -1, None) } != 0 {
            return Err("SQLite bind failed".into());
        }
        let everyday = EVERYDAY.iter().find(|(word, _)| *word == surface);
        let mut found = Vec::new();
        loop {
            match unsafe { sqlite3_step(stmt) } {
                101 => break,
                100 => {}
                _ => return Err("SQLite step failed".into()),
            }
            let reading = unsafe { sqlite3_column_text(stmt, 0) };
            if reading.is_null() {
                return Err("Null reading".into());
            }
            let reading = unsafe { CStr::from_ptr(reading as *const c_char) }
                .to_str()
                .map_err(|e| e.to_string())?
                .to_owned();
            let (left, right) =
                unsafe { (sqlite3_column_int(stmt, 1), sqlite3_column_int(stmt, 2)) };
            if !(0..self.height as i32).contains(&left) || !(0..self.width as i32).contains(&right)
            {
                return Err("Dictionary ID out of matrix bounds".into());
            }
            let mut cost = unsafe { sqlite3_column_double(stmt, 3) };
            if everyday.is_some_and(|(_, usual)| *usual != reading) {
                cost += 8.0;
            }
            found.push(Spelled {
                reading,
                left: left as u16,
                right: right as u16,
                cost,
            });
        }
        Ok(found)
    }

    /// The likeliest readings of `text`, best first; none when some of its kanji
    /// are not in the dictionary.
    pub fn readings(&self, text: &str, limit: usize) -> Result<Vec<String>, String> {
        let chars: Vec<char> = text.nfc().collect();
        if chars.is_empty()
            || chars.len() > LONGEST
            || chars.contains(&'\0')
            || !(1..=100).contains(&limit)
        {
            return Err("Invalid input".into());
        }
        let mut paths: Vec<Vec<Path>> = vec![Vec::new(); chars.len() + 1];
        paths[0].push(Path {
            reading: String::new(),
            right: 0,
            cost: 0.0,
            literal: false,
        });
        let mut known: HashMap<String, Vec<Spelled>> = HashMap::new();
        for start in 0..chars.len() {
            let here = best(std::mem::take(&mut paths[start]), BEAM);
            if here.is_empty() {
                continue;
            }
            for end in start + 1..=chars.len().min(start + WORD) {
                // Letters and digits are kept, not spelled out.
                if chars[end - 1].is_ascii_alphanumeric() {
                    break;
                }
                let surface: String = chars[start..end].iter().collect();
                if !known.contains_key(&surface) {
                    known.insert(surface.clone(), self.spelled(&surface)?);
                }
                for word in &known[&surface] {
                    for path in &here {
                        paths[end].push(Path {
                            reading: format!("{}{}", path.reading, word.reading),
                            right: word.right,
                            cost: path.cost + self.connection(path.right, word.left) + word.cost,
                            literal: false,
                        });
                    }
                }
            }
            if let Some(same) = literal(chars[start]) {
                for path in &here {
                    let cost = if path.literal { LITERAL_NEXT } else { LITERAL };
                    paths[start + 1].push(Path {
                        reading: format!("{}{same}", path.reading),
                        right: path.right,
                        cost: path.cost + cost,
                        literal: true,
                    });
                }
            }
        }
        let mut finals = paths.pop().unwrap_or_default();
        for path in &mut finals {
            path.cost += self.connection(path.right, 0);
        }
        finals.sort_by(|a, b| a.cost.total_cmp(&b.cost).then(a.reading.cmp(&b.reading)));
        let mut result: Vec<String> = Vec::new();
        for path in finals {
            if !result.contains(&path.reading) {
                result.push(path.reading);
                if result.len() == limit {
                    break;
                }
            }
        }
        Ok(result)
    }
}

/// The cheapest paths, one for each reading and grammar.
fn best(mut paths: Vec<Path>, count: usize) -> Vec<Path> {
    paths.sort_by(|a, b| a.cost.total_cmp(&b.cost).then(a.reading.cmp(&b.reading)));
    let mut kept: Vec<Path> = Vec::new();
    for path in paths {
        if !kept.iter().any(|k| {
            k.right == path.right && k.literal == path.literal && k.reading == path.reading
        }) {
            kept.push(path);
            if kept.len() == count {
                break;
            }
        }
    }
    kept
}
