//! `character-model`: trains the character transformer as `train.py` does, on the
//! CPU with Accelerate.
//!
//!   character-model --output NEW_DIRECTORY [--data build/data/corpus-neural-data-v5]
//!                   [--steps 24000] [--batch-size 32] [--checkpoint-every 1000]
//!                   [--threads 8]
//!
//! The same data, shape, seed and schedule: AdamW (rate 0.001, betas 0.9 and 0.95,
//! weight decay 0.01, no bias correction, as MLX has it), the global norm of the
//! gradient cut to 1, 200 steps of warm-up and then a cosine down to a tenth. The
//! rows of each step are those that numpy's generator gives `train.py`. Only the
//! starting weights differ: MLX's generator is not reproduced.
//!
//! The directory holds what `train.py` writes: `config.json`, `characters.json`,
//! `Licenses`, a checkpoint every so many steps, `best.safetensors` (the lowest loss
//! on the first 640 validation rows), `history.json` and `manifest.json`, which
//! `src/inference` and `scorer.py` read.
use crate::{
    arguments::Arguments,
    blas,
    character_model::{Batch, Shape, Weights, POSITIONS},
    manifest,
    pcg::Pcg64,
    Result,
};
use oreoreime_core::sha256;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const SEED: u64 = 20_261_228;
const RATE: f64 = 0.001;
const BETAS: (f64, f64) = (0.9, 0.95);
const EPSILON: f64 = 1e-8;
const DECAY: f64 = 0.01;
const WARM_UP: f64 = 200.0;
const VALIDATION_ROWS: usize = 640;
const DATA: &str = "build/data/corpus-neural-data-v5";
/// The SHA-256 of `Python/model.py`, which both workers ask of a model's
/// `model_source_sha256`: the model they compute. This one computes the same; the
/// hash of its own code is `trainer_model_sha256`. It stays the name of that model
/// when `model.py` is gone.
pub const MODEL_SOURCE: &str = "98586030ccc14d87c5c2eaacb3a052ff29ae69d45829fd83acb972eddf017dbd";

/// What a run is asked to do.
pub struct Settings {
    pub shape: Shape,
    pub steps: usize,
    pub batch: usize,
    pub every: usize,
    pub threads: usize,
}

/// The rate of step `index`, counted from 1, as `train.py` sets it.
pub fn rate(index: usize, steps: usize) -> f64 {
    let warm = (index as f64 / WARM_UP).min(1.0);
    let cosine = 0.5 * (1.0 + (std::f64::consts::PI * index as f64 / steps as f64).cos());
    RATE * warm * (0.1 + 0.9 * cosine)
}

/// Scales the gradient so that its global norm is at most 1, as `clip_grad_norm`
/// does; gives the norm before.
pub fn clip(gradient: &mut Weights<f32>) -> f64 {
    let norm = gradient.squares().sqrt();
    let factor = (1.0 / (norm + 1e-6)).min(1.0) as f32;
    for value in gradient.tensors.iter_mut().flatten() {
        *value *= factor;
    }
    norm
}

/// AdamW of MLX: w ← w·(1 − rate·decay), then w ← w − rate·m/(√v + ε).
pub struct Adam {
    m: Weights<f32>,
    v: Weights<f32>,
}

impl Adam {
    pub fn new(shape: Shape) -> Self {
        Self {
            m: Weights::zeros(shape),
            v: Weights::zeros(shape),
        }
    }

    pub fn step(&mut self, weights: &mut Weights<f32>, gradient: &Weights<f32>, rate: f32) {
        let (b1, b2) = (BETAS.0 as f32, BETAS.1 as f32);
        let (c1, c2) = ((1.0 - BETAS.0) as f32, (1.0 - BETAS.1) as f32);
        let keep = 1.0 - rate * DECAY as f32;
        let epsilon = EPSILON as f32;
        let tensors = weights.tensors.iter_mut().zip(&gradient.tensors);
        for ((w, g), (m, v)) in
            tensors.zip(self.m.tensors.iter_mut().zip(self.v.tensors.iter_mut()))
        {
            for (((w, g), m), v) in w.iter_mut().zip(g).zip(m.iter_mut()).zip(v.iter_mut()) {
                *m = b1 * *m + c1 * *g;
                *v = b2 * *v + c2 * *g * *g;
                *w = *w * keep - rate * *m / (v.sqrt() + epsilon);
            }
        }
    }
}

