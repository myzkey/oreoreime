//! With made-up files: a dictionary of a few words, and the tiny model,
//! morphological dictionary and judge of `Tests/Fixtures`.
use super::*;
use crate::{
    inference::sha256,
    tests::{fixture, Fixture},
};
use std::{fs, io, path::PathBuf, sync::atomic::AtomicUsize};

/// A folder of a test, removed at the end.
pub struct Folder(PathBuf);
impl Folder {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("oreoreime-worker-{}-{number}", std::process::id());
        let folder = Self(std::env::temp_dir().join(name));
        fs::create_dir_all(&folder.0).unwrap();
        folder
    }
    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    /// A new file each time: one that is mapped is never changed in place.
    pub fn write(&self, name: &str, bytes: &[u8]) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let _ = fs::remove_file(&path);
        fs::write(path, bytes).unwrap();
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Tests/Fixtures")
}

const WORDS: [&str; 5] = ["sys.dic", "unk.dic", "char.bin", "matrix.bin", "dicrc"];

/// Everything a worker opens, which a test may damage.
struct World {
    folder: Folder,
    dictionary: Fixture,
}
impl World {
    fn new() -> Self {
        let dictionary = fixture(
            "INSERT INTO lexicon VALUES ('やま','山',0,0,1,0,1),('やま','邪魔',0,0,1.5,0,2),('かわ','川',0,0,1,0,3),('かわ','河',0,0,1.2,0,4),('やまかわ','山川',0,0,2,0,5);",
        );
        let folder = Folder::new();
        let mut artifacts = json!({});
        for name in WORDS {
            let bytes = fs::read(fixtures().join("morphology/tiny").join(name)).unwrap();
            artifacts[name]["sha256"] = sha256::hex(&bytes).into();
            folder.write(&format!("words/{name}"), &bytes);
        }
        let manifest = json!({"external_engine_assets_used": false, "artifacts": artifacts});
        folder.write("words/manifest.json", manifest.to_string().as_bytes());
        for name in ["best.safetensors", "characters.json", "config.json"] {
            let bytes = fs::read(fixtures().join("inference/tiny").join(name)).unwrap();
            folder.write(&format!("model/{name}"), &bytes);
        }
        let manifest = fs::read(fixtures().join("inference/tiny/manifest.json")).unwrap();
        let mut manifest: Value = serde_json::from_slice(&manifest).unwrap();
        manifest["model_source_sha256"] = ranking::model_source().into();
        folder.write("model/manifest.json", manifest.to_string().as_bytes());
        for name in ["weights.json", "lexicon.bin"] {
            let bytes = fs::read(fixtures().join("validity").join(name)).unwrap();
            folder.write(name, &bytes);
        }
        Self { folder, dictionary }
    }

    fn profile(&self) -> Value {
        let at = |name: &str| self.folder.path(name).to_string_lossy().into_owned();
        json!({
            "base_arguments": ["--dictionary", self.dictionary.path.to_string_lossy(), "--weights", "[1,1,1,0,0,0,0,0,0]"],
            "short_weights": [1, 1, 1, 0, 0, 0, 0, 0, 0, 1],
            "long_weights": [1, 1, 1, 0, 0, 0, 0, 0, 0, 0.5],
            "short_length": 8, "neural_limit": 128,
            "orthography_temperature": 0.93, "orthography_mode": "lemma",
            "orthography_model": at("words"), "model": at("model"),
            "consensus": {"name": "made up", "strength": 4, "temperature": 2, "metric": "lemma", "support": 16, "decision": 8, "same_pos": true},
            "validity": {"weights": at("weights.json"), "morphology": at("words"), "lexicon_table": at("lexicon.bin"), "threshold": 0.9, "automatic_threshold": 0.85, "window": 20},
        })
    }

    fn open(&self) -> Worker {
        Worker::open(&self.profile()).unwrap()
    }

    /// Until it is known whether ranking can be used, and its words are hashed.
    fn settled(&self) -> Worker {
        settled(self.open())
    }

    /// What the search answers without anybody to rank, by `"final": true`.
    fn plain(&self, reading: &str) -> Value {
        let profile = self.profile();
        let arguments: Vec<String> =
            serde_json::from_value(profile["base_arguments"].clone()).unwrap();
        let mut engine = options::open(&arguments).unwrap();
        let request = json!({"reading": reading, "limit": 100, "final": true});
        let request = serde_json::from_value(request).unwrap();
        crate::protocol::respond(&mut engine, request, true).unwrap()
    }
}

