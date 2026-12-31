//! The Rust character model against the scores MLX gave for a tiny made-up
//! model (`Tests/Fixtures/inference`), and its handling of bad files, budgets,
//! cancellation and time.
use super::{kernel::Vector, *};
use crate::v2::stages::NoBackend;
use serde_json::Value;
use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Tests/Fixtures/inference/tiny")
}

fn expected() -> (Vec<String>, Vec<f64>) {
    let value: Value =
        serde_json::from_slice(&fs::read(fixture().with_file_name("tiny-expected.json")).unwrap())
            .unwrap();
    let texts = value["texts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_str().unwrap().to_string())
        .collect();
    let scores = value["scores"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_f64().unwrap())
        .collect();
    (texts, scores)
}

/// Stated before measuring (docs/rust-inference.md).
fn tolerance(reference: f64) -> f64 {
    1e-3 + 1e-4 * reference.abs()
}

fn never() -> impl Fn() -> bool {
    || false
}

fn load(directory: &Path, budget: Budget) -> Result<CharacterModel, InferenceError> {
    CharacterModel::load(directory, Kernel::cpu(), budget)
}

fn kernels() -> Vec<Kernel> {
    #[allow(unused_mut)]
    let mut found = vec![Kernel::Portable];
    found.extend(Vector::detect().map(Kernel::Vector));
    #[cfg(all(feature = "accelerate", target_vendor = "apple"))]
    found.push(Kernel::Accelerate);
    found
}

/// A copy of the fixture to break, removed when dropped.
struct Copy(PathBuf);
impl Copy {
    fn new(name: &str) -> Self {
        let directory =
            std::env::temp_dir().join(format!("oreoreime-inference-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).unwrap();
        for file in [
            "manifest.json",
            artifact::WEIGHTS,
            artifact::CHARACTERS,
            artifact::CONFIG,
        ] {
            fs::copy(fixture().join(file), directory.join(file)).unwrap();
        }
        Self(directory)
    }
    fn path(&self) -> &Path {
        &self.0
    }
    fn read(&self, file: &str) -> Vec<u8> {
        fs::read(self.0.join(file)).unwrap()
    }
    /// Writes a file and records it in the manifest, so that only its content
    /// can be at fault.
    fn replace(&self, file: &str, bytes: &[u8]) {
        fs::write(self.0.join(file), bytes).unwrap();
        let mut manifest: Value = serde_json::from_slice(&self.read("manifest.json")).unwrap();
        manifest["artifacts"][file] = serde_json::json!({
            "sha256": sha256::hex(bytes),
            "bytes": bytes.len(),
        });
        self.manifest(&manifest);
    }
    fn manifest(&self, manifest: &Value) {
        fs::write(
            self.0.join("manifest.json"),
            serde_json::to_vec(manifest).unwrap(),
        )
        .unwrap();
    }
}
impl Drop for Copy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A safetensors file with one header changed.
fn with_header(bytes: &[u8], change: impl FnOnce(&mut serde_json::Map<String, Value>)) -> Vec<u8> {
    let length = u64::from_le_bytes(bytes[..8].try_into().unwrap()) as usize;
    let mut header: serde_json::Map<String, Value> =
        serde_json::from_slice(&bytes[8..8 + length]).unwrap();
    change(&mut header);
    let text = serde_json::to_vec(&header).unwrap();
    let mut out = (text.len() as u64).to_le_bytes().to_vec();
    out.extend(text);
    out.extend(&bytes[8 + length..]);
    out
}

#[test]
fn scores_match_mlx_within_the_stated_tolerance() {
    let (texts, scores) = expected();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    for kernel in kernels() {
        let mut model = CharacterModel::load(&fixture(), kernel, Budget::default()).unwrap();
        let got = model.score(&texts, &never()).unwrap();
        for (i, (a, b)) in got.iter().zip(&scores).enumerate() {
            assert!(
                (a - b).abs() <= tolerance(*b),
                "{kernel:?} text {i}: {a} {b}"
            );
        }
        // Texts whose reference costs differ clearly keep their order.
        for i in 0..scores.len() {
            for j in i + 1..scores.len() {
                if (scores[i] - scores[j]).abs()
                    > 2.0 * (tolerance(scores[i]) + tolerance(scores[j]))
                {
                    assert_eq!(got[i] < got[j], scores[i] < scores[j], "{i} {j}");
                }
            }
        }
    }
}

#[test]
fn threads_and_passes_do_not_change_a_score() {
    let (texts, _) = expected();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    let score = |threads, rows_per_pass| {
        let budget = Budget {
            threads,
            rows_per_pass,
            ..Budget::default()
        };
        load(&fixture(), budget)
            .unwrap()
            .score(&texts, &never())
            .unwrap()
    };
    let one = score(1, 1 << 16);
    assert_eq!(one, score(3, 1 << 16));
    assert_eq!(one, score(7, 128));
    // A text scores the same alone as among others.
    let mut model = load(&fixture(), Budget::default()).unwrap();
    for (i, text) in texts.iter().enumerate() {
        assert_eq!(model.score(&[text], &never()).unwrap()[0], one[i]);
    }
    assert!(model.score(&[], &never()).unwrap().is_empty());
}

#[test]
fn vector_instructions_agree_with_plain_rust() {
    let Some(vector) = Vector::detect() else {
        return;
    };
    let texts = alike();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    let score = |kernel| {
        CharacterModel::load(&fixture(), kernel, Budget::default())
            .unwrap()
            .score(&texts, &never())
            .unwrap()
    };
    let (plain, fused) = (score(Kernel::Portable), score(Kernel::Vector(vector)));
    for (a, b) in fused.iter().zip(&plain) {
        assert!((a - b).abs() <= 1e-5 * b.abs().max(1.0), "{a} {b}");
    }
}

/// Made-up candidates of one reading: common beginnings, one text the beginning
/// of another, duplicates, unseen characters, and more than one chunk.
fn alike() -> Vec<String> {
    let mut found = vec![String::new(), "あ".into(), "xy".into()];
    for a in ["かき", "かく", "☃く", "き"] {
        for b in ["", "けこ", "けさし", "☃"] {
            for c in ["", "すせ", "す。"] {
                found.push(format!("{a}{b}{c}"));
            }
        }
    }
    for end in ["", "あ", "い", "いう"] {
        found.push("なにぬ".repeat(42) + "ね" + end);
        found.push("なにぬ".repeat(85) + end);
    }
    found.extend(found.clone().into_iter().step_by(5));
    found
}

#[test]
fn shared_beginnings_cost_what_they_cost_alone() {
    let texts = alike();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    for kernel in kernels() {
        let load = |threads, rows_per_pass| {
            let budget = Budget {
                threads,
                rows_per_pass,
                ..Budget::default()
            };
            CharacterModel::load(&fixture(), kernel, budget).unwrap()
        };
        // One text at a time shares nothing: the direct computation.
        let mut model = load(1, 1024);
        let mut direct = 0;
        let alone: Vec<f64> = texts
            .iter()
            .map(|text| {
                let cost = model.score(&[text], &never()).unwrap()[0];
                direct += model.last_rows();
                cost
            })
            .collect();
        for (threads, rows_per_pass) in [(1, 1024), (1, 128), (2, 200), (5, 1024), (8, 128)] {
            let mut model = load(threads, rows_per_pass);
            let got = model.score(&texts, &never()).unwrap();
            assert!(model.last_rows() < direct, "{kernel:?} shares nothing");
            if kernel.is_exact() {
                assert_eq!(got, alone, "{kernel:?} {threads} {rows_per_pass}");
            }
            for (a, b) in got.iter().zip(&alone) {
                assert!((a - b).abs() <= tolerance(*b), "{kernel:?}: {a} {b}");
            }
        }
        // Every distinct beginning is computed once when one thread has them all.
        let mut model = load(1, 1 << 16);
        model.score(&texts, &never()).unwrap();
        let chunks = Transformer::chunks(&texts, &model.ids);
        let distinct: std::collections::HashSet<&[u32]> = chunks
            .iter()
            .flat_map(|c| (1..=c.rows()).map(|n| &c.ids[..n]))
            .collect();
        assert_eq!(model.last_rows(), distinct.len());
    }
}

#[test]
fn typing_reuses_rows_without_changing_a_cost() {
    let all = alike();
    // One reading after another: longer, shorter, unrelated, and none.
    let requests: Vec<Vec<&str>> = [&all[..5], &all[..20], &all[10..], &all[3..9], &[], &all[..]]
        .iter()
        .map(|texts| texts.iter().map(String::as_str).collect())
        .collect();
    let zero = CharacterModel::load(&fixture(), Kernel::cpu(), Budget::default())
        .unwrap()
        .transformer
        .state_bytes();
    for kernel in kernels() {
        for (threads, rows_per_pass, max_memory_bytes) in [
            (1, 1024, 8 << 20),
            (3, 200, 8 << 20),
            (2, 128, 9 * zero),
            (1, 1024, 0),
        ] {
            let budget = Budget {
                threads,
                rows_per_pass,
                max_memory_bytes,
                ..Budget::default()
            };
            let mut plain = CharacterModel::load(&fixture(), kernel, budget.clone()).unwrap();
            let mut typing = CharacterModel::load(&fixture(), kernel, budget).unwrap();
            for texts in &requests {
                let want = plain.score(texts, &never()).unwrap();
                assert_eq!(typing.score_typing(texts, &never()).unwrap(), want);
                assert!(typing.memory_bytes() <= max_memory_bytes);
                // Threads repeat beginnings where they are split, which differs.
                assert!(threads > 1 || typing.last_rows() <= plain.last_rows());
                assert_eq!(plain.memory_bytes(), 0);
            }
            let texts = &requests[5];
            typing.score_typing(texts, &never()).unwrap();
            if kernel.is_exact() && max_memory_bytes == 8 << 20 {
                // The same again: nothing is left to compute.
                assert_eq!(typing.last_rows(), 0);
            }
        }
    }
}

#[test]
fn input_that_may_not_be_kept_is_not() {
    let mut model = load(&fixture(), Budget::default()).unwrap();
    model.score(&["かきくけこ"], &never()).unwrap();
    assert_eq!(model.memory_bytes(), 0);
    model.score_typing(&["かき"], &never()).unwrap();
    let held = model.memory_bytes();
    assert!(held > 0);
    // Protected input neither uses what is held nor adds to it.
    model.score(&["かきく"], &never()).unwrap();
    assert_eq!((model.last_rows(), model.memory_bytes()), (4, held));
    model.score_typing(&["かきく"], &never()).unwrap();
    assert_eq!(model.last_rows(), 1);
    // Given up: what there was stays usable.
    let held = model.memory_bytes();
    assert!(model.score_typing(&["き"], &|| true).is_err());
    assert_eq!(model.memory_bytes(), held);
    // Only the last request is held.
    model.score_typing(&["き"], &never()).unwrap();
    model.score_typing(&["かきく"], &never()).unwrap();
    assert_eq!(model.last_rows(), 3);
    model.score_typing(&[], &never()).unwrap();
    assert_eq!(model.memory_bytes(), 0);
    model.score_typing(&["かきく"], &never()).unwrap();
    assert_eq!(model.last_rows(), 4);
}

#[test]
fn corrupted_or_mismatched_files_are_refused() {
    let weights = fs::read(fixture().join(artifact::WEIGHTS)).unwrap();
    let check = |name: &str, setup: &dyn Fn(&Copy), expect: &dyn Fn(&InferenceError) -> bool| {
        let copy = Copy::new(name);
        setup(&copy);
        match load(copy.path(), Budget::default()) {
            Ok(_) => panic!("{name}: loaded"),
            Err(error) => assert!(expect(&error), "{name}: {error:?}"),
        }
    };
    use InferenceError as E;
    // Changed after the manifest was written.
    check(
        "flipped",
        &|c| {
            let mut bytes = c.read(artifact::WEIGHTS);
            let last = bytes.len() - 1;
            bytes[last] ^= 1;
            fs::write(c.path().join(artifact::WEIGHTS), bytes).unwrap();
        },
        &|e| *e == E::Mismatch(artifact::WEIGHTS),
    );
    check(
        "characters",
        &|c| fs::write(c.path().join(artifact::CHARACTERS), "[]").unwrap(),
        &|e| *e == E::Mismatch(artifact::CHARACTERS),
    );
    check(
        "missing",
        &|c| fs::remove_file(c.path().join(artifact::CONFIG)).unwrap(),
        &|e| matches!(e, E::Missing(n) if n == artifact::CONFIG),
    );
    check(
        "unlisted",
        &|c| {
            let mut m: Value = serde_json::from_slice(&c.read("manifest.json")).unwrap();
            m["artifacts"]
                .as_object_mut()
                .unwrap()
                .remove(artifact::WEIGHTS);
            c.manifest(&m);
        },
        &|e| matches!(e, E::Manifest(_)),
    );
    for (name, key, value) in [
        ("incomplete", "status", Value::from("running")),
        ("pretrained", "pretrained_weights_used", Value::Bool(true)),
        ("external", "external_engine_assets_used", Value::Bool(true)),
    ] {
        check(
            name,
            &|c| {
                let mut m: Value = serde_json::from_slice(&c.read("manifest.json")).unwrap();
                m[key] = value.clone();
                c.manifest(&m);
            },
            &|e| matches!(e, E::Manifest(_)),
        );
    }
    check(
        "manifest",
        &|c| fs::write(c.path().join("manifest.json"), "{").unwrap(),
        &|e| matches!(e, E::Manifest(_)),
    );
    // Recorded in the manifest, but malformed.
    check(
        "truncated",
        &|c| c.replace(artifact::WEIGHTS, &weights[..weights.len() - 4]),
        &|e| matches!(e, E::Corrupt(_)),
    );
    check(
        "header",
        &|c| c.replace(artifact::WEIGHTS, &[255; 16]),
        &|e| matches!(e, E::Corrupt(_)),
    );
    check(
        "float16",
        &|c| {
            let bytes = with_header(&weights, |h| {
                h["output_norm.weight"]["dtype"] = "F16".into();
            });
            c.replace(artifact::WEIGHTS, &bytes)
        },
        &|e| matches!(e, E::Unsupported(_)),
    );
    check(
        "overlap",
        &|c| {
            let bytes = with_header(&weights, |h| {
                let other = h["tokens.weight"]["data_offsets"].clone();
                let size = 16 * 4;
                let begin = other[0].as_u64().unwrap();
                h["output_norm.weight"]["data_offsets"] = serde_json::json!([begin, begin + size]);
            });
            c.replace(artifact::WEIGHTS, &bytes)
        },
        &|e| matches!(e, E::Corrupt(_)),
    );
    check(
        "extra",
        &|c| {
            let bytes = with_header(&weights, |h| {
                let entry = h["output_norm.weight"].clone();
                h.insert("bias".into(), entry);
            });
            c.replace(artifact::WEIGHTS, &bytes)
        },
        &|e| matches!(e, E::Unsupported(_)),
    );
    check(
        "not-finite",
        &|c| {
            let mut bytes = weights.clone();
            let last = bytes.len();
            bytes[last - 4..].copy_from_slice(&f32::NAN.to_le_bytes());
            c.replace(artifact::WEIGHTS, &bytes)
        },
        &|e| matches!(e, E::Corrupt(_)),
    );
    check(
        "shape",
        &|c| {
            c.replace(
                artifact::CONFIG,
                br#"{"vocabulary":40,"width":16,"layers":3,"heads":2,"hidden":24}"#,
            )
        },
        &|e| matches!(e, E::Corrupt(_) | E::Unsupported(_)),
    );
    check(
        "width",
        &|c| {
            c.replace(
                artifact::CONFIG,
                br#"{"vocabulary":40,"width":32,"layers":2,"heads":2,"hidden":24}"#,
            )
        },
        &|e| matches!(e, E::Unsupported(_)),
    );
    check(
        "vocabulary",
        &|c| {
            c.replace(
                artifact::CHARACTERS,
                serde_json::to_string(&vec!["a"; 41]).unwrap().as_bytes(),
            )
        },
        &|e| matches!(e, E::Corrupt(_)),
    );
    check(
        "size",
        &|c| {
            let mut m: Value = serde_json::from_slice(&c.read("manifest.json")).unwrap();
            m["artifacts"][artifact::CONFIG]["bytes"] = 1.into();
            c.manifest(&m);
        },
        &|e| *e == E::Mismatch(artifact::CONFIG),
    );
}

#[test]
fn errors_never_carry_input_or_paths() {
    let copy = Copy::new("message");
    fs::remove_file(copy.path().join(artifact::WEIGHTS)).unwrap();
    let message = load(copy.path(), Budget::default())
        .err()
        .unwrap()
        .to_string();
    assert!(
        !message.contains(&*copy.path().to_string_lossy()),
        "{message}"
    );
    let mut model = load(&fixture(), Budget::default()).unwrap();
    let cancel = || true;
    let error: V2Error = model.score(&["ひみつ"], &cancel).unwrap_err().into();
    assert!(matches!(error, V2Error::Cancelled));
}

#[test]
fn budgets_are_checked_before_the_work() {
    use InferenceError as E;
    let small = |change: &dyn Fn(&mut Budget)| {
        let mut budget = Budget::default();
        change(&mut budget);
        load(&fixture(), budget).err()
    };
    assert!(matches!(
        small(&|b| b.max_file_bytes = 1000),
        Some(E::Budget(_))
    ));
    assert!(matches!(
        small(&|b| b.max_parameters = 1000),
        Some(E::Budget(_))
    ));
    assert!(matches!(
        small(&|b| b.max_scratch_bytes = 1000),
        Some(E::Budget(_))
    ));
    assert!(matches!(small(&|b| b.threads = 0), Some(E::Budget(_))));
    // A tight working memory makes passes smaller, not scores different.
    let (texts, scores) = expected();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    let tight = Budget {
        max_scratch_bytes: 256 << 10,
        threads: 2,
        ..Budget::default()
    };
    let mut model = load(&fixture(), tight.clone()).unwrap();
    let got = model.score(&texts, &never()).unwrap();
    assert!(model.last_scratch_bytes() <= tight.max_scratch_bytes);
    assert!(model.last_scratch_bytes() > 0);
    for (a, b) in got.iter().zip(&scores) {
        assert!((a - b).abs() <= tolerance(*b));
    }
    // Room for one chunk only: fewer threads, still within the budget.
    let one = model.transformer.scratch_bytes(128, Kernel::cpu());
    let mut model = load(
        &fixture(),
        Budget {
            max_scratch_bytes: one + 100,
            threads: 8,
            ..Budget::default()
        },
    )
    .unwrap();
    assert_eq!(model.score(&texts, &never()).unwrap(), got);
    assert!(model.last_scratch_bytes() <= one + 100);
    // No room to hold rows either, so typing holds none.
    assert_eq!(model.score_typing(&texts, &never()).unwrap(), got);
    assert!(model.last_scratch_bytes() <= one + 100);
    assert_eq!(model.memory_bytes(), 0);
}

#[test]
fn cancellation_and_timeout_stop_between_passes() {
    // Beginning differently, so that they are too many rows for one pass.
    let starts: Vec<char> = "かきくけこさしすせそたちつてと".chars().collect();
    let many: Vec<String> = (0..200)
        .map(|i| {
            let start: String = [starts[i % 15], starts[i / 15]].iter().collect();
            start + &"あいうえお".repeat(1 + i % 20)
        })
        .collect();
    let texts: Vec<&str> = many.iter().map(String::as_str).collect();
    let budget = Budget {
        rows_per_pass: 256,
        threads: 2,
        ..Budget::default()
    };
    let mut model = load(&fixture(), budget.clone()).unwrap();
    // Given up after the first pass: no second pass is computed.
    let asked = Cell::new(0);
    let cancel = || {
        asked.set(asked.get() + 1);
        asked.get() > 1
    };
    assert_eq!(model.score(&texts, &cancel), Err(InferenceError::Cancelled));
    assert_eq!(asked.get(), 2);
    // Still usable afterwards, with the same results.
    let after = model.score(&texts, &never()).unwrap();
    assert_eq!(
        after,
        load(&fixture(), budget.clone())
            .unwrap()
            .score(&texts, &never())
            .unwrap()
    );
    let mut late = load(
        &fixture(),
        Budget {
            timeout: Some(Duration::from_nanos(1)),
            ..budget
        },
    )
    .unwrap();
    assert_eq!(late.score(&texts, &never()), Err(InferenceError::Timeout));
    let timeout: V2Error = InferenceError::Timeout.into();
    assert!(matches!(timeout, V2Error::Timeout));
}

#[test]
fn files_are_closed_and_memory_released() {
    // Loaded models keep no file open: replacing the files changes nothing
    // until the next load, which then refuses them.
    let copy = Copy::new("release");
    let mut model = load(copy.path(), Budget::default()).unwrap();
    let first = model.score(&["あいう"], &never()).unwrap();
    fs::write(copy.path().join(artifact::WEIGHTS), b"replaced").unwrap();
    assert_eq!(model.score(&["あいう"], &never()).unwrap(), first);
    assert_eq!(
        load(copy.path(), Budget::default()).err(),
        Some(InferenceError::Mismatch(artifact::WEIGHTS))
    );
    // Working memory lives only during a call; the weights are all that stays.
    // Each matrix is held once, its last panel filled up.
    let config = model.transformer.config;
    let matrices = 1 + 4 * config.layers;
    let filled = matrices * 15 * config.width.max(config.hidden) * 4;
    assert!(model.weight_bytes() >= config.parameters() * 4);
    assert!(model.weight_bytes() <= config.parameters() * 4 + filled);
    drop(model);
    // Threads are joined before `score` returns, even when it fails.
    let mut model = load(
        &fixture(),
        Budget {
            threads: 4,
            ..Budget::default()
        },
    )
    .unwrap();
    let cancel = || true;
    assert!(model.score(&["あ"; 64], &cancel).is_err());
    assert!(model.score(&["あ"; 64], &never()).is_ok());
}

#[test]
fn offered_to_v2_as_an_inference_backend() {
    let (texts, scores) = expected();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    let mut backend = RustBackend::new(load(&fixture(), Budget::default()).unwrap());
    let backend: &mut dyn InferenceBackend = &mut backend;
    assert_eq!(backend.name(), "rust-cpu");
    assert!(backend.available());
    let got = backend.score(&texts, &never()).unwrap();
    for (a, b) in got.iter().zip(&scores) {
        assert!((a - b).abs() <= tolerance(*b));
    }
    // The default stays without a model.
    assert!(!NoBackend.available());
}
