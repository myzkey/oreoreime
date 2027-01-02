//! The contract of `include/oreoreime_core.h`, through nothing but its functions,
//! as a program in another language sees it: opening, asking, giving up,
//! forgetting and closing, engines that are not open, calls after closing and
//! during it, several engines at once, and pointers that are NULL.
//!
//! What it cannot test is what the header leaves to the caller: pointers to
//! fewer bytes than their length, and texts that the library did not write.
#![cfg(unix)]
// Linked for its C functions alone, which nothing names in Rust.
extern crate oreoreime_core;
use std::{
    collections::HashSet,
    ffi::{c_char, c_int, c_void, CString},
    fs,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Barrier,
    },
    thread,
};

const OK: i32 = 0;
const INVALID: i32 = 1;
const FAILED: i32 = 2;

#[repr(C)]
struct Text {
    bytes: *mut u8,
    length: usize,
}
const EMPTY: Text = Text {
    bytes: null_mut(),
    length: 0,
};

extern "C" {
    fn oreoreime_core_version() -> u32;
    fn oreoreime_core_open(
        settings: *const u8,
        length: usize,
        engine: *mut u64,
        error: *mut Text,
    ) -> i32;
    fn oreoreime_core_answer(
        engine: u64,
        request: *const u8,
        length: usize,
        answer: *mut Text,
    ) -> i32;
    fn oreoreime_core_give_up(engine: u64, request: u64) -> i32;
    fn oreoreime_core_forget(engine: u64) -> i32;
    fn oreoreime_core_free(text: *mut Text);
    fn oreoreime_core_close(engine: u64) -> i32;
    // Linked by the library.
    fn sqlite3_open(name: *const c_char, db: *mut *mut c_void) -> c_int;
    fn sqlite3_exec(
        db: *mut c_void,
        sql: *const c_char,
        callback: *mut c_void,
        argument: *mut c_void,
        error: *mut *mut c_char,
    ) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
}