fn settled(mut worker: Worker) -> Worker {
    while let Some(events) = &worker.events {
        match events.recv() {
            Ok(event) => worker.receive(event),
            Err(_) => worker.events = None,
        }
    }
    worker
}

fn ask(worker: &mut Worker, request: Value) -> Value {
    worker.answer(&Request::parse(&request).unwrap()).unwrap()
}
fn converted(worker: &mut Worker, reading: &str) -> Value {
    ask(worker, json!({"reading": reading, "limit": 100}))
}

#[test]
fn everything_is_done_in_one_process() {
    let world = World::new();
    let mut worker = world.settled();
    assert_eq!(worker.unusable(), None);
    let request = json!({"reading": "やまかわ", "limit": 3, "id": 7, "trace": true, "timed": true});
    let traced = ask(&mut worker, request);
    assert_eq!(traced["id"], 7);
    assert!(traced.get("ranking").is_none());
    for field in ["surfaces", "phrases", "decoder", "origins", "doubts"] {
        assert_eq!(traced[field].as_array().unwrap().len(), 3, "{field}");
    }
    assert!(traced["doubted"].is_array());
    for stage in ["search", "searchTransport", "neural", "rank", "worker"] {
        assert!(traced["timings"][stage].is_f64(), "{stage}");
    }
    // The same without a trace, whether it was kept or not, and for any limit.
    for reading in ["やまかわ", "ヤマカワ", "やまかわ"] {
        let found = ask(&mut worker, json!({"reading": reading, "limit": 3}));
        assert_eq!(found["surfaces"], traced["surfaces"]);
        assert_eq!(found["doubted"], traced["doubted"]);
        // Nothing else reaches the app, above all not how much each is doubted.
        let fields: Vec<&String> = found.as_object().unwrap().keys().collect();
        assert_eq!(fields, ["doubted", "phrases", "surfaces"]);
    }
    let whole = converted(&mut worker, "やまかわ");
    let whole = whole["surfaces"].as_array().unwrap();
    assert!(whole.len() > 3 && whole[..3] == traced["surfaces"].as_array().unwrap()[..]);
    // What needs no ranking.
    let read = ask(
        &mut worker,
        json!({"reading": "山川", "limit": 2, "written": true}),
    );
    assert_eq!(read, json!({"surfaces": ["やまかわ"]}));
    let request = json!({"reading": "やま", "limit": 2, "among": ["かわ"], "id": 9});
    let compared = ask(&mut worker, request);
    assert_eq!(compared["surfaces"], json!(["山", "川"]));
    assert_eq!(compared["costs"].as_array().unwrap().len(), 2);
}

#[test]
fn answers_are_kept_in_memory_except_hidden_ones() {
    let world = World::new();
    let mut worker = world.settled();
    let timed = |hidden: &str| {
        let mut request = json!({"reading": "やま", "limit": 100, "timed": true});
        request[hidden] = true.into();
        request
    };
    let searched = |found: &Value| found["timings"].get("search").is_some();
    let first = ask(&mut worker, timed("timed"));
    assert!(searched(&first));
    assert_eq!(worker.cache.readings(), ["やま"]);
    let again = ask(&mut worker, timed("timed"));
    assert!(!searched(&again));
    assert_eq!(first["surfaces"], again["surfaces"]);
    assert_eq!(first["phrases"], again["phrases"]);
    // Neither read from there nor put there, with the same answer.
    for hidden in ["protected", "private"] {
        let found = ask(&mut worker, timed(hidden));
        assert!(searched(&found));
        assert_eq!(first["surfaces"], found["surfaces"]);
        let mut request = timed(hidden);
        request["reading"] = "かわ".into();
        request["context"] = "ひみつ".into();
        ask(&mut worker, request);
        assert_eq!(worker.cache.readings(), ["やま"], "{hidden}");
    }
}

