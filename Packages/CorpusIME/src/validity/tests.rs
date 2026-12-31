//! With the made-up files of `Tests/Fixtures/validity`, whose answers are those of
//! `validity.py` (`Tests/NeuralToolsTests/test_validity_parity.py`).
use super::*;
use crate::{inference::sha256, morphology::LONGEST_TEXT};
use serde_json::json;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

const DICTIONARY: [&str; 5] = ["sys.dic", "unk.dic", "char.bin", "matrix.bin", "dicrc"];

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Tests/Fixtures")
}
fn fixture(name: &str) -> Vec<u8> {
    fs::read(fixtures().join("validity").join(name)).unwrap()
}
fn value(name: &str) -> Value {
    serde_json::from_slice(&fixture(name)).unwrap()
}

/// All the files of a judge, which a test may damage; removed at the end.
struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("oreoreime-validity-{}-{number}", std::process::id());
        let folder = Self(std::env::temp_dir().join(name));
        fs::create_dir_all(&folder.0).unwrap();
        for name in DICTIONARY {
            let whole = fs::read(fixtures().join("morphology/tiny").join(name)).unwrap();
            folder.write(name, &whole);
        }
        folder.write("weights.json", &fixture("weights.json"));
        folder.write("lexicon.bin", &fixture("lexicon.bin"));
        folder
    }
    /// A new file each time: one that is mapped is never changed in place.
    fn write(&self, name: &str, bytes: &[u8]) {
        let _ = fs::remove_file(self.0.join(name));
        fs::write(self.0.join(name), bytes).unwrap();
    }
    fn open(&self) -> Result<Validity> {
        let settings = Settings::parse(&value("profile.json")["validity"])?;
        let (weights, lexicon) = (self.0.join("weights.json"), self.0.join("lexicon.bin"));
        Validity::open(&weights, &lexicon, Analyser::open(&self.0)?, settings)
    }
    fn error(&self) -> ValidityError {
        let error = self.open().err().expect("opened");
        let folder = self.0.to_string_lossy();
        assert!(!error.to_string().contains(folder.as_ref()));
        error
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn list(surfaces: &[&str]) -> Vec<String> {
    surfaces.iter().map(|surface| surface.to_string()).collect()
}

fn near(wanted: &Value, got: &Value, by: f64) -> bool {
    match (wanted, got) {
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| near(a, b, by))
        }
        (Value::Number(a), Value::Number(b)) => {
            (a.as_f64().unwrap() - b.as_f64().unwrap()).abs() <= by
        }
        _ => wanted == got,
    }
}

#[test]
fn answers_are_those_of_validity_py() {
    let mut judge = Folder::new().open().unwrap();
    let rows = value("expected.json");
    let rows = rows.as_array().unwrap();
    assert!(rows.len() > 80);
    for row in rows {
        let request = json!({"reading": row["reading"], "surfaces": row["surfaces"]});
        let got = cli::answer(&mut judge, &request).unwrap();
        assert!(near(&row["features"], &got["features"], 1e-12), "{row}");
        assert!(near(&row["doubts"], &got["doubts"], 1e-9), "{row}");
        assert_eq!(row["order"], got["order"], "{row}");
        assert_eq!(row["doubted"], got["doubted"], "{row}");
        // One at a time, as training asks.
        let surfaces = row["surfaces"].as_array().unwrap();
        if let (Some(first), Some(second)) = (surfaces.first(), surfaces.get(1)) {
            let request =
                json!({"reading": row["reading"], "surface": second, "rank": 2, "first": first});
            let one = cli::answer(&mut judge, &request).unwrap();
            assert_eq!(one["features"], got["features"][1]);
        }
    }
}

#[test]
fn the_first_candidate_never_moves_and_none_is_lost() {
    let mut judge = Folder::new().open().unwrap();
    for row in value("expected.json").as_array().unwrap() {
        let surfaces: Vec<String> = serde_json::from_value(row["surfaces"].clone()).unwrap();
        let judged = apply(Some(&mut judge), surfaces.clone(), "あい");
        assert_eq!(judged.surfaces.first(), surfaces.first());
        assert!(!judge.doubted(&judged.surfaces, &judged.doubts).contains(&0));
        let sorted = |mut list: Vec<String>| {
            list.sort();
            list
        };
        assert_eq!(sorted(judged.surfaces), sorted(surfaces));
    }
}

