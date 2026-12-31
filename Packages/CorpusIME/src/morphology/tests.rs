//! With the made-up dictionary of `Tests/Fixtures/morphology`, whose answers are
//! fugashi's (`Tests/NeuralToolsTests/test_morphology_parity.py`).
use super::*;
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

const FILES: [&str; 5] = ["sys.dic", "unk.dic", "char.bin", "matrix.bin", "dicrc"];

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Tests/Fixtures/morphology")
}

/// A copy of the dictionary that a test may damage; removed at the end.
struct Copy(PathBuf);
impl Copy {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "oreoreime-morphology-{}-{number}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        for name in FILES {
            fs::copy(fixture().join("tiny").join(name), path.join(name)).unwrap();
        }
        Self(path)
    }
    fn bytes(&self, name: &str) -> Vec<u8> {
        fs::read(self.0.join(name)).unwrap()
    }
    /// A new file each time: one that is mapped is never changed in place.
    fn write(&self, name: &str, bytes: &[u8]) {
        let _ = fs::remove_file(self.0.join(name));
        fs::write(self.0.join(name), bytes).unwrap();
    }
    fn error(&self) -> MorphologyError {
        let error = Analyser::open(&self.0).err().expect("opened");
        let folder = self.0.to_string_lossy();
        assert!(!error.to_string().contains(folder.as_ref()));
        error
    }
}
impl Drop for Copy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn expected() -> Vec<(String, Value)> {
    let path = fixture().join("tiny-expected.json");
    let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let answers = saved["answers"].as_array().unwrap();
    let whole = |row: &Value| {
        let words = row[1].as_array().unwrap().iter().map(|word| {
            let number = word[2].as_u64().unwrap() as usize;
            serde_json::json!([word[0], word[1], saved["features"][number]])
        });
        (row[0].as_str().unwrap().to_owned(), words.collect())
    };
    answers.iter().map(whole).collect()
}

fn answer(analyser: &Analyser, lattice: &mut Lattice, text: &str) -> Result<Value> {
    let tokens = analyser.analyse(text, lattice)?;
    tokens
        .iter()
        .map(|t| {
            let features = analyser.features(t)?;
            Ok(serde_json::json!([
                text[t.start..t.end],
                t.unknown,
                features
            ]))
        })
        .collect()
}

#[test]
fn answers_are_those_of_fugashi() {
    let analyser = Analyser::open(&fixture().join("tiny")).unwrap();
    let mut lattice = Lattice::default();
    let rows = expected();
    assert!(rows.len() > 400);
    for (text, wanted) in rows {
        assert_eq!(
            answer(&analyser, &mut lattice, &text).unwrap(),
            wanted,
            "{text:?}"
        );
    }
}