#[test]
fn a_request_given_up_is_answered_shortly_and_not_kept() {
    let world = World::new();
    let mut worker = world.settled();
    let given_up = worker.given_up();
    give_up(&given_up, 5);
    for id in [4, 5] {
        for more in ["trace", "written"] {
            let mut request = json!({"reading": "やま", "limit": 9, "id": id});
            request[more] = true.into();
            let found = ask(&mut worker, request);
            assert_eq!(found, json!({"surfaces": [], "cancelled": true, "id": id}));
        }
    }
    assert!(worker.cache.readings().is_empty());
    let next = ask(&mut worker, json!({"reading": "やま", "limit": 9, "id": 6}));
    assert!(next.get("cancelled").is_none());
    // Older numbers never take a later one back.
    give_up(&given_up, 2);
    assert_eq!(given_up.load(Ordering::Relaxed), 5);
    // While it waits for ranking.
    let (_sender, events) = std::sync::mpsc::channel();
    (worker.ranking, worker.events) = (None, Some(events));
    worker.cache.clear();
    let begun = Instant::now();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(20));
        give_up(&given_up, 8);
    });
    let found = ask(&mut worker, json!({"reading": "やま", "limit": 9, "id": 8}));
    assert_eq!(found["cancelled"], true);
    assert!(begun.elapsed() < PATIENCE);
}

#[test]
fn the_words_that_hidden_input_looked_up_are_not_kept() {
    let world = World::new();
    let mut worker = world.settled();
    converted(&mut worker, "やま");
    let before = crate::tests::left(&worker.engine);
    assert!(
        before.contains("やま") && !before.contains("かわ"),
        "{before}"
    );
    let requests = [
        json!({"reading": "やまかわ", "limit": 9}),
        json!({"reading": "やまかわ", "limit": 9, "trace": true}),
        json!({"reading": "川", "limit": 9, "written": true}),
        json!({"reading": "やま", "limit": 2, "among": ["かわ"]}),
    ];
    let mut hidden = Vec::new();
    for request in &requests {
        for flag in ["protected", "private"] {
            let mut request = request.clone();
            request[flag] = true.into();
            hidden.push(ask(&mut worker, request));
            assert_eq!(crate::tests::left(&worker.engine), before, "{flag}");
        }
    }
    for (request, hidden) in requests.iter().zip(hidden.chunks(2)) {
        let plain = ask(&mut worker, request.clone());
        assert!(hidden.iter().all(|h| *h == plain), "{request}");
    }
    assert!(crate::tests::left(&worker.engine).contains("かわ"));
}

/// Only the kernels whose rows are exact hold anything: not Apple's.
#[test]
fn what_the_model_holds_is_never_of_hidden_input() {
    let world = World::new();
    let mut worker = world.settled();
    let held = |worker: &Worker| worker.ranking.as_ref().map_or(0, |r| r.held());
    let hidden = |reading: &str, flag: &str| {
        let mut request = json!({"reading": reading, "limit": 100});
        request[flag] = true.into();
        request
    };
    for flag in ["protected", "private"] {
        ask(&mut worker, hidden("やまかわ", flag));
        assert_eq!(held(&worker), 0, "{flag}");
    }
    let known = converted(&mut worker, "やま");
    let before = held(&worker);
    let exact = !cfg!(all(
        feature = "accelerate",
        target_vendor = "apple",
        target_arch = "aarch64"
    ));
    assert_eq!(before > 0, exact);
    // Hidden input changes nothing of it, and what it holds changes no answer.
    for flag in ["protected", "private"] {
        let found = ask(&mut worker, hidden("やまかわ", flag));
        assert_eq!(held(&worker), before, "{flag}");
        assert_eq!(found, converted(&mut world.settled(), "やまかわ"));
        assert_eq!(known, ask(&mut worker, hidden("やま", flag)));
    }
    let typed = converted(&mut worker, "やまかわ");
    assert_eq!(typed, converted(&mut world.settled(), "やまかわ"));
    // It goes when the kept answers go.
    worker.give_up_ranking("damaged".into());
    assert_eq!(held(&worker), 0);
    assert!(worker.cache.readings().is_empty());
}