/// The weights as MLX's `save_weights` writes them: a JSON header with the names in
/// order and `"__metadata__": null`, padded with spaces to a multiple of 8, then the
/// tensors as little-endian F32 in the same order.
pub fn safetensors(weights: &Weights<f32>) -> Vec<u8> {
    let mut named: Vec<(String, Vec<usize>, &Vec<f32>)> = Vec::new();
    for ((name, shape), values) in weights.shape.tensors().into_iter().zip(&weights.tensors) {
        named.push((name, shape, values));
    }
    named.sort_by(|a, b| a.0.cmp(&b.0));
    let mut header = String::from("{\"__metadata__\":null");
    let mut offset = 0;
    for (name, shape, values) in &named {
        let shape: Vec<String> = shape.iter().map(usize::to_string).collect();
        let end = offset + 4 * values.len();
        header += &format!(
            ",\"{name}\":{{\"data_offsets\":[{offset},{end}],\"dtype\":\"F32\",\"shape\":[{}]}}",
            shape.join(",")
        );
        offset = end;
    }
    header.push('}');
    while header.len() % 8 != 0 {
        header.push(' ');
    }
    let mut bytes = Vec::with_capacity(8 + header.len() + offset);
    bytes.extend((header.len() as u64).to_le_bytes());
    bytes.extend(header.as_bytes());
    for (_, _, values) in named {
        for value in values {
            bytes.extend(value.to_le_bytes());
        }
    }
    bytes
}

/// A time as Python's `datetime.now(timezone.utc).isoformat()` writes it.
fn moment(time: SystemTime) -> String {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let (days, rest) = ((since.as_secs() / 86_400) as i64, since.as_secs() % 86_400);
    // Days to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:06}+00:00",
        rest / 3600,
        rest / 60 % 60,
        rest % 60,
        since.subsec_micros()
    )
}

fn read(path: &Path) -> Result<Vec<u8>> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    fs::read(path).map_err(|e| format!("{name}: {e}"))
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    fs::write(path, bytes).map_err(|e| format!("{name}: {e}"))
}

fn pretty(value: &Value) -> Vec<u8> {
    let text = serde_json::to_string_pretty(value).expect("JSON can be written");
    (text + "\n").into_bytes()
}

fn rows(bytes: &[u8], width: usize, name: &str) -> Result<Vec<u16>> {
    if !bytes.len().is_multiple_of(2 * width) || bytes.is_empty() {
        return Err(format!("{name} does not hold whole rows of {width}"));
    }
    Ok(bytes
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect())
}

/// The training data, checked as `train.py` checks it.
pub struct Data {
    pub train: Vec<u16>,
    pub validation: Vec<u16>,
    pub vocabulary: usize,
    pub manifest_sha256: String,
    folder: PathBuf,
}

