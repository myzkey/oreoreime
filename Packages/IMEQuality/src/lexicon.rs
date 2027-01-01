//! The dictionary of the engine, and how a spelling covers its reading.
use crate::{
    candidate::normalized_reading,
    error::{refused, Error, Result},
    probe::ENGINE,
    runtime::Runtime,
    sqlite::{Access, Database},
};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
};

// As in `lexical` of the dictionary: smaller is more common, most lie from 0 to 26. Its
// `prior` is 0 for the usual spelling of a reading and grows for the others.
const PIECE: f64 = 4.0;
const LITERAL: f64 = 26.0;
const SAME: f64 = 1.0;
const LONGEST: usize = 24;
/// Most readings are looked up again and again.
const REMEMBERED: usize = 200_000;

/// Which kinds of characters a text has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Script(u8);

impl Script {
    pub const HIRAGANA: Self = Self(1);
    pub const KATAKANA: Self = Self(2);
    /// ー belongs to both.
    pub const LONG: Self = Self(4);
    pub const OTHER: Self = Self(8);

    pub const fn or(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub fn of(text: &str) -> Self {
        text.chars().fold(Self(0), |all, c| {
            all.or(match c {
                'ー' => Self::LONG,
                'ぁ'..='ゟ' => Self::HIRAGANA,
                'ァ'..='ヿ' if c != '・' => Self::KATAKANA,
                _ => Self::OTHER,
            })
        })
    }

    /// Nothing but these.
    pub fn only(self, these: Self) -> bool {
        self.0 & !these.0 == 0
    }

    pub fn any(self, these: Self) -> bool {
        self.0 & these.0 != 0
    }

    pub fn all(self, these: Self) -> bool {
        self.0 & these.0 == these.0
    }
}

pub fn is_kana(text: &str) -> bool {
    !Script::of(text).any(Script::OTHER)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub reading: String,
    pub surface: String,
    /// In the characters of the reading.
    pub start: usize,
    pub end: usize,
    /// A word of the dictionary; otherwise copied as it was typed.
    pub known: bool,
}

/// The spellings of a reading with what they cost.
pub type Words = Rc<HashMap<String, f64>>;

pub struct Lexicon {
    db: Database,
    words: RefCell<HashMap<String, Words>>,
    loanwords: RefCell<HashMap<String, Option<String>>>,
}

/// The dictionary of the engine that is configured, whichever worker it has.
pub fn configured(root: &Path) -> Result<PathBuf> {
    let engine = root.join(ENGINE);
    let runtime = Runtime::read(&engine).ok();
    let dictionary = runtime.and_then(|r| r.profile["dictionary"].as_str().map(PathBuf::from));
    dictionary
        .map(|folder| folder.join("lexicon.sqlite3"))
        .ok_or_else(|| {
            let name = engine.display();
            Error::Unsafe(format!(
                "{name}: names no dictionary; build the engine first"
            ))
        })
}

fn remembered<T: Clone>(
    known: &RefCell<HashMap<String, T>>,
    reading: &str,
    find: impl FnOnce() -> Result<T>,
) -> Result<T> {
    if let Some(found) = known.borrow().get(reading) {
        return Ok(found.clone());
    }
    let found = find()?;
    let mut known = known.borrow_mut();
    if known.len() >= REMEMBERED {
        known.clear();
    }
    known.insert(reading.to_owned(), found.clone());
    Ok(found)
}

/// How a place in both texts was reached at the lowest price.
struct Reached {
    written: usize,
    cost: f64,
    before: (usize, usize),
    known: bool,
}

impl Lexicon {
    pub fn open(path: &Path) -> Result<Self> {
        if !path.is_file() {
            return Err(Error::Unsafe(format!("{}: no dictionary", path.display())));
        }
        Ok(Self::on(Database::open(path, Access::Read)?))
    }

    fn on(db: Database) -> Self {
        Self {
            db,
            words: RefCell::default(),
            loanwords: RefCell::default(),
        }
    }

    pub fn words(&self, reading: &str) -> Result<Words> {
        remembered(&self.words, reading, || {
            let sql =
                "SELECT surface,min(lexical) AS cost FROM lexicon WHERE reading=? GROUP BY surface";
            let rows = self.db.all(sql, &[reading.into()])?;
            let word = |row: &crate::sqlite::Row| {
                let cost = row["cost"].as_f64().unwrap_or_default();
                (row.text("surface").to_owned(), cost)
            };
            Ok(Rc::new(rows.iter().map(word).collect()))
        })
    }

    /// The readings under which the dictionary has a spelling.
    pub fn readings(&self, surface: &str) -> Result<Vec<String>> {
        let sql = "SELECT DISTINCT reading FROM lexicon WHERE surface=? ORDER BY 1";
        let rows = self.db.all(sql, &[surface.into()])?;
        Ok(rows
            .iter()
            .map(|row| row.text("reading").to_owned())
            .collect())
    }

    /// The katakana spelling, if a reading is nearly always written so. たかはし is not,
    /// and neither is めがね, which may be 目がね.
    pub fn loanword(&self, reading: &str) -> Result<Option<String>> {
        if reading.chars().count() < 3 {
            return Ok(None);
        }
        remembered(&self.loanwords, reading, || {
            let sql = "SELECT surface,min(prior) AS prior FROM lexicon WHERE reading=? GROUP BY surface ORDER BY 2,1 LIMIT 1";
            let row = self.db.first(sql, &[reading.into()])?;
            let usual = row.filter(|row| {
                let kana = Script::KATAKANA.or(Script::LONG);
                row["prior"].as_f64().is_some_and(|prior| prior <= 0.3)
                    && Script::of(row.text("surface")).only(kana)
            });
            Ok(usual.map(|row| row.text("surface").to_owned()))
        })
    }