#[test]
fn what_was_asked_just_before_can_be_forgotten() {
    let world = World::new();
    let nothing = "([], [], 0) [] 1";
    let mut worker = world.settled();
    let requests = [
        json!({"reading": "やまかわ", "limit": 9}),
        json!({"reading": "川", "limit": 9, "written": true}),
        json!({"reading": "やま", "limit": 2, "among": ["かわ"]}),
    ];
    let ask_all = |worker: &mut Worker| -> Vec<Value> {
        let requests = requests.iter().cloned();
        requests.map(|request| ask(worker, request)).collect()
    };
    let before = ask_all(&mut worker);
    assert!(crate::tests::left(&worker.engine).contains("かわ"));
    assert!(!worker.cache.readings().is_empty());
    worker.forget();
    assert_eq!(crate::tests::left(&worker.engine), nothing);
    assert!(worker.cache.readings().is_empty());
    assert_eq!(worker.ranking.as_ref().unwrap().held(), 0);
    // It changes no answer.
    assert_eq!(ask_all(&mut worker), before);
    // Also before ranking is open, and when it cannot be used.
    worker.give_up_ranking("damaged".into());
    converted(&mut worker, "やま");
    worker.forget();
    assert_eq!(crate::tests::left(&worker.engine), nothing);
}

#[test]
fn forgetting_waits_for_its_turn_and_has_no_answer() {
    let world = World::new();
    let mut worker = world.settled();
    let lines = [
        r#"{"id":1,"reading":"やまかわ","limit":9,"timed":true}"#,
        r#"{"id":2,"reading":"やまかわ","limit":9,"timed":true}"#,
        r#"{"cancel":0,"forget":true}"#,
        r#"{"id":3,"reading":"やまかわ","limit":9,"timed":true}"#,
        // Not asked to forget.
        r#"{"cancel":0,"forget":"yes"}"#,
        r#"{"id":4,"reading":"やまかわ","limit":9,"timed":true}"#,
        r#"{"cancel":4,"forget":true}"#,
    ];
    let mut output = Vec::new();
    let input = std::io::Cursor::new(lines.join("\n") + "\n");
    server::serve(&mut worker, input, &mut output).unwrap();
    let output = String::from_utf8(output).unwrap();
    let found = output.lines().map(|l| l.strip_prefix("OREOREIME:"));
    let found = found.map(|l| serde_json::from_str::<Value>(l.unwrap()).unwrap());
    let found: Vec<Value> = found.collect();
    assert_eq!(found.len(), 4);
    // The last message may arrive before any of them is answered.
    for found in found.iter().filter(|f| f.get("cancelled").is_none()) {
        let searched = found["timings"].get("search").is_some();
        assert_eq!(searched, [1, 3].contains(&found["id"].as_u64().unwrap()));
    }
    assert!(worker.cache.readings().is_empty());
}

/// The answers of WORKER are those of the search alone, and are not kept.
fn only_the_dictionary(world: &World, worker: &mut Worker, note: &str) {
    for reading in ["やまかわ", "ねこ", "ほし"] {
        let mut plain = world.plain(reading);
        assert_eq!(converted(worker, reading), plain, "{note}");
        let request = json!({"reading": reading, "limit": 100, "trace": true});
        let traced = ask(worker, request);
        assert_eq!(traced["surfaces"], plain["surfaces"].take());
        assert_eq!(traced["ranking"], note);
        assert!(traced.get("doubted").is_none());
    }
    assert!(worker.cache.readings().is_empty());
}

#[test]
fn without_a_part_the_dictionary_answers_alone() {
    type Change = Box<dyn Fn(&World)>;
    fn damage(name: &'static str) -> Change {
        Box::new(move |world: &World| {
            let mut bytes = fs::read(world.folder.path(name)).unwrap();
            // The last digit of a number in JSON, or any byte of a table.
            let middle = bytes.len() / 2;
            bytes[middle] ^= 1;
            world.folder.write(name, &bytes);
        })
    }
    fn missing(name: &'static str) -> Change {
        Box::new(move |world: &World| fs::remove_file(world.folder.path(name)).unwrap())
    }
    let cases: Vec<(Change, &str)> = vec![
        (missing("model/best.safetensors"), "best.safetensors"),
        (missing("model/manifest.json"), "manifest.json"),
        (damage("model/best.safetensors"), "best.safetensors"),
        (damage("model/characters.json"), "characters.json"),
        (missing("words/sys.dic"), "sys.dic"),
        (missing("words/manifest.json"), "manifest.json"),
        // Found after the first answers, and still refused.
        (damage("words/sys.dic"), "sys.dic"),
        (damage("words/unk.dic"), "unk.dic"),
        (damage("words/char.bin"), "char.bin"),
        (damage("words/dicrc"), "dicrc"),
        (missing("lexicon.bin"), "lexicon"),
        (damage("lexicon.bin"), "lexicon"),
        (missing("weights.json"), "weights"),
        (
            Box::new(|world| world.folder.write("model/manifest.json", b"{}")),
            "Model unsupported",
        ),
        (
            Box::new(|world| world.folder.write("lexicon.bin", b"OREVALID")),
            "lexicon",
        ),
    ];
    for (change, name) in cases {
        let world = World::new();
        change(&world);
        let mut worker = world.settled();
        let why = worker.unusable().expect(name).to_string();
        assert!(why.contains(name), "{name}: {why}");
        let folder = world.folder.0.to_string_lossy().into_owned();
        assert!(!why.contains(&folder), "{why}");
        only_the_dictionary(&world, &mut worker, "unusable");
    }
}