#[test]
fn the_lexicon_is_made_from_its_sources() {
    let (vocabulary, model) = (fixture("vocabulary.json"), fixture("wordlm.bin"));
    let made = lexicon::build(&vocabulary, &model).unwrap();
    assert_eq!(made, fixture("lexicon.bin"));

    // Of two words with one hash the first is found; the last ID may be unknown.
    let few = |words: &str, count: u32, pairs: &[u64]| {
        let mut model = b"OREWORD5".to_vec();
        model.extend(count.to_le_bytes());
        model.extend((pairs.len() as u32).to_le_bytes());
        model.extend((0..count).flat_map(|n| (10 * n).to_le_bytes()));
        for pair in pairs {
            model.extend(pair.to_le_bytes());
            model.extend(1u32.to_le_bytes());
        }
        lexicon::build(words.as_bytes(), &model)
    };
    let folder = Folder::new();
    let words = r#"["", "山", "川", "山", "海"]"#;
    folder.write("lexicon.bin", &few(words, 4, &[1 << 32 | 2]).unwrap());
    let found = Lexicon::open(&folder.0.join("lexicon.bin")).unwrap();
    assert_eq!(["", "山", "川", "海"].map(|w| found.known(w)), [0, 1, 2, 0]);
    assert_eq!(
        [0, 1, 4, u32::MAX].map(|id| found.log(id)),
        [0.0, 11f64.ln(), 0.0, 0.0]
    );
    assert!(found.pair(1, 2) && !found.pair(2, 1) && !found.pair(1, 3));
    folder.write("lexicon.bin", &few("[]", 0, &[]).unwrap());
    let empty = Lexicon::open(&folder.0.join("lexicon.bin")).unwrap();
    assert!(empty.known("山") == 0 && !empty.pair(1, 2));

    let refused = |made: Result<Vec<u8>>| made.unwrap_err();
    assert!(matches!(
        refused(few(words, 6, &[])),
        ValidityError::Mismatch(_)
    ));
    for bad in [
        few(words, 4, &[2, 1]),
        few(words, 4, &[1, 1]),
        few(r#"["", 1]"#, 2, &[]),
        lexicon::build(&vocabulary, &model[..model.len() - 1]),
        lexicon::build(&vocabulary, &model[..9]),
        lexicon::build(&vocabulary, b"OREWORD4        "),
    ] {
        assert!(matches!(refused(bad), ValidityError::Corrupt(_)));
    }
}

#[test]
fn a_damaged_lexicon_is_refused() {
    let folder = Folder::new();
    let open = || Lexicon::open(&folder.0.join("lexicon.bin"));
    let error = || open().err().expect("opened");
    let whole = fixture("lexicon.bin");
    for place in 0..whole.len() {
        let mut bytes = whole.clone();
        bytes[place] ^= if place % 2 == 0 { 0x01 } else { 0xff };
        folder.write("lexicon.bin", &bytes);
        let error = error();
        // The version is the only part that may be meant.
        let meant = (8..12).contains(&place);
        assert_eq!(
            matches!(error, ValidityError::Unsupported(_)),
            meant,
            "{place}"
        );
        assert!(
            meant || matches!(error, ValidityError::Corrupt(_)),
            "{place}"
        );
    }
    for length in 0..whole.len() {
        folder.write("lexicon.bin", &whole[..length]);
        assert!(matches!(error(), ValidityError::Corrupt(_)), "{length}");
    }
    folder.write("lexicon.bin", &[&whole[..], &[0]].concat());
    assert!(matches!(error(), ValidityError::Corrupt(_)));

    // Tables that would give wrong answers, with a hash that fits them.
    let signed = |change: &dyn Fn(&mut Vec<u8>)| {
        let mut bytes = whole[..whole.len() - 32].to_vec();
        change(&mut bytes);
        let digest = sha256::hex(&bytes);
        bytes.extend((0..32).map(|i| u8::from_str_radix(&digest[2 * i..2 * i + 2], 16).unwrap()));
        folder.write("lexicon.bin", &bytes);
        open().map(|_| ())
    };
    let words = u64::from_le_bytes(whole[16..24].try_into().unwrap()) as usize;
    let pairs = u64::from_le_bytes(whole[24..32].try_into().unwrap()) as usize;
    assert_eq!(signed(&|_| ()), Ok(()));
    let swap = |start: usize| move |bytes: &mut Vec<u8>| bytes[start..start + 16].rotate_left(8);
    let order = Err(ValidityError::Corrupt("lexicon: order".into()));
    assert_eq!(signed(&swap(32)), order);
    assert_eq!(signed(&swap(32 + 8 * words)), order);
    let ids = 32 + 8 * (words + pairs);
    assert_eq!(signed(&|bytes| bytes[ids + 3] = 0xff), order);
    let sizes = Err(ValidityError::Corrupt("lexicon: sizes".into()));
    assert_eq!(signed(&|bytes| bytes[16..32].fill(0xff)), sizes);

    fs::remove_file(folder.0.join("lexicon.bin")).unwrap();
    assert!(matches!(folder.error(), ValidityError::Missing(_)));
    fs::create_dir(folder.0.join("lexicon.bin")).unwrap();
    assert!(matches!(error(), ValidityError::Missing(_)));
    fs::remove_dir(folder.0.join("lexicon.bin")).unwrap();
    let large = fs::File::create(folder.0.join("lexicon.bin")).unwrap();
    large.set_len((256 << 20) + 1).unwrap();
    assert!(matches!(error(), ValidityError::Budget(_)));
}

#[test]
fn damaged_weights_are_refused() {
    let folder = Folder::new();
    let whole = value("weights.json");
    let refused = |field: &str, damaged: Value| {
        let mut weights = whole.clone();
        weights[field] = damaged;
        folder.write("weights.json", weights.to_string().as_bytes());
        folder.error()
    };
    let list = |field: &str| whole[field].as_array().unwrap().clone();
    for field in ["weights", "mean", "scale"] {
        let short = list(field)[1..].to_vec();
        let long = [list(field), vec![json!(1)]].concat();
        let mut other = list(field);
        other[3] = Value::Null;
        for damaged in [
            json!(short),
            json!(long),
            json!(other),
            json!(1),
            Value::Null,
        ] {
            assert!(matches!(refused(field, damaged), ValidityError::Corrupt(_)));
        }
    }
    for scale in [0.0, -1.0] {
        let mut scales = list("scale");
        scales[24] = json!(scale);
        assert!(matches!(
            refused("scale", json!(scales)),
            ValidityError::Corrupt(_)
        ));
    }
    assert!(matches!(
        refused("bias", Value::Null),
        ValidityError::Corrupt(_)
    ));
    let mut names = list("names");
    names.swap(0, 1);
    assert!(matches!(
        refused("names", json!(names)),
        ValidityError::Unsupported(_)
    ));
    assert!(matches!(
        refused("names", json!(names[1..])),
        ValidityError::Unsupported(_)
    ));
    assert!(matches!(
        refused("names", Value::Null),
        ValidityError::Corrupt(_)
    ));

    let text = String::from_utf8(fixture("weights.json")).unwrap();
    for number in ["NaN", "Infinity", "1e999", "-1e999"] {
        let damaged = text.replace("\"bias\": 1.25", &format!("\"bias\": {number}"));
        assert_ne!(damaged, text);
        folder.write("weights.json", damaged.as_bytes());
        assert!(
            matches!(folder.error(), ValidityError::Corrupt(_)),
            "{number}"
        );
    }
    folder.write("weights.json", &text.as_bytes()[..text.len() / 2]);
    assert!(matches!(folder.error(), ValidityError::Corrupt(_)));
    folder.write("weights.json", &vec![b' '; LARGEST_WEIGHTS as usize + 1]);
    assert!(matches!(folder.error(), ValidityError::Budget(_)));
    fs::remove_file(folder.0.join("weights.json")).unwrap();
    assert!(matches!(folder.error(), ValidityError::Missing(_)));
}

#[test]
fn the_weights_of_this_repository_are_read_exactly() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Data/candidate-validity.json");
    let bytes = fs::read(path).unwrap();
    let weights = Weights::parse(&bytes).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    for (field, numbers) in [
        ("weights", weights.weights),
        ("mean", weights.mean),
        ("scale", weights.scale),
    ] {
        let start = text.find(&format!("\"{field}\": [")).unwrap();
        let list = text[start..].split(['[', ']']).nth(1).unwrap();
        let exact: Vec<f64> = list.split(',').map(|n| n.trim().parse().unwrap()).collect();
        assert_eq!(exact, numbers, "{field}");
    }
}

