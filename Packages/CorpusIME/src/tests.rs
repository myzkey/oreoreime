use super::protocol::requests;
use super::*;
use super::{language_model::LanguageModel, sqlite::*};
use std::{
    collections::HashMap,
    ffi::{c_char, c_int, c_void, CString},
    fs, io,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc,
    },
};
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
            history: [0, 0],
            hash: 0,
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
fn uni_matrix_orientation_and_scale() {
    let f = fixture("");
    let e = Engine::open(&f.path, weights(), 32, 100).unwrap();
    assert_eq!(e.connection(1, 0), 1.0);
    assert_eq!(e.connection(0, 1), 2.0);
}
#[test]
fn lexical_priors_and_eos_are_both_applied() {
    let f = fixture("INSERT INTO lexicon VALUES ('あ','亜',0,1,0,0,1),('あ','阿',0,0,0.5,0,2);");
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
    let f = fixture("INSERT INTO lexicon VALUES ('あ','亜',0,0,1,0,1),('い','伊',65536,0,1,0,2);");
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
    let mut learned = options::open(&args(&["--local-costs", table.to_str().unwrap()])).unwrap();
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
    let settings = [
        "--dictionary",
        f.path.to_str().unwrap(),
        "--weights",
        "[1,1,0,0,0,0,0,0,0]",
        "--local-costs",
        table.to_str().unwrap(),
    ]
    .map(str::to_owned);
    let mut e = options::open(&settings).unwrap();
    let ask = |e: &mut Engine, asked: &str, mark: &str| {
        let request = format!(r#"{{"limit":9,{asked}{mark}}}"#);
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
            assert_eq!(left(&e), before, "{asked}{mark}");
        }
    }
    // Nor after one that fails or is given up.
    let wrong = r#"{"reading":"いあ","limit":0,"final":true,"private":true}"#;
    assert!(protocol::respond(&mut e, serde_json::from_str(wrong).unwrap(), true).is_err());
    e.given_up.store(7, Ordering::Relaxed);
    ask(&mut e, r#""reading":"いあ","id":7"#, r#","private":true"#);
    assert_eq!(left(&e), before);
    // The mark changes no answer.
    for (asked, marked) in asked.iter().zip(marked.chunks(2)) {
        let plain = ask(&mut e, asked, "");
        assert!(marked.iter().all(|m| *m == plain), "{asked}");
    }
    assert!(left(&e).contains('あ'));
    e.forget();
    assert!(!left(&e).contains('あ') && !left(&e).contains('い'));
    assert_eq!(e.db.cache.size, 0);
    let (asked, marked) = (asked[0], &marked[0]);
    assert_eq!(ask(&mut e, asked, ""), *marked);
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
        let (expected, corrected) = (everything(&mut plain, input), everything(&mut full, input));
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
    assert_eq!(
        (simple[0].as_str(), e.params.beam),
        (ordinary[0].as_str(), 512)
    );
    assert!(e.arena.is_empty() && e.arena.capacity() <= KEPT_NODES);
    e.nodes = 100;
    assert_eq!(e.candidates(&text, 10).err().unwrap(), TOO_LARGE);
    e.nodes = 1_000_000;
    assert_eq!(e.candidates(&text, 10).unwrap().0, ordinary);
}
#[test]
fn a_request_given_up_stops_and_the_next_one_is_unchanged() {
    let f = fixture("INSERT INTO lexicon VALUES ('かん','漢',1,1,1,0,1),('じん','人',1,1,1,0,2);");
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