/// A profile with the next judge, which doubts all that it has grounds for.
fn with_next(world: &World) -> Value {
    let model = crate::validity::next::tests::numbers(9.0, &[]).to_string();
    world.folder.write("next.json", model.as_bytes());
    let mut profile = world.profile();
    profile["validity"]["next"] = json!({
        "model": world.folder.path("next.json").to_string_lossy(),
        "sha256": sha256::hex(model.as_bytes()),
    });
    profile
}

#[test]
fn the_next_judge_takes_the_place_of_the_first_only_when_asked_for() {
    let world = World::new();
    let profile = with_next(&world);
    let mut first = world.settled();
    // The weights of the first judge are not even opened.
    fs::remove_file(world.folder.path("weights.json")).unwrap();
    let mut next = settled(Worker::open(&profile).unwrap());
    assert_eq!(next.unusable(), None);
    let request = json!({"reading": "やまかわ", "limit": 100, "trace": true});
    let [one, other] = [&mut first, &mut next].map(|worker| ask(worker, request.clone()));
    let sorted = |found: &Value| {
        let mut surfaces: Vec<String> = serde_json::from_value(found["surfaces"].clone()).unwrap();
        surfaces.sort();
        surfaces
    };
    assert_eq!(sorted(&one), sorted(&other));
    assert_eq!(one["surfaces"][0], other["surfaces"][0]);
    assert_ne!(one["doubts"], other["doubts"]);
    assert!(!other["doubted"].as_array().unwrap().is_empty());
    assert!(!other["doubted"].as_array().unwrap().contains(&json!(0)));
    // Kept, or hidden, it answers the same.
    for more in ["timed", "timed", "protected", "private"] {
        let mut request = json!({"reading": "やまかわ", "limit": 100});
        request[more] = true.into();
        let found = ask(&mut next, request);
        assert_eq!(found["surfaces"], other["surfaces"]);
        assert_eq!(found["doubted"], other["doubted"]);
    }
    assert_eq!(next.cache.readings(), ["やまかわ"]);
}

/// A profile with preference, which likes all others better than the first.
fn with_preference(world: &World, next: bool) -> Value {
    let model = crate::arrange::preference::tests::numbers(0.0, &[("kanji", -99.0)]);
    let model = model.to_string();
    world.folder.write("preference.json", model.as_bytes());
    let mut profile = if next {
        with_next(world)
    } else {
        world.profile()
    };
    profile["preference"] = json!({
        "model": world.folder.path("preference.json").to_string_lossy(),
        "sha256": sha256::hex(model.as_bytes()),
    });
    profile
}

#[test]
fn preference_orders_only_when_asked_for() {
    for next in [false, true] {
        let world = World::new();
        let profile = with_preference(&world, next);
        let mut without = profile.clone();
        without.as_object_mut().unwrap().remove("preference");
        let request = json!({"reading": "やまかわ", "limit": 100});
        let [one, other] = [&without, &profile].map(|profile| {
            let mut worker = settled(Worker::open(profile).unwrap());
            assert_eq!(worker.unusable(), None);
            ask(&mut worker, request.clone())
        });
        let sorted = |found: &Value| {
            let mut all: Vec<String> = serde_json::from_value(found["surfaces"].clone()).unwrap();
            all.sort();
            all
        };
        assert_eq!(sorted(&one), sorted(&other));
        // This judge calls all others invalid, and those are not for preference.
        assert_eq!(one["surfaces"] == other["surfaces"], next);
    }
}