#[test]
fn settings_out_of_range_are_refused() {
    let parse = |threshold: Value, automatic: Value, window: Value| {
        let mut settings = json!({"threshold": threshold, "window": window});
        if !automatic.is_null() {
            settings["automatic_threshold"] = automatic;
        }
        Settings::parse(&settings)
    };
    let without = parse(json!(0.9), Value::Null, json!(20)).unwrap();
    assert_eq!((without.automatic, without.window), (0.9, 20));
    assert!(parse(json!(0.5), json!(0.5), json!(2)).is_ok());
    for (threshold, automatic, window) in [
        (json!(1), Value::Null, json!(20)),
        (json!(0.49), Value::Null, json!(20)),
        (json!(0.9), json!(0.95), json!(20)),
        (json!(0.9), json!(0.4), json!(20)),
        (json!(0.9), json!("0.8"), json!(20)),
        (json!(0.9), Value::Null, json!(1)),
        (json!(0.9), Value::Null, json!(101)),
        (json!(0.9), Value::Null, json!(-3)),
        (Value::Null, Value::Null, json!(20)),
    ] {
        let refused = parse(threshold, automatic, window).unwrap_err();
        assert!(matches!(refused, ValidityError::Unsupported(_)));
    }
    let profile = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Data/engine-profile.json");
    let profile: Value = serde_json::from_slice(&fs::read(profile).unwrap()).unwrap();
    Settings::parse(&profile["validity"]).unwrap();
}

