//! The program itself, as the input method starts it: `oreoreime-corpus worker`
//! with made-up files, and an environment that has nothing in it.
#![cfg(unix)]
use std::{
    ffi::{c_char, c_int, c_void, CString},
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    ptr::null_mut,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

// Linked by the library.
extern "C" {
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

struct World(PathBuf);

impl World {
    fn new() -> Self {
        // The library's own code is needed for sqlite to be linked.
        assert!(oreoreime_core::run(&["--no-such-option".into()]).is_err());
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("oreoreime-program-{}-{number}", std::process::id());
        let world = Self(std::env::temp_dir().join(name));
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Tests/Fixtures");
        for folder in ["dictionary", "model"] {
            fs::create_dir_all(world.0.join(folder)).unwrap();
        }
        let independent = br#"{"external_engine_assets_used":false}"#;
        fs::write(world.0.join("dictionary/manifest.json"), independent).unwrap();
        let numbers = [2u16, 2, 0, 700, 1400, 2100].map(u16::to_le_bytes);
        fs::write(world.0.join("dictionary/matrix.bin"), numbers.concat()).unwrap();
        world.sql(
            "CREATE TABLE lexicon(reading TEXT,surface TEXT,left_id INT,right_id INT,lexical REAL,prior REAL,word_id INT,PRIMARY KEY(reading,surface,left_id,right_id)) WITHOUT ROWID;
             INSERT INTO lexicon VALUES ('やま','山',0,0,1,0,1),('やま','邪魔',0,0,1.5,0,2),('かわ','川',0,0,1,0,3),('かわ','河',0,0,1.2,0,4);",
        );
        let tiny = fixtures.join("inference/tiny");
        for file in ["best.safetensors", "characters.json", "config.json"] {
            fs::copy(tiny.join(file), world.0.join("model").join(file)).unwrap();
        }
        let manifest = fs::read_to_string(tiny.join("manifest.json")).unwrap();
        let source = r#"{"model_source_sha256": "98586030ccc14d87c5c2eaacb3a052ff29ae69d45829fd83acb972eddf017dbd","#;
        let manifest = manifest.replacen('{', source, 1);
        fs::write(world.0.join("model/manifest.json"), manifest).unwrap();
        world.profile("v1");
        world
    }

    fn sql(&self, sql: &str) {
        let name = self.0.join("dictionary/lexicon.sqlite3");
        let name = CString::new(name.to_str().unwrap()).unwrap();
        let (sql, mut db) = (CString::new(sql).unwrap(), null_mut());
        // SAFETY: the strings end in a zero and live until the database is closed.
        unsafe {
            assert_eq!(sqlite3_open(name.as_ptr(), &mut db), 0);
            let done = sqlite3_exec(db, sql.as_ptr(), null_mut(), null_mut(), null_mut());
            assert_eq!((done, sqlite3_close(db)), (0, 0));
        }
    }

    fn profile(&self, engine: &str) {
        let (dictionary, model) = (self.0.join("dictionary"), self.0.join("model"));
        let profile = format!(
            r#"{{"base_arguments": ["--dictionary", {dictionary:?}, "--weights", "[1,1,1,0,0,0,0,0,0]"],
                "short_weights": [1,1,1,0,0,0,0,0,0,1], "long_weights": [1,1,1,0,0,0,0,0,0,0.5],
                "short_length": 8, "neural_limit": 128, "engine": {engine:?}, "model": {model:?}, "v2_ranking": {{"model": "x"}},
                "orthography_temperature": 1, "orthography_mode": "lemma"}}"#
        );
        fs::write(self.0.join("profile.json"), profile).unwrap();
    }

    fn start(&self) -> Running {
        let mut child = Command::new(env!("CARGO_BIN_EXE_oreoreime-corpus"))
            .args(["worker", "--configuration"])
            .arg(self.0.join("profile.json"))
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        Running {
            input: child.stdin.take(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
        }
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Running {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl Running {
    fn send(&mut self, line: &str) {
        // It may have ended already.
        let _ = writeln!(self.input.as_mut().unwrap(), "{line}");
    }

    fn answer(&mut self) -> String {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        line
    }

    /// The first answer given with ranking. Ranking opens beside the search,
    /// and on a slow machine the first answers may come from the dictionary
    /// alone (`"ranking":"opening"`), which is not kept.
    fn ranked(&mut self) -> String {
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            self.send(&request(1, r#","trace":true"#));
            let answer = self.answer();
            if !answer.contains(r#""ranking":"opening""#) || Instant::now() > until {
                return answer;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Whether it ended well, and what it said about it.
    fn end(mut self) -> (bool, String) {
        drop(self.input.take());
        let mut said = String::new();
        let stderr = self.child.stderr.as_mut().unwrap();
        stderr.read_to_string(&mut said).unwrap();
        (self.child.wait().unwrap().success(), said)
    }
}

fn request(id: u32, more: &str) -> String {
    format!(r#"{{"id":{id},"reading":"やまかわ","limit":5{more}}}"#)
}

#[test]
fn it_answers_until_its_input_ends_and_starts_again_after_a_crash() {
    let world = World::new();
    let mut running = world.start();
    let first = running.ranked();
    assert!(first.starts_with("OREOREIME:{"), "{first}");
    assert!(first.contains("山川"), "{first}");
    assert!(!first.contains("\"ranking\""), "{first}");
    // Nothing was started by it.
    let children = Command::new("/usr/bin/pgrep")
        .args(["-P", &running.child.id().to_string()])
        .output();
    if let Ok(children) = children {
        assert!(children.stdout.is_empty());
    }
    running.child.kill().unwrap();
    assert!(!running.end().0);
    let mut running = world.start();
    assert_eq!(running.ranked(), first);
    let (well, said) = running.end();
    assert!(well && said.is_empty(), "{said}");
}

#[test]
fn a_request_that_is_given_up_while_it_is_answered_ends_early() {
    let world = World::new();
    let mut running = world.start();
    running.send(&request(1, ""));
    running.answer();
    // The longest reading, asked again and again: given up at once each time.
    let long = "やまかわ".repeat(64);
    for id in 2..30 {
        running.send(&format!(
            r#"{{"id":{id},"reading":"{long}","limit":100,"private":true}}"#
        ));
        running.send(&format!(r#"{{"cancel":{id}}}"#));
    }
    running.send(&request(30, ""));
    let begun = Instant::now();
    let mut cancelled = 0;
    for id in 2..30 {
        let answer = running.answer();
        assert!(answer.contains(&format!("\"id\":{id}")), "{answer}");
        cancelled += answer.contains("\"cancelled\":true") as u32;
    }
    assert!(cancelled > 20, "{cancelled}");
    let last = running.answer();
    assert!(
        last.contains("\"id\":30") && last.contains("山川"),
        "{last}"
    );
    assert!(begun.elapsed() < Duration::from_secs(20));
    assert!(running.end().0);
}

#[test]
fn what_is_not_a_request_ends_it_without_repeating_it() {
    let world = World::new();
    for wrong in ["ひみつ", r#"{"reading":"ひみつ"}"#, r#"["ひみつ"]"#, ""] {
        let mut running = world.start();
        running.send(&request(1, ""));
        assert!(running.answer().contains("山川"));
        running.send(wrong);
        assert_eq!(running.answer(), "");
        let (well, said) = running.end();
        assert!(!well && !said.is_empty(), "{wrong}");
        assert!(!said.contains("ひみつ"), "{said}");
    }
}

#[test]
fn it_needs_the_dictionary_but_not_the_model() {
    let world = World::new();
    let weights = world.0.join("model/best.safetensors");
    let mut bytes = fs::read(&weights).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&weights, bytes).unwrap();
    let mut answers = Vec::new();
    for state in ["damaged", "missing"] {
        let mut running = world.start();
        // Whether the model can be used is known once ranking has opened.
        answers.push(running.ranked());
        let (well, said) = running.end();
        assert!(well && said.contains("dictionary alone"), "{state}: {said}");
        assert!(said.contains("best.safetensors"), "{state}: {said}");
        assert!(!said.contains("やま"), "{state}: {said}");
        let _ = fs::remove_file(&weights);
    }
    assert!(answers[0].contains("山川"));
    assert!(answers[0].contains(r#""ranking":"unusable""#));
    assert_eq!(answers[0], answers[1]);
    // With v2's ranking there is no worker, instead of another order.
    world.profile("v2");
    let (well, said) = world.start().end();
    assert!(!well && said.contains("v2 ranking"), "{said}");
    world.profile("v1");
    fs::remove_file(world.0.join("dictionary/lexicon.sqlite3")).unwrap();
    assert!(!world.start().end().0);
}