#[test]
fn a_preference_that_is_not_the_recorded_one_is_not_used() {
    for (bytes, wanted) in [(None, "preference"), (Some(b"{}"), "not as recorded")] {
        let world = World::new();
        let profile = with_preference(&world, false);
        match bytes {
            None => fs::remove_file(world.folder.path("preference.json")).unwrap(),
            Some(bytes) => world.folder.write("preference.json", bytes),
        }
        let mut worker = settled(Worker::open(&profile).unwrap());
        let why = worker.unusable().expect(wanted).to_string();
        assert!(why.contains(wanted), "{wanted}: {why}");
        only_the_dictionary(&world, &mut worker, "unusable");
    }
    let world = World::new();
    let mut profile = with_preference(&world, false);
    profile["preference"]["sha256"] = Value::Null;
    assert!(Worker::open(&profile).err().unwrap().contains("no sha256"));
    let mut profile = with_preference(&world, false);
    profile.as_object_mut().unwrap().remove("validity");
    assert!(Worker::open(&profile).err().unwrap().contains("validity"));
}

#[test]
fn a_next_judge_that_is_not_the_recorded_one_is_not_used() {
    type Change = fn(&World);
    let changes: [(Change, &str); 3] = [
        (
            |world| fs::remove_file(world.folder.path("next.json")).unwrap(),
            "model",
        ),
        (
            |world| world.folder.write("next.json", b"{}"),
            "next model: not as recorded",
        ),
        (|world| world.folder.write("lexicon.bin", b"x"), "lexicon"),
    ];
    for (change, wanted) in changes {
        let world = World::new();
        let profile = with_next(&world);
        change(&world);
        let mut worker = settled(Worker::open(&profile).unwrap());
        let why = worker.unusable().expect(wanted).to_string();
        assert!(why.contains(wanted), "{wanted}: {why}");
        only_the_dictionary(&world, &mut worker, "unusable");
    }
    let world = World::new();
    for (field, wanted) in [("model", "no model"), ("sha256", "no sha256")] {
        let mut profile = with_next(&world);
        profile["validity"]["next"][field] = Value::Null;
        let error = Worker::open(&profile).err().expect(wanted);
        assert!(error.contains(wanted), "{wanted}: {error}");
    }
}

#[test]
fn words_that_turn_out_to_be_damaged_take_back_what_was_ranked() {
    let world = World::new();
    let mut worker = world.settled();
    converted(&mut worker, "やま");
    let (sender, events) = std::sync::mpsc::channel();
    worker.events = Some(events);
    sender.send(Event::Unusable("sys.dic".into())).unwrap();
    only_the_dictionary(&world, &mut worker, "unusable");
}

#[test]
fn until_ranking_is_ready_the_dictionary_answers_alone() {
    let world = World::new();
    let mut worker = world.settled();
    let ranked = converted(&mut worker, "やまかわ");
    let ranking = worker.ranking.take().unwrap();
    worker.cache.clear();
    let (sender, events) = std::sync::mpsc::channel();
    worker.events = Some(events);
    let begun = Instant::now();
    let plain = world.plain("やまかわ");
    assert_eq!(converted(&mut worker, "やまかわ"), plain);
    assert!(begun.elapsed() >= PATIENCE);
    sender.send(Event::Ready(ranking)).unwrap();
    assert_eq!(converted(&mut worker, "やまかわ"), ranked);
    assert_eq!(worker.cache.readings(), ["やまかわ"]);
    // Nothing more comes when the thread is gone.
    drop(sender);
    let again = converted(&mut worker, "やま");
    assert!(again.get("doubted").is_some());
    let (sender, events) = std::sync::mpsc::channel();
    (worker.ranking, worker.events) = (None, Some(events));
    drop(sender);
    worker.cache.clear();
    only_the_dictionary(&world, &mut worker, "unusable");
}