/// Conversion goes on with the candidates as they are.
#[test]
fn without_a_judge_nothing_changes() {
    let surfaces = list(&["山", "川川一", "あア一", "二"]);
    let same = apply(None, surfaces.clone(), "あい");
    assert_eq!((&same.surfaces, same.failed), (&surfaces, None));
    assert_eq!(same.doubts, Doubts::default());

    let folder = Folder::new();
    let whole = fs::read(folder.0.join("sys.dic")).unwrap();
    folder.write("sys.dic", &whole[..whole.len() / 2]);
    assert!(matches!(
        folder.error(),
        ValidityError::Dictionary(MorphologyError::Corrupt(_))
    ));

    // Damage that is only met when a word is looked up: features outside the file.
    let mut bytes = whole.clone();
    let size = |place: usize| u32::from_le_bytes(whole[place..place + 4].try_into().unwrap());
    let (table, length) = (72 + size(24) as usize, size(28) as usize);
    for entry in bytes[table..table + length].chunks_exact_mut(16) {
        entry[8..12].fill(0xff);
    }
    folder.write("sys.dic", &bytes);
    let mut judge = folder.open().unwrap();
    let kept = apply(Some(&mut judge), surfaces.clone(), "あい");
    assert_eq!(kept.surfaces, surfaces);
    assert_eq!(kept.doubts, Doubts::default());
    assert!(matches!(kept.failed, Some(ValidityError::Dictionary(_))));
}

#[test]
fn what_cannot_be_judged_is_not_doubted() {
    let folder = Folder::new();
    let mut judge = folder.open().unwrap();
    let long = "山".repeat(LONGEST_TEXT / 3 + 1);
    let doubts = judge.judge(&["山", &long, "川川一"], "あい").unwrap();
    assert_eq!(doubts.get(&long), Some(0.0));
    assert!(doubts.get("川川一").is_some_and(|doubt| doubt > 0.0));
    let doubts = judge
        .judge(&[long.as_str(), "山", "川川一"], "あい")
        .unwrap();
    assert!(doubts.iter().all(|(_, doubt)| *doubt == 0.0));
    assert_eq!(doubts.iter().count(), 2);

    // Scores past what a float holds, and past what `exp` can take.
    let values = [1.0; COUNT];
    let weights = |weight: f64, bias: f64| Weights {
        weights: [weight; COUNT],
        mean: [0.0; COUNT],
        scale: [1.0; COUNT],
        bias,
    };
    assert_eq!(weights(1e308, 0.0).doubt(&values), 0.0);
    assert_eq!(weights(-1e308, 0.0).doubt(&values), 0.0);
    assert_eq!(weights(0.0, -1e4).doubt(&values), 0.0);
    assert_eq!(weights(0.0, 1e4).doubt(&values), 1.0);
    assert_eq!(weights(0.0, 0.0).doubt(&values), 0.5);
}