impl Data {
    pub fn open(folder: &Path) -> Result<Self> {
        let manifest_bytes = read(&folder.join("manifest.json"))?;
        let manifest: Value =
            serde_json::from_slice(&manifest_bytes).map_err(|e| format!("manifest.json: {e}"))?;
        let artifacts = manifest["artifacts"]
            .as_object()
            .ok_or("The data manifest lists no files")?;
        let mut held = std::collections::HashMap::new();
        for (name, entry) in artifacts {
            let bytes = read(&folder.join(name))?;
            if Some(sha256::hex(&bytes).as_str()) != entry["sha256"].as_str() {
                return Err(format!("Training data mismatch: {name}"));
            }
            held.insert(name.clone(), bytes);
        }
        // `train.py` asks for `external_engine_assets_used`; the data of today says
        // `azookey_data_used`. Either must be there and false, and neither true.
        let marks = ["external_engine_assets_used", "azookey_data_used"].map(|k| manifest.get(k));
        if marks
            .iter()
            .any(|m| m.is_some_and(|m| m != &Value::Bool(false)))
            || marks.iter().all(Option::is_none)
        {
            return Err("Independent data required".into());
        }
        let configuration = &manifest["configuration"];
        let stored = configuration["stored_width"]
            .as_u64()
            .unwrap_or(POSITIONS as u64 + 1);
        if stored != POSITIONS as u64 + 1 || configuration["pad"].as_u64().unwrap_or(0) != 0 {
            return Err("The data are not rows of 129 ids with 0 as padding".into());
        }
        let vocabulary = configuration["vocabulary"]
            .as_u64()
            .ok_or("The data name no vocabulary")? as usize;
        let mut take = |name: &str| {
            held.remove(name)
                .ok_or(format!("The data manifest does not list {name}"))
        };
        let train = rows(&take("train.u16")?, POSITIONS + 1, "train.u16")?;
        let validation = rows(&take("validation.u16")?, POSITIONS + 1, "validation.u16")?;
        take("characters.json")?;
        Ok(Self {
            train,
            validation,
            vocabulary,
            manifest_sha256: sha256::hex(&manifest_bytes),
            folder: folder.to_path_buf(),
        })
    }
}

/// The mean of the batch losses over the first validation rows, as `train.py`.
pub fn validate(weights: &Weights<f32>, data: &[u16], batch: usize, threads: usize) -> Result<f64> {
    let width = POSITIONS + 1;
    let rows = (data.len() / width).min(VALIDATION_ROWS);
    let mut losses = Vec::new();
    for start in (0..rows).step_by(batch) {
        let end = (start + batch).min(rows);
        let ids = &data[start * width..end * width];
        losses.push(
            weights
                .loss(&Batch { ids, length: width }, None, threads)?
                .0,
        );
    }
    Ok(losses.iter().sum::<f64>() / losses.len().max(1) as f64)
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(from).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let target = to.join(entry.file_name());
        if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            write(&target, &read(&entry.path())?)?;
        }
    }
    Ok(())
}

fn artifacts(output: &Path) -> Result<Value> {
    let mut names: Vec<String> = Vec::new();
    for entry in fs::read_dir(output).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type().map_err(|e| e.to_string())?.is_file() && name != "manifest.json" {
            names.push(name);
        }
    }
    names.sort();
    let mut found = serde_json::Map::new();
    for name in names {
        let bytes = read(&output.join(&name))?;
        found.insert(
            name,
            json!({"sha256": sha256::hex(&bytes), "bytes": bytes.len()}),
        );
    }
    Ok(Value::Object(found))
}