#[test]
fn mistakes_in_the_profile_are_refused() {
    let world = World::new();
    type Change = fn(&mut Value);
    let cases: [(Change, &str); 12] = [
        (|p| p["engine"] = "v3".into(), "Invalid engine"),
        (|p| p["engine"] = Value::Null, "Invalid engine"),
        (|p| p["base_arguments"] = json!([]), "Dictionary"),
        (|p| p["base_arguments"][1] = "/nowhere".into(), ""),
        (|p| p["short_weights"] = json!([1]), "short_weights"),
        (|p| p["neural_limit"] = 3.into(), "neural_limit"),
        (|p| p["neural_batch_tokens"] = 9.into(), "batch"),
        (|p| p["model"] = Value::Null, "no model"),
        (
            |p| p["orthography_model"] = 1.into(),
            "no orthography_model",
        ),
        (|p| p["validity"]["window"] = 1.into(), "settings"),
        (
            |p| p["validity"]["lexicon_table"] = Value::Null,
            "no lexicon_table",
        ),
        (
            |p| (p["engine"], p["v2_ranking"]) = ("v2".into(), json!({"model": "x"})),
            "no v2 ranking",
        ),
    ];
    for (change, wanted) in cases {
        let mut profile = world.profile();
        change(&mut profile);
        let error = Worker::open(&profile).err().expect(wanted);
        assert!(error.contains(wanted), "{wanted}: {error}");
    }
    // Neither is used by v1; v2 without its ranking is ranked as v1.
    for engine in ["v1", "v2"] {
        let mut profile = world.profile();
        profile["engine"] = engine.into();
        if engine == "v1" {
            profile["v2_ranking"] = json!({"model": "x"});
        }
        let mut worker = Worker::open(&profile).unwrap();
        let found = converted(&mut worker, "やまかわ");
        assert_eq!(found, converted(&mut world.open(), "やまかわ"));
    }
}

#[test]
fn who_answered_is_said_only_to_whoever_measures() {
    let world = World::new();
    for engine in ["v1", "v2"] {
        let mut profile = world.profile();
        profile["engine"] = engine.into();
        let mut worker = settled(Worker::open(&profile).unwrap());
        for more in ["timed", "trace"] {
            let mut request = json!({"reading": "やまかわ", "limit": 9});
            request[more] = true.into();
            let found = ask(&mut worker, request);
            // v1's answers are as they always were; v2 answered for itself.
            let noted = (found.get("engine"), found.get("fallback"));
            match engine {
                "v1" => assert_eq!(noted, (None, None), "{more}"),
                _ => assert_eq!(noted, (Some(&json!("v2")), None), "{more}"),
            }
            assert!(found.get("ranking").is_none(), "{more}");
        }
        // The app's own requests never carry it.
        let plain = ask(&mut worker, json!({"reading": "かわ", "limit": 9}));
        assert!(plain.get("engine").is_none() && plain.get("adapter").is_none());
    }
    // Before ranking is opened, a timed answer says that the dictionary gave it.
    let mut profile = world.profile();
    profile["model"] = world.folder.path("nothing").to_string_lossy().into();
    let mut worker = settled(Worker::open(&profile).unwrap());
    let found = ask(
        &mut worker,
        json!({"reading": "やま", "limit": 9, "timed": true}),
    );
    assert_eq!(found["ranking"], "unusable");
}

#[test]
fn a_profile_without_a_judge_or_compression_is_used() {
    let world = World::new();
    let mut profile = world.profile();
    profile["orthography_temperature"] = 1.into();
    for field in ["validity", "consensus", "orthography_model"] {
        profile.as_object_mut().unwrap().remove(field);
    }
    let mut worker = Worker::open(&profile).unwrap();
    let request = json!({"reading": "やま", "limit": 9, "trace": true});
    let found = ask(&mut worker, request);
    assert!(found.get("ranking").is_none() && found.get("doubted").is_none());
}

#[test]
fn only_requests_are_accepted() {
    let long = "あ".repeat(257);
    for wrong in [
        json!([]),
        json!("あ"),
        json!({}),
        json!({"reading": "あ"}),
        json!({"limit": 1}),
        json!({"reading": "", "limit": 1}),
        json!({"reading": long, "limit": 1}),
        json!({"reading": "あ\0", "limit": 1}),
        json!({"reading": 1, "limit": 1}),
        json!({"reading": "あ", "limit": 0}),
        json!({"reading": "あ", "limit": 101}),
        json!({"reading": "あ", "limit": 1.0}),
        json!({"reading": "あ", "limit": true}),
        json!({"reading": "あ", "limit": 1, "id": -1}),
        json!({"reading": "あ", "limit": 1, "id": true}),
        json!({"reading": "あ", "limit": 1, "id": null}),
        json!({"reading": "あ", "limit": 1, "among": []}),
        json!({"reading": "あ", "limit": 1, "among": "い"}),
        json!({"reading": "あ", "limit": 1, "among": ["い", ""]}),
        json!({"reading": "あ", "limit": 1, "among": ["い".repeat(25)]}),
        json!({"reading": "あ", "limit": 1, "among": vec!["い"; 160]}),
        json!({"reading": "あ", "among": ["い"]}),
    ] {
        assert!(Request::parse(&wrong).is_err(), "{wrong}");
    }
    for right in [
        json!({"reading": "あ".repeat(256), "limit": 100, "id": u64::MAX}),
        json!({"reading": "あ", "limit": 1, "among": null, "other": {}, "trace": 1}),
        json!({"reading": "あ", "limit": 0, "among": vec!["い".repeat(24); 159]}),
    ] {
        assert!(Request::parse(&right).is_ok(), "{right}");
    }
}