    /// The cheapest way to cover both from left to right; None if there is none.
    pub fn align(&self, reading: &str, surface: &str) -> Result<Option<Vec<Piece>>> {
        let (read, given): (Vec<char>, Vec<char>) =
            (reading.chars().collect(), surface.chars().collect());
        if read.len() > 200 || given.len() > 200 {
            return refused("too long to take apart");
        }
        // For each place in the reading the places in the surface, in the order in which
        // they were first reached: of ways that cost the same, the first one stays.
        let mut best: Vec<Vec<Reached>> = (0..=read.len()).map(|_| Vec::new()).collect();
        best[0].push(Reached {
            written: 0,
            cost: 0.0,
            before: (0, 0),
            known: false,
        });
        fn reach(places: &mut Vec<Reached>, new: Reached) {
            match places.iter_mut().find(|old| old.written == new.written) {
                Some(old) if new.cost < old.cost => *old = new,
                Some(_) => {}
                None => places.push(new),
            }
        }
        for start in 0..read.len() {
            let mut ends = Vec::new();
            for end in start + 1..=read.len().min(start + LONGEST) {
                let words = self.words(&read[start..end].iter().collect::<String>())?;
                if !words.is_empty() {
                    ends.push((end, words));
                }
            }
            let typed = read[start];
            let (done, open) = best.split_at_mut(start + 1);
            for &Reached { written, cost, .. } in &done[start] {
                let before = (start, written);
                let Some(&next) = given.get(written) else {
                    continue;
                };
                if typed == next || normalized_reading(&next.to_string()) == typed.to_string() {
                    let price = if is_kana(&typed.to_string()) {
                        LITERAL
                    } else {
                        SAME
                    };
                    let place = Reached {
                        written: written + 1,
                        cost: cost + price,
                        before,
                        known: false,
                    };
                    reach(&mut open[0], place);
                }
                for (end, words) in &ends {
                    for to in written + 1..=given.len().min(written + LONGEST) {
                        let word: String = given[written..to].iter().collect();
                        if let Some(price) = words.get(&word) {
                            let place = Reached {
                                written: to,
                                cost: cost + (PIECE + price.max(0.0)),
                                before,
                                known: true,
                            };
                            reach(&mut open[end - start - 1], place);
                        }
                    }
                }
            }
        }
        let mut pieces = Vec::new();
        let mut state = (read.len(), given.len());
        loop {
            let found = best[state.0].iter().find(|r| r.written == state.1);
            let Some(found) = found else {
                return Ok(None);
            };
            if state == (0, 0) {
                break;
            }
            let (start, written) = found.before;
            pieces.push(Piece {
                reading: read[start..state.0].iter().collect(),
                surface: given[written..state.1].iter().collect(),
                start,
                end: state.0,
                known: found.known,
            });
            state = found.before;
        }
        pieces.reverse();
        Ok(Some(pieces))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A small one: reading, spelling, cost, and 0 for the usual spelling.
    pub fn of(rows: &[(&str, &str, f64, f64)]) -> Lexicon {
        let db = Database::in_memory().unwrap();
        db.script("CREATE TABLE lexicon(reading TEXT, surface TEXT, lexical REAL, prior REAL)")
            .unwrap();
        for (reading, surface, cost, prior) in rows {
            let row = [
                (*reading).into(),
                (*surface).into(),
                (*cost).into(),
                (*prior).into(),
            ];
            db.execute("INSERT INTO lexicon VALUES(?,?,?,?)", &row)
                .unwrap();
        }
        Lexicon::on(db)
    }

    #[test]
    fn the_cheapest_cover_is_found() {
        let lexicon = of(&[
            ("さーばー", "サーバー", 2.1, 0.0),
            ("さー", "サー", 7.3, 1.0),
            ("ばー", "バー", 7.3, 1.0),
            ("を", "を", 8.0, 0.0),
            ("だす", "出す", 9.0, 0.0),
        ]);
        let pieces = lexicon.align("さーばーをだす", "サーバーを出す");
        let pieces = pieces.unwrap().unwrap();
        let shown: Vec<_> = pieces
            .iter()
            .map(|p| (p.surface.as_str(), p.start, p.end, p.known))
            .collect();
        assert_eq!(
            shown,
            [
                ("サーバー", 0, 4, true),
                ("を", 4, 5, true),
                ("出す", 5, 7, true)
            ]
        );
        assert!(lexicon.align("さーばー", "庭").unwrap().is_none());
        assert!(lexicon.align("さーばー", "サーバーを").unwrap().is_none());
        // What is typed as it is stays as it is.
        let copied = lexicon.align("a1", "a1").unwrap().unwrap();
        assert!(copied.len() == 2 && copied.iter().all(|piece| !piece.known));
        assert!(lexicon.align(&"あ".repeat(201), "あ").is_err());
        assert_eq!(
            lexicon.loanword("さーばー").unwrap().as_deref(),
            Some("サーバー")
        );
        assert_eq!(lexicon.loanword("さー").unwrap(), None);
    }

    #[test]
    fn kinds_of_characters_are_told_apart() {
        assert!(is_kana("コーヒーを") && !is_kana("缶コーヒー") && !is_kana("ア・イ"));
        let mixed = Script::of("セミなー");
        assert!(mixed.all(Script::HIRAGANA.or(Script::KATAKANA)));
        assert!(!mixed.only(Script::HIRAGANA.or(Script::LONG)) && !mixed.any(Script::OTHER));
    }
}