/// Trains and writes everything; says each step it logs.
pub fn train(
    data: &Data,
    output: &Path,
    settings: &Settings,
    say: &mut dyn FnMut(&Value),
) -> Result<()> {
    let shape = settings.shape;
    if output.exists() {
        return Err(format!("{} is there already", output.display()));
    }
    if settings.steps == 0 || !(1..=128).contains(&settings.batch) || settings.every == 0 {
        return Err("New output and valid training configuration required".into());
    }
    if shape.vocabulary != data.vocabulary {
        return Err("The data have another vocabulary".into());
    }
    fs::create_dir_all(output).map_err(|e| format!("{}: {e}", output.display()))?;
    let config = json!({"vocabulary": shape.vocabulary, "width": shape.width, "layers": shape.layers, "heads": shape.heads, "hidden": shape.hidden});
    write(&output.join("config.json"), &pretty(&config))?;
    write(
        &output.join("characters.json"),
        &read(&data.folder.join("characters.json"))?,
    )?;
    copy_tree(&data.folder.join("Licenses"), &output.join("Licenses"))?;
    let width = POSITIONS + 1;
    let count = data.train.len() / width;
    let mut weights: Weights<f32> = Weights::initial(shape, SEED);
    let mut gradient = Weights::zeros(shape);
    let mut adam = Adam::new(shape);
    let mut draws = Pcg64::new(SEED);
    let mut manifest = json!({
        "version": 6,
        "started_at": moment(SystemTime::now()),
        "external_engine_assets_used": false,
        "pretrained_weights_used": false,
        "data_manifest_sha256": data.manifest_sha256,
        "trainer_sha256": manifest::code(),
        "model_source_sha256": MODEL_SOURCE,
        "trainer_model_sha256": sha256::hex(include_bytes!("character_model.rs")),
        "configuration": {
            "vocabulary": shape.vocabulary, "width": shape.width, "layers": shape.layers,
            "heads": shape.heads, "hidden": shape.hidden, "steps": settings.steps,
            "batch_size": settings.batch, "seed": SEED, "parameters": shape.parameters(),
            "threads": settings.threads,
        },
        "tools": {"oreoreime-trainer": env!("CARGO_PKG_VERSION"), "blas": "Accelerate"},
        "status": "training",
    });
    write(&output.join("manifest.json"), &pretty(&manifest))?;
    let mut history = Vec::new();
    let started = Instant::now();
    let (mut best, mut best_step, mut seen) = (f64::INFINITY, 0, 0usize);
    let mut ids = Vec::with_capacity(settings.batch * width);
    for index in 1..=settings.steps {
        let rate = rate(index, settings.steps) as f32;
        ids.clear();
        for row in draws.integers(count as u64, settings.batch) {
            ids.extend_from_slice(&data.train[row * width..(row + 1) * width]);
        }
        let batch = Batch {
            ids: &ids,
            length: width,
        };
        let (loss, predicted) = weights.loss(&batch, Some(&mut gradient), settings.threads)?;
        if !loss.is_finite() {
            return Err(format!("The loss is not finite at step {index}"));
        }
        seen += predicted;
        clip(&mut gradient);
        adam.step(&mut weights, &gradient, rate);
        if index % 100 == 0 || index == 1 {
            let elapsed = started.elapsed().as_secs_f64();
            let entry = json!({"step": index, "loss": loss, "elapsed_seconds": elapsed, "source_tokens_sampled": seen, "tokens_per_second": seen as f64 / elapsed});
            say(&entry);
            history.push(entry);
        }
        if index % settings.every == 0 || index == settings.steps {
            let score = validate(&weights, &data.validation, settings.batch, settings.threads)?;
            let bytes = safetensors(&weights);
            write(&output.join(format!("step-{index:06}.safetensors")), &bytes)?;
            if score < best {
                (best, best_step) = (score, index);
                write(&output.join("best.safetensors"), &bytes)?;
            }
            let record = json!({"step": index, "validation_nll": score, "checkpoint_sha256": sha256::hex(&bytes)});
            say(&record);
            history.push(record);
            write(
                &output.join("history.json"),
                &pretty(&Value::Array(history.clone())),
            )?;
        }
    }
    let finished = json!({
        "status": "complete",
        "finished_at": moment(SystemTime::now()),
        "best_validation_nll": best,
        "best_step": best_step,
        "source_tokens_sampled": seen,
        "elapsed_seconds": started.elapsed().as_secs_f64(),
        "artifacts": artifacts(output)?,
    });
    for (key, value) in finished.as_object().expect("an object") {
        manifest[key] = value.clone();
    }
    write(&output.join("manifest.json"), &pretty(&manifest))
}