#[test]
fn features_are_split_as_csv() {
    for (line, fields) in [
        ("", vec![""]),
        ("a,,b", vec!["a", "", "b"]),
        (r#"a,"0,1",b"#, vec!["a", "0,1", "b"]),
        (r#""say ""x""""#, vec![r#"say "x""#]),
        (r#"a"b,"","c"d"#, vec![r#"a"b"#, "", "cd"]),
        (r#""open,"#, vec!["open,"]),
    ] {
        assert_eq!(features::split(line), fields, "{line}");
    }
}

#[test]
fn files_cut_short_are_refused() {
    let copy = Copy::new();
    for name in FILES {
        let whole = copy.bytes(name);
        let step = (whole.len() / 40).max(1);
        for length in (0..whole.len()).step_by(step).chain([whole.len() - 1]) {
            // `dicrc` is a text; it may lose what comes after the charset.
            let charset = b"dictionary-charset = utf8";
            if name == "dicrc" && whole[..length].windows(charset.len()).any(|w| w == charset) {
                continue;
            }
            copy.write(name, &whole[..length]);
            copy.error();
        }
        let longer = [&whole[..], &[0]].concat();
        copy.write(name, &longer);
        assert!(name == "dicrc" || matches!(copy.error(), MorphologyError::Corrupt(_)));
        copy.write(name, &whole);
        fs::remove_file(copy.0.join(name)).unwrap();
        // The connection costs are opened first.
        assert_eq!(copy.error(), MorphologyError::Missing(name.into()));
        copy.write(name, &whole);
    }
    Analyser::open(&copy.0).unwrap();
}

/// Whatever a byte is changed to, the dictionary is refused, or a text is, or
/// the answer is made of whole pieces of the text in order. Nothing panics.
#[test]
fn damaged_files_never_break_out() {
    let copy = Copy::new();
    let mut analyser = Analyser::open(&copy.0).unwrap();
    let mut lattice = Lattice::default();
    let texts = [
        "山川アイ一二ab、か\u{3099}𠮷川",
        "ZZZ あいう\u{ffff}",
        "一山ーアイウab",
    ];
    let mut check = |analyser: &Analyser| {
        for text in texts {
            let Ok(tokens) = analyser.analyse(text, &mut lattice) else {
                continue;
            };
            let mut end = 0;
            for token in tokens {
                assert!(token.start >= end && token.end > token.start);
                end = token.end;
                assert!(text.get(token.start..token.end).is_some());
                let _ = analyser.features(&token);
            }
        }
    };
    for (name, kind) in [("sys.dic", 0), ("unk.dic", 2)] {
        let whole = copy.bytes(name);
        for place in 0..whole.len() {
            // Every bit of a byte everywhere, single ones here and there.
            let changes: &[u8] = if place % 7 == 0 {
                &[0xff, 0x80, 0x01]
            } else {
                &[0xff]
            };
            for change in changes {
                let mut bytes = whole.clone();
                bytes[place] ^= change;
                copy.write(name, &bytes);
                let Ok(damaged) = Dictionary::map(&copy.0, name, kind, LARGEST_SYSTEM) else {
                    continue;
                };
                if kind == 0 {
                    let kept = std::mem::replace(&mut analyser.system, damaged);
                    check(&analyser);
                    analyser.system = kept;
                } else {
                    let kept = std::mem::replace(&mut analyser.unknown, damaged);
                    check(&analyser);
                    analyser.unknown = kept;
                }
            }
        }
        copy.write(name, &whole);
    }
    for (name, step) in [("matrix.bin", 1), ("char.bin", 997)] {
        let whole = copy.bytes(name);
        for place in (0..whole.len()).step_by(step).chain(0..40) {
            let mut bytes = whole.clone();
            bytes[place] ^= 0xff;
            copy.write(name, &bytes);
            if let Ok(damaged) = Analyser::open(&copy.0) {
                check(&damaged);
            }
        }
        copy.write(name, &whole);
    }
}

#[test]
fn files_that_do_not_belong_together_are_refused() {
    let copy = Copy::new();
    let matrix = copy.bytes("matrix.bin");
    // The same size in all, with the two counts exchanged.
    let turned = [&matrix[2..4], &matrix[..2], &matrix[4..]].concat();
    copy.write("matrix.bin", &turned);
    assert!(matches!(copy.error(), MorphologyError::Mismatch(_)));
    copy.write("matrix.bin", &matrix);

    let (system, unknown) = (copy.bytes("sys.dic"), copy.bytes("unk.dic"));
    copy.write("sys.dic", &unknown);
    copy.write("unk.dic", &system);
    assert!(matches!(copy.error(), MorphologyError::Unsupported(_)));
    copy.write("sys.dic", &system);
    copy.write("unk.dic", &unknown);

    // A kind of character that has no unknown words.
    let mut kinds = copy.bytes("char.bin");
    kinds[4] = b'X';
    copy.write("char.bin", &kinds);
    assert!(matches!(copy.error(), MorphologyError::Mismatch(_)));
}

#[test]
fn settings_that_would_change_answers_are_refused() {
    let copy = Copy::new();
    let plain = String::from_utf8(copy.bytes("dicrc")).unwrap();
    for line in [
        "userdic = other.dic",
        "unk-feature = x",
        "dictionary-charset = euc-jp",
    ] {
        copy.write("dicrc", format!("{plain}{line}\n").as_bytes());
        assert!(
            matches!(copy.error(), MorphologyError::Unsupported(_)),
            "{line}"
        );
        copy.write("dicrc", format!("{plain};{line}\n").as_bytes());
        Analyser::open(&copy.0).unwrap();
    }
    copy.write("dicrc", b"cost-factor = 700\n");
    assert!(matches!(copy.error(), MorphologyError::Corrupt(_)));
}

#[test]
fn sizes_are_limited() {
    let copy = Copy::new();
    for name in ["unk.dic", "char.bin", "dicrc"] {
        let whole = copy.bytes(name);
        let file = fs::File::create(copy.0.join(name)).unwrap();
        file.set_len(LARGEST_SMALL + 1).unwrap();
        assert!(matches!(copy.error(), MorphologyError::Budget(_)));
        copy.write(name, &whole);
    }
    let analyser = Analyser::open(&copy.0).unwrap();
    let mut lattice = Lattice::default();
    let long = "a".repeat(LONGEST_TEXT + 1);
    assert!(analyser
        .analyse(&long[1..], &mut lattice)
        .is_ok_and(|t| !t.is_empty()));
    let refused = analyser.analyse(&long, &mut lattice).unwrap_err();
    assert!(matches!(refused, MorphologyError::Budget(_)));
    // The room taken by a long text is given back.
    assert!(lattice.is_small());
}

#[test]
fn one_map_of_the_costs_is_shared() {
    let (one, other) = (Copy::new(), Copy::new());
    let record = |copy: &Copy, hash: &str| {
        let manifest = serde_json::json!({"artifacts": {"matrix.bin": {"sha256": hash}}});
        copy.write("manifest.json", manifest.to_string().as_bytes());
    };
    let refused = |one: &Copy, other: &Copy| Matrix::open_same(&one.0, &other.0).err().unwrap();
    assert!(matches!(refused(&one, &other), MorphologyError::Missing(_)));
    record(&one, "aa");
    record(&other, "bb");
    assert!(matches!(
        refused(&one, &other),
        MorphologyError::Mismatch(_)
    ));
    record(&other, "aa");
    fs::remove_file(one.0.join("matrix.bin")).unwrap();
    let matrix = Arc::new(Matrix::open_same(&one.0, &other.0).unwrap());
    let first = Analyser::with_matrix(&one.0, matrix.clone()).unwrap();
    let second = Analyser::with_matrix(&other.0, matrix.clone()).unwrap();
    assert_eq!(Arc::strong_count(&matrix), 3);
    let mut lattice = Lattice::default();
    for (text, wanted) in expected().into_iter().take(100) {
        assert_eq!(answer(&first, &mut lattice, &text).unwrap(), wanted);
        assert_eq!(answer(&second, &mut lattice, &text).unwrap(), wanted);
    }
}