fn served(worker: &mut Worker, input: &[u8]) -> (Result<(), String>, Vec<Value>) {
    let mut output = Vec::new();
    let ended = server::serve(worker, io::Cursor::new(input.to_vec()), &mut output);
    let answers = String::from_utf8(output).unwrap();
    let answers = answers.lines().map(|line| {
        serde_json::from_str(line.strip_prefix("OREOREIME:").expect("a prefix")).unwrap()
    });
    (ended, answers.collect())
}

#[test]
fn lines_are_answered_in_order_until_the_end() {
    let world = World::new();
    let mut worker = world.settled();
    let line = |id: u64| format!("{{\"reading\":\"やま\",\"limit\":2,\"id\":{id}}}\n");
    // Typing fast: the later numbers give up the earlier ones, whichever of
    // them was reached. One that is not finished at the end is dropped.
    let many: String = (1..=200).map(line).collect();
    let input = format!("{many}{{\"cancel\":199}}\n{{\"cancel\":-1}}\n{{\"reading\":\"か");
    let (ended, answers) = served(&mut worker, input.as_bytes());
    assert_eq!((ended, answers.len()), (Ok(()), 200));
    assert!(answers
        .iter()
        .zip(1..)
        .all(|(answer, id)| answer["id"] == id));
    let last = answers.last().unwrap();
    assert_eq!(last["surfaces"].as_array().unwrap().len(), 2);
    assert!(answers[..199]
        .iter()
        .all(|a| a["cancelled"] == true || a["surfaces"] == last["surfaces"]));
    // What is wrong ends it, after what came before.
    let long = format!("{{\"reading\":\"{}\"}}\n", "a".repeat(1 << 20));
    for wrong in [
        &b"\n"[..],
        b"nonsense\n",
        b"\xff\n",
        b"[1]\n",
        b"{\"cancel\":true}\n",
        b"{\"cancel\":1.5}\n",
        b"{\"reading\":\"\\u0000\",\"limit\":1}\n",
        long.as_bytes(),
    ] {
        let input = [line(300).as_bytes(), wrong, line(301).as_bytes()].concat();
        let (ended, answers) = served(&mut worker, &input);
        assert!(ended.is_err());
        assert_eq!(answers.len(), 1);
    }
}

/// What the app holds: the profile names its files relative to its own folder.
#[test]
fn a_profile_inside_the_app_names_only_its_own_files() {
    let world = World::new();
    for entry in fs::read_dir(&world.dictionary.path).unwrap() {
        let entry = entry.unwrap().path();
        let name = entry.file_name().unwrap().to_str().unwrap();
        world
            .folder
            .write(&format!("dictionary/{name}"), &fs::read(&entry).unwrap());
    }
    let mut profile = world.profile();
    let relative = |value: &mut Value| {
        let text = value.as_str().unwrap();
        let path = Path::new(text).strip_prefix(&world.folder.0).unwrap();
        *value = path.to_str().unwrap().into();
    };
    for field in ["/orthography_model", "/model"] {
        relative(profile.pointer_mut(field).unwrap());
    }
    for field in ["weights", "morphology", "lexicon_table"] {
        relative(&mut profile["validity"][field]);
    }
    profile["base_arguments"][1] = "dictionary".into();
    let mut bundled = profile.clone();
    super::bundled::resolve(&mut bundled, &world.folder.0).unwrap();
    let mut worker = settled(Worker::open(&bundled).unwrap());
    assert_eq!(worker.unusable(), None);
    let expected = converted(&mut world.settled(), "やまかわ");
    assert_eq!(converted(&mut worker, "やまかわ"), expected);
    // Without `--bundled` nothing is resolved: the same words are not found.
    assert!(Worker::open(&profile).is_err());
}