/// A made-up dictionary, removed at the end.
struct Dictionary(PathBuf);
impl Dictionary {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("oreoreime-ffi-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(&path).unwrap();
        let independent = br#"{"external_engine_assets_used":false}"#;
        fs::write(path.join("manifest.json"), independent).unwrap();
        let numbers = [2u16, 2, 0, 700, 1400, 2100].map(u16::to_le_bytes);
        fs::write(path.join("matrix.bin"), numbers.concat()).unwrap();
        let name = CString::new(path.join("lexicon.sqlite3").to_str().unwrap()).unwrap();
        let sql = CString::new(
            "CREATE TABLE lexicon(reading TEXT,surface TEXT,left_id INT,right_id INT,lexical REAL,prior REAL,word_id INT,PRIMARY KEY(reading,surface,left_id,right_id)) WITHOUT ROWID;
             INSERT INTO lexicon VALUES ('やま','山',0,0,1,0,1),('やま','邪魔',0,0,1.5,0,2),('かわ','川',0,0,1,0,3),('かわ','河',0,0,1.2,0,4);",
        )
        .unwrap();
        let mut db = null_mut();
        // SAFETY: the strings end in a zero and live until the database is closed.
        unsafe {
            assert_eq!(sqlite3_open(name.as_ptr(), &mut db), 0);
            let done = sqlite3_exec(db, sql.as_ptr(), null_mut(), null_mut(), null_mut());
            assert_eq!((done, sqlite3_close(db)), (0, 0));
        }
        Self(path)
    }
    fn settings(&self) -> String {
        let path = self.0.to_str().unwrap();
        serde_json::to_string(&["--dictionary", path, "--weights", "[1,1,1,0,0,0,0,0,0]"]).unwrap()
    }
}
impl Drop for Dictionary {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn taken(mut text: Text) -> String {
    let found = if text.bytes.is_null() {
        String::new()
    } else {
        // SAFETY: written by the library with this length.
        let bytes = unsafe { std::slice::from_raw_parts(text.bytes, text.length) };
        String::from_utf8(bytes.to_vec()).unwrap()
    };
    // SAFETY: written by the library; freeing it twice is allowed.
    unsafe {
        oreoreime_core_free(&mut text);
        oreoreime_core_free(&mut text);
    }
    assert!(text.bytes.is_null() && text.length == 0);
    found
}
fn open(settings: &str) -> (i32, u64, String) {
    let (mut engine, mut error) = (7, EMPTY);
    // SAFETY: all of them live through the call.
    let status =
        unsafe { oreoreime_core_open(settings.as_ptr(), settings.len(), &mut engine, &mut error) };
    (status, engine, taken(error))
}
fn opened(dictionary: &Dictionary) -> u64 {
    let (status, engine, error) = open(&dictionary.settings());
    assert_eq!((status, error.as_str()), (OK, ""));
    assert_ne!(engine, 0);
    engine
}
fn ask(engine: u64, request: &str) -> (i32, String) {
    let mut answer = EMPTY;
    // SAFETY: all of them live through the call.
    let status =
        unsafe { oreoreime_core_answer(engine, request.as_ptr(), request.len(), &mut answer) };
    (status, taken(answer))
}
fn surfaces(answer: &str) -> Vec<String> {
    let value: serde_json::Value = serde_json::from_str(answer).unwrap();
    serde_json::from_value(value["surfaces"].clone()).unwrap()
}
fn request(reading: &str, id: u64) -> String {
    format!(r#"{{"reading":"{reading}","limit":5,"final":true,"id":{id}}}"#)
}
/// The longest reading there may be: it takes the longest to answer.
fn long() -> String {
    "やまかわ".repeat(64)
}

#[test]
fn an_engine_opens_answers_gives_up_forgets_and_closes() {
    assert_eq!(unsafe { oreoreime_core_version() }, 2);
    let dictionary = Dictionary::new();
    let engine = opened(&dictionary);
    let (status, answer) = ask(engine, &request("やま", 1));
    assert_eq!((status, surfaces(&answer)[0].as_str()), (OK, "山"));
    for mark in ["protected", "private"] {
        let hidden = format!(r#"{{"reading":"かわ","limit":5,"final":true,"{mark}":true}}"#);
        let (status, answer) = ask(engine, &hidden);
        assert_eq!((status, surfaces(&answer)[0].as_str()), (OK, "川"));
    }
    assert_eq!(unsafe { oreoreime_core_give_up(engine, 2) }, OK);
    let (status, answer) = ask(engine, &request("やま", 2));
    assert!(status == OK && answer.contains(r#""cancelled":true"#));
    let (status, answer) = ask(engine, &request("やま", 3));
    assert!(status == OK && !answer.contains("cancelled"));
    assert_eq!(unsafe { oreoreime_core_forget(engine) }, OK);
    let (status, answer) = ask(engine, &request("やま", 4));
    assert_eq!((status, surfaces(&answer)[0].as_str()), (OK, "山"));
    // Mistakes are reported, and the engine goes on.
    assert_eq!(ask(engine, "nonsense").0, INVALID);
    assert_eq!(ask(engine, &"x".repeat(65537)).0, INVALID);
    assert_eq!(ask(engine, r#"{"reading":"","limit":1}"#).0, FAILED);
    assert_eq!(ask(engine, &request("かわ", 5)).0, OK);
    assert_eq!(unsafe { oreoreime_core_close(engine) }, OK);
}

#[test]
fn engines_that_are_not_open_are_refused() {
    let dictionary = Dictionary::new();
    let engine = opened(&dictionary);
    let closed = opened(&dictionary);
    assert_eq!(unsafe { oreoreime_core_close(closed) }, OK);
    for unknown in [0, closed, closed + 1_000_000, u64::MAX] {
        let (status, error) = ask(unknown, &request("やま", 1));
        assert_eq!((status, error.as_str()), (INVALID, "No engine"));
        unsafe {
            assert_eq!(oreoreime_core_give_up(unknown, 1), INVALID);
            assert_eq!(oreoreime_core_forget(unknown), INVALID);
            assert_eq!(oreoreime_core_close(unknown), INVALID);
        }
    }
    // A closed engine's number is not given out again.
    let later: Vec<u64> = (0..8).map(|_| opened(&dictionary)).collect();
    assert!(!later.contains(&closed) && !later.contains(&engine));
    assert_eq!(ask(closed, &request("やま", 1)).0, INVALID);
    for other in later {
        assert_eq!(unsafe { oreoreime_core_close(other) }, OK);
    }
    assert_eq!(ask(engine, &request("やま", 1)).0, OK);
    assert_eq!(unsafe { oreoreime_core_close(engine) }, OK);
}

#[test]
fn null_pointers_are_refused_or_ignored() {
    let dictionary = Dictionary::new();
    let settings = dictionary.settings();
    let mut error = EMPTY;
    unsafe {
        // No place for the engine: nothing is opened.
        let status = oreoreime_core_open(settings.as_ptr(), settings.len(), null_mut(), &mut error);
        assert_eq!(status, INVALID);
        assert!(error.bytes.is_null());
        let mut engine = 7;
        assert_eq!(
            oreoreime_core_open(null(), 3, &mut engine, &mut error),
            INVALID
        );
        assert_eq!(engine, 0);
        assert!(!taken(error).is_empty());
        // No place for an error or an answer: the status is still given.
        assert_eq!(
            oreoreime_core_open(settings.as_ptr(), settings.len(), &mut engine, null_mut()),
            OK
        );
        let asked = request("やま", 1);
        assert_eq!(
            oreoreime_core_answer(engine, asked.as_ptr(), asked.len(), null_mut()),
            OK
        );
        let mut answer = EMPTY;
        assert_eq!(
            oreoreime_core_answer(engine, null(), 9, &mut answer),
            INVALID
        );
        assert!(!taken(answer).is_empty());
        oreoreime_core_free(null_mut());
        let mut nothing = EMPTY;
        oreoreime_core_free(&mut nothing);
        assert_eq!(oreoreime_core_close(engine), OK);
    }
    let (status, engine, error) = open(r#"["--dictionary","/nowhere"]"#);
    assert!(status == FAILED && engine == 0 && !error.is_empty());
    let (status, engine, _) = open("not json");
    assert!(status == INVALID && engine == 0);
}

#[test]
fn engines_are_apart() {
    let dictionary = Dictionary::new();
    let (first, second) = (opened(&dictionary), opened(&dictionary));
    assert_ne!(first, second);
    // Giving up and forgetting one does not reach the other.
    assert_eq!(unsafe { oreoreime_core_give_up(first, 50) }, OK);
    assert!(ask(first, &request("やま", 50)).1.contains("cancelled"));
    let (status, answer) = ask(second, &request("やま", 50));
    assert!(status == OK && !answer.contains("cancelled"));
    assert_eq!(unsafe { oreoreime_core_forget(first) }, OK);
    let expected = ask(second, &request("かわ", 51));
    assert_eq!(unsafe { oreoreime_core_close(first) }, OK);
    assert_eq!(
        ask(second, &request("かわ", 52)),
        expected_with(expected, 52)
    );
    assert_eq!(unsafe { oreoreime_core_close(second) }, OK);
}

/// The same answer with another "id".
fn expected_with((status, answer): (i32, String), id: u64) -> (i32, String) {
    let mut value: serde_json::Value = serde_json::from_str(&answer).unwrap();
    value["id"] = id.into();
    (status, value.to_string())
}

#[test]
fn calls_from_several_threads_wait_for_each_other() {
    let dictionary = Dictionary::new();
    let engine = opened(&dictionary);
    let alone = surfaces(&ask(engine, &request("やまかわ", 1)).1);
    let start = Arc::new(Barrier::new(8));
    let threads: Vec<_> = (0..8u64)
        .map(|thread| {
            let start = start.clone();
            thread::spawn(move || {
                start.wait();
                (0..20u64)
                    .map(|n| ask(engine, &request("やまかわ", 2 + thread * 100 + n)))
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    for thread in threads {
        for (status, answer) in thread.join().unwrap() {
            assert_eq!((status, surfaces(&answer)), (OK, alone.clone()));
        }
    }
    assert_eq!(unsafe { oreoreime_core_close(engine) }, OK);
}

#[test]
fn closing_while_others_ask_is_safe() {
    let dictionary = Dictionary::new();
    for round in 0..20 {
        let engine = opened(&dictionary);
        let start = Arc::new(Barrier::new(5));
        let askers: Vec<_> = (0..4u64)
            .map(|thread| {
                let start = start.clone();
                thread::spawn(move || {
                    start.wait();
                    let mut statuses = Vec::new();
                    for n in 1..=30u64 {
                        let (status, answer) = ask(engine, &request(&long(), thread * 100 + n));
                        statuses.push(status);
                        if status == OK {
                            assert!(answer.contains("surfaces"));
                        }
                        unsafe {
                            oreoreime_core_give_up(engine, 0);
                            oreoreime_core_forget(engine);
                        }
                    }
                    statuses
                })
            })
            .collect();
        start.wait();
        if round % 2 == 1 {
            thread::yield_now();
        }
        assert_eq!(unsafe { oreoreime_core_close(engine) }, OK);
        assert_eq!(unsafe { oreoreime_core_close(engine) }, INVALID);
        for asker in askers {
            let statuses = asker.join().unwrap();
            // Answered until it was closed, refused afterwards.
            assert!(statuses.iter().all(|s| [OK, INVALID].contains(s)));
            let first = statuses.iter().position(|s| *s == INVALID);
            assert!(first.is_none_or(|i| statuses[i..].iter().all(|s| *s == INVALID)));
        }
        assert_eq!(ask(engine, &request("やま", 1)).0, INVALID);
    }
}

#[test]
fn engines_opened_and_closed_at_once_get_numbers_of_their_own() {
    let dictionary = Arc::new(Dictionary::new());
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let dictionary = dictionary.clone();
            thread::spawn(move || {
                (0..10)
                    .map(|_| {
                        let engine = opened(&dictionary);
                        assert_eq!(ask(engine, &request("やま", 1)).0, OK);
                        assert_eq!(unsafe { oreoreime_core_close(engine) }, OK);
                        engine
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    let mut seen = HashSet::new();
    for thread in threads {
        for engine in thread.join().unwrap() {
            assert!(seen.insert(engine));
        }
    }
}