pub fn run(words: &[String]) -> Result<()> {
    let known = [
        "output",
        "data",
        "steps",
        "batch-size",
        "checkpoint-every",
        "threads",
    ];
    let given = Arguments::parse(words, &known)?;
    let threads = given.number("threads", 8usize)?;
    if !(1..=64).contains(&threads) {
        return Err("--threads must be from 1 to 64".into());
    }
    // Before anything asks Accelerate for a product.
    blas::use_threads(threads);
    let output = given.path("output")?;
    let settings = Settings {
        shape: Shape::TRAINED,
        steps: given.number("steps", 24_000)?,
        batch: given.number("batch-size", 32)?,
        every: given.number("checkpoint-every", 1000)?,
        threads,
    };
    if output.exists() {
        return Err(format!("{} is there already", output.display()));
    }
    let data = Data::open(&given.get("data").map_or(PathBuf::from(DATA), PathBuf::from))?;
    let mut say = |entry: &Value| println!("{entry}");
    train(&data, &output, &settings, &mut say)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::character_model::tests::SMALL;

    #[test]
    fn models_are_named_as_the_workers_ask() {
        let worker = include_str!("../../CorpusIME/src/worker/ranking.rs");
        assert!(worker.contains(&format!("const MODEL_SOURCE: &str = \"{MODEL_SOURCE}\";")));
        let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("../CorpusIME/Python/model.py");
        if let Ok(bytes) = fs::read(model) {
            assert_eq!(sha256::hex(&bytes), MODEL_SOURCE);
        }
    }

    #[test]
    fn the_rate_is_that_of_train_py() {
        // .001*min(1,i/200)*(.1+.9*.5*(1+cos(pi*i/24000))) in Python.
        assert!((rate(1, 24_000) - 4.999_999_980_723_429e-6).abs() < 1e-18);
        assert!((rate(200, 24_000) - 0.000_999_845_796_239_000_8).abs() < 1e-18);
        assert!((rate(12_000, 24_000) - 0.000_55).abs() < 1e-15);
        assert!((rate(24_000, 24_000) - 0.000_1).abs() < 1e-15);
    }

    #[test]
    fn adam_is_that_of_mlx() {
        let shape = SMALL;
        let mut weights: Weights<f32> = Weights::initial(shape, 2);
        let before = weights.clone();
        let mut gradient: Weights<f32> = Weights::initial(shape, 3);
        let norm = clip(&mut gradient);
        assert!(norm > 1.0);
        assert!((gradient.squares().sqrt() - 1.0).abs() < 1e-5);
        let mut adam = Adam::new(shape);
        adam.step(&mut weights, &gradient, 0.01);
        adam.step(&mut weights, &gradient, 0.02);
        let (w, g) = (before.tensors[1][5], gradient.tensors[1][5]);
        // Twice by hand, in the same order of operations.
        let (m1, v1) = (0.1f32 * g, 0.05f32 * g * g);
        let w1 = w * (1.0 - 0.01 * 0.01) - 0.01 * m1 / (v1.sqrt() + 1e-8);
        let (m2, v2) = (0.9f32 * m1 + 0.1 * g, 0.95f32 * v1 + 0.05 * g * g);
        let w2 = w1 * (1.0 - 0.02 * 0.01) - 0.02 * m2 / (v2.sqrt() + 1e-8);
        assert_eq!(weights.tensors[1][5], w2);
        // A small gradient is left as it is.
        let mut small: Weights<f32> = Weights::zeros(shape);
        small.tensors[0][0] = 0.5;
        clip(&mut small);
        assert_eq!(small.tensors[0][0], 0.5);
    }

    #[test]
    fn times_are_written_as_python_writes_them() {
        let time = UNIX_EPOCH + std::time::Duration::from_micros(1_798_423_663_194_656);
        assert_eq!(moment(time), "2026-12-28T02:07:43.194656+00:00");
        assert_eq!(moment(UNIX_EPOCH), "1970-01-01T00:00:00.000000+00:00");
        let leap = UNIX_EPOCH + std::time::Duration::from_secs(951_782_400);
        assert_eq!(moment(leap), "2000-02-29T00:00:00.000000+00:00");
    }

    /// Data of made-up rows in the form of `corpus-neural-data-v5`.
    fn made_up(folder: &Path, vocabulary: usize, extra: Value) {
        fs::create_dir_all(folder.join("Licenses")).unwrap();
        fs::write(folder.join("Licenses/Wikipedia.txt"), "made up\n").unwrap();
        let mut characters = vec![Value::Null; 4];
        characters.extend(
            "あいうえおかきくけこ"
                .chars()
                .take(vocabulary - 4)
                .map(|c| json!(c.to_string())),
        );
        fs::write(
            folder.join("characters.json"),
            serde_json::to_vec(&characters).unwrap(),
        )
        .unwrap();
        let row = |seed: usize| -> Vec<u8> {
            let length = 3 + seed % 20;
            let mut ids = vec![1u16];
            ids.extend((0..length).map(|i| (4 + (seed * 7 + i * 3) % (vocabulary - 4)) as u16));
            ids.push(2);
            ids.resize(129, 0);
            ids.iter().flat_map(|id| id.to_le_bytes()).collect()
        };
        let train: Vec<u8> = (0..50).flat_map(row).collect();
        let validation: Vec<u8> = (100..120).flat_map(row).collect();
        fs::write(folder.join("train.u16"), &train).unwrap();
        fs::write(folder.join("validation.u16"), &validation).unwrap();
        let mut artifacts = serde_json::Map::new();
        for name in ["train.u16", "validation.u16", "characters.json"] {
            let bytes = fs::read(folder.join(name)).unwrap();
            artifacts.insert(
                name.into(),
                json!({"sha256": sha256::hex(&bytes), "bytes": bytes.len()}),
            );
        }
        let mut manifest = json!({
            "version": 5, "configuration": {"sequence_length": 128, "stored_width": 129, "vocabulary": vocabulary, "pad": 0},
            "artifacts": artifacts,
        });
        for (key, value) in extra.as_object().unwrap() {
            manifest[key] = value.clone();
        }
        fs::write(
            folder.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
    }

    fn folder(name: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("trainer-character-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        path
    }

    #[test]
    fn a_model_is_trained_and_read_by_the_engine_as_it_was_meant() {
        let root = folder("whole");
        let data_folder = root.join("data");
        made_up(
            &data_folder,
            SMALL.vocabulary,
            json!({"azookey_data_used": false}),
        );
        let data = Data::open(&data_folder).unwrap();
        let settings = Settings {
            shape: SMALL,
            steps: 30,
            batch: 4,
            every: 10,
            threads: 2,
        };
        let mut said = Vec::new();
        let output = root.join("model");
        train(&data, &output, &settings, &mut |entry| {
            said.push(entry.clone())
        })
        .unwrap();
        let losses: Vec<f64> = said
            .iter()
            .filter_map(|e| e["validation_nll"].as_f64())
            .collect();
        assert_eq!(losses.len(), 3);
        assert!(losses[2] < losses[0], "{losses:?}");
        let manifest: Value =
            serde_json::from_slice(&fs::read(output.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["status"], "complete");
        assert_eq!(manifest["configuration"]["parameters"], SMALL.parameters());
        assert_eq!(manifest["model_source_sha256"], MODEL_SOURCE);
        let names: Vec<&String> = manifest["artifacts"].as_object().unwrap().keys().collect();
        assert_eq!(
            names,
            [
                "best.safetensors",
                "characters.json",
                "config.json",
                "history.json",
                "step-000010.safetensors",
                "step-000020.safetensors",
                "step-000030.safetensors"
            ]
        );
        assert!(output.join("Licenses/Wikipedia.txt").exists());
        // The engine reads it and gives each text what the trainer computes.
        let bytes = fs::read(output.join("best.safetensors")).unwrap();
        let weights = read_back(&bytes, SMALL);
        let texts = ["あいう", "かきあおえ", ""];
        let got = oreoreime_core::development::character_costs(&output, &texts).unwrap();
        for (text, got) in texts.iter().zip(got) {
            let mut ids = vec![1u16];
            ids.extend(
                text.chars().map(|c| {
                    4 + "あいうえおかきくけこ".chars().position(|d| d == c).unwrap() as u16
                }),
            );
            ids.push(2);
            let length = ids.len();
            let wanted: f64 = weights
                .run(&Batch { ids: &ids, length }, None, 1)
                .unwrap()
                .iter()
                .sum();
            assert!(
                (got - wanted).abs() < 1e-4 * wanted.abs().max(1.0),
                "{text}: {got} against {wanted}"
            );
        }
        // Twice the same: the same bytes.
        let again = root.join("again");
        train(&data, &again, &settings, &mut |_| ()).unwrap();
        for name in ["best.safetensors", "step-000020.safetensors"] {
            assert_eq!(
                fs::read(output.join(name)).unwrap(),
                fs::read(again.join(name)).unwrap()
            );
        }
        assert!(train(&data, &again, &settings, &mut |_| ()).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    /// The tensors of a file that `safetensors` wrote.
    fn read_back(bytes: &[u8], shape: Shape) -> Weights<f32> {
        let length = u64::from_le_bytes(bytes[..8].try_into().unwrap()) as usize;
        assert_eq!(length % 8, 0);
        let header: Value = serde_json::from_slice(&bytes[8..8 + length]).unwrap();
        assert_eq!(header["__metadata__"], Value::Null);
        let data = &bytes[8 + length..];
        let mut weights = Weights::zeros(shape);
        for (index, (name, dims)) in shape.tensors().into_iter().enumerate() {
            let entry = &header[&name];
            assert_eq!(entry["dtype"], "F32");
            assert_eq!(entry["shape"], json!(dims));
            let begin = entry["data_offsets"][0].as_u64().unwrap() as usize;
            let end = entry["data_offsets"][1].as_u64().unwrap() as usize;
            weights.tensors[index] = data[begin..end]
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
                .collect();
        }
        weights
    }

    #[test]
    fn weights_are_written_and_read_back_whole() {
        let weights: Weights<f32> = Weights::initial(SMALL, 6);
        let bytes = safetensors(&weights);
        assert_eq!(read_back(&bytes, SMALL), weights);
        assert!(bytes[8..].starts_with(
            b"{\"__metadata__\":null,\"blocks.0.attention_norm.weight\":{\"data_offsets\":[0,32]"
        ));
    }

    #[test]
    fn data_that_are_not_independent_or_whole_are_refused() {
        let root = folder("refused");
        for (name, extra) in [
            ("external", json!({"external_engine_assets_used": true})),
            ("unsaid", json!({})),
            (
                "both",
                json!({"azookey_data_used": false, "external_engine_assets_used": true}),
            ),
        ] {
            let place = root.join(name);
            made_up(&place, SMALL.vocabulary, extra);
            assert!(Data::open(&place).is_err(), "{name}");
        }
        let place = root.join("changed");
        made_up(
            &place,
            SMALL.vocabulary,
            json!({"external_engine_assets_used": false}),
        );
        assert!(Data::open(&place).is_ok());
        fs::write(place.join("validation.u16"), [0u8; 258]).unwrap();
        assert!(Data::open(&place).err().unwrap().contains("mismatch"));
        let place = root.join("other");
        made_up(
            &place,
            SMALL.vocabulary + 1,
            json!({"azookey_data_used": false}),
        );
        let data = Data::open(&place).unwrap();
        let settings = Settings {
            shape: SMALL,
            steps: 1,
            batch: 2,
            every: 1,
            threads: 1,
        };
        assert!(train(&data, &root.join("out"), &settings, &mut |_| ())
            .unwrap_err()
            .contains("vocabulary"));
        let _ = fs::remove_dir_all(&root);
    }
}
