//! Reading a character model's directory as `scorer.py` does, but more strictly.
//!
//! `manifest.json` must say the model is complete and source-only, and give the
//! SHA-256 of `best.safetensors`, `characters.json` and `config.json`. Each file
//! is read once: the same bytes are hashed and then parsed, so a file changed
//! in between cannot be used. Sizes are checked before anything is read.
use super::{sha256, Budget, InferenceError};
use serde_json::Value;
use std::{collections::HashMap, fs, io::Read, path::Path};

/// The files read, besides the manifest. Fixed names: nothing else is opened.
pub const WEIGHTS: &str = "best.safetensors";
pub const CHARACTERS: &str = "characters.json";
pub const CONFIG: &str = "config.json";
const MANIFEST: &str = "manifest.json";
/// The model always has this many position embeddings (`model.py`).
pub const POSITIONS: usize = 128;
const LARGEST_JSON: u64 = 4 << 20;
const LARGEST_HEADER: u64 = 1 << 20;

/// `config.json`: the arguments of `CharacterTransformer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub vocabulary: usize,
    pub width: usize,
    pub layers: usize,
    pub heads: usize,
    pub hidden: usize,
}

impl Config {
    fn parse(bytes: &[u8]) -> Result<Self, InferenceError> {
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|_| InferenceError::Corrupt("config.json is not JSON".into()))?;
        let object = value
            .as_object()
            .ok_or_else(|| InferenceError::Corrupt("config.json is not an object".into()))?;
        // As `CharacterTransformer(**config)`: an unknown argument is an error,
        // a missing one takes the default.
        let mut config = Config {
            vocabulary: 8192,
            width: 96,
            layers: 2,
            heads: 3,
            hidden: 256,
        };
        for (key, value) in object {
            let number = value
                .as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .ok_or_else(|| {
                    InferenceError::Corrupt(format!("config.json: {key} is not a count"))
                })?;
            match key.as_str() {
                "vocabulary" => config.vocabulary = number,
                "width" => config.width = number,
                "layers" => config.layers = number,
                "heads" => config.heads = number,
                "hidden" => config.hidden = number,
                _ => {
                    return Err(InferenceError::Unsupported(format!(
                        "config.json: unknown {key}"
                    )))
                }
            }
        }
        let fits = (4..=65_536).contains(&config.vocabulary)
            && (1..=4096).contains(&config.width)
            && (1..=64).contains(&config.layers)
            && (1..=64).contains(&config.heads)
            && config.width.is_multiple_of(config.heads)
            && (1..=16_384).contains(&config.hidden);
        if !fits {
            return Err(InferenceError::Unsupported(
                "config.json: shape out of range".into(),
            ));
        }
        Ok(config)
    }

    /// Every tensor of the model, with its shape, in no particular order.
    pub fn tensors(&self) -> Vec<(String, Vec<usize>)> {
        let (w, h) = (self.width, self.hidden);
        let mut found = vec![
            ("tokens.weight".to_string(), vec![self.vocabulary, w]),
            ("positions.weight".to_string(), vec![POSITIONS, w]),
            ("output_norm.weight".to_string(), vec![w]),
        ];
        for layer in 0..self.layers {
            let name = |part: &str| format!("blocks.{layer}.{part}.weight");
            found.push((name("attention_norm"), vec![w]));
            found.push((name("qkv"), vec![3 * w, w]));
            found.push((name("attention_out"), vec![w, w]));
            found.push((name("ff_norm"), vec![w]));
            found.push((name("ff_in"), vec![2 * h, w]));
            found.push((name("ff_out"), vec![w, h]));
        }
        found
    }

    pub fn parameters(&self) -> usize {
        self.tensors()
            .iter()
            .map(|(_, shape)| shape.iter().product::<usize>())
            .sum()
    }
}

/// What a model directory holds once checked.
pub struct Artifacts {
    pub config: Config,
    /// Every tensor by name, as little-endian `f32` already converted.
    pub tensors: HashMap<String, Vec<f32>>,
    /// Character to token id; the last listed wins, as in a Python `dict`.
    pub ids: HashMap<char, u32>,
    /// SHA-256 of `manifest.json`, to say which model scored.
    pub manifest_sha256: String,
}

fn read_capped(path: &Path, cap: u64) -> Result<Vec<u8>, InferenceError> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let file = fs::File::open(path).map_err(|_| InferenceError::Missing(name.clone()))?;
    let length = file
        .metadata()
        .map_err(|_| InferenceError::Missing(name.clone()))?
        .len();
    if !file.metadata().map(|m| m.is_file()).unwrap_or(false) {
        return Err(InferenceError::Missing(name));
    }
    if length > cap {
        return Err(InferenceError::Budget(format!(
            "{name} is larger than allowed"
        )));
    }
    // Read at most one byte past the cap, in case the file grows meanwhile.
    let mut bytes = Vec::with_capacity(length as usize);
    file.take(cap + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| InferenceError::Missing(name.clone()))?;
    if bytes.len() as u64 > cap {
        return Err(InferenceError::Budget(format!(
            "{name} is larger than allowed"
        )));
    }
    Ok(bytes)
}

/// Checks the manifest, then reads, verifies and parses the three files.
pub fn load(directory: &Path, budget: &Budget) -> Result<Artifacts, InferenceError> {
    let manifest_bytes = read_capped(&directory.join(MANIFEST), LARGEST_JSON)?;
    let manifest: Value = serde_json::from_slice(&manifest_bytes)
        .map_err(|_| InferenceError::Manifest("manifest.json is not JSON"))?;
    if manifest.get("status").and_then(Value::as_str) != Some("complete") {
        return Err(InferenceError::Manifest("the model is not complete"));
    }
    if manifest.get("pretrained_weights_used") != Some(&Value::Bool(false))
        || manifest.get("external_engine_assets_used") != Some(&Value::Bool(false))
    {
        return Err(InferenceError::Manifest("a source-only model is required"));
    }
    let mut verified = HashMap::new();
    for name in [CONFIG, CHARACTERS, WEIGHTS] {
        let entry =
            manifest
                .get("artifacts")
                .and_then(|a| a.get(name))
                .ok_or(InferenceError::Manifest(
                    "the manifest does not list a model file",
                ))?;
        let expected = entry
            .get("sha256")
            .and_then(Value::as_str)
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or(InferenceError::Manifest(
                "the manifest has no SHA-256 for a model file",
            ))?;
        let cap = if name == WEIGHTS {
            budget.max_file_bytes
        } else {
            LARGEST_JSON.min(budget.max_file_bytes)
        };
        let bytes = read_capped(&directory.join(name), cap)?;
        if let Some(size) = entry.get("bytes").and_then(Value::as_u64) {
            if size != bytes.len() as u64 {
                return Err(InferenceError::Mismatch(name));
            }
        }
        if !sha256::hex(&bytes).eq_ignore_ascii_case(expected) {
            return Err(InferenceError::Mismatch(name));
        }
        verified.insert(name, bytes);
    }
    let config = Config::parse(&verified[CONFIG])?;
    if config.parameters() > budget.max_parameters {
        return Err(InferenceError::Budget(
            "the model has more parameters than allowed".into(),
        ));
    }
    let ids = characters(&verified[CHARACTERS], config.vocabulary)?;
    let tensors = safetensors(&verified[WEIGHTS], &config)?;
    Ok(Artifacts {
        config,
        tensors,
        ids,
        manifest_sha256: sha256::hex(&manifest_bytes),
    })
}

fn characters(bytes: &[u8], vocabulary: usize) -> Result<HashMap<char, u32>, InferenceError> {
    let list: Vec<Option<String>> = serde_json::from_slice(bytes)
        .map_err(|_| InferenceError::Corrupt("characters.json is not a list of strings".into()))?;
    // Fewer entries leave ids unused; more would give ids past the embedding,
    // which MLX does not check.
    if list.len() > vocabulary {
        return Err(InferenceError::Corrupt(
            "characters.json is larger than the vocabulary".into(),
        ));
    }
    let mut ids = HashMap::new();
    for (id, entry) in list.iter().enumerate() {
        // `scorer.py` looks up one character at a time; longer entries never match.
        if let Some(text) = entry {
            let mut chars = text.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) {
                ids.insert(c, id as u32);
            }
        }
    }
    Ok(ids)
}

/// A safetensors file with exactly the model's tensors, all `F32`, laid end to
/// end without gaps or overlaps, and all finite.
fn safetensors(bytes: &[u8], config: &Config) -> Result<HashMap<String, Vec<f32>>, InferenceError> {
    let corrupt = |what: &str| InferenceError::Corrupt(format!("{WEIGHTS}: {what}"));
    if bytes.len() < 8 {
        return Err(corrupt("truncated"));
    }
    let header_length = u64::from_le_bytes(bytes[..8].try_into().unwrap());
    if header_length > LARGEST_HEADER || 8 + header_length > bytes.len() as u64 {
        return Err(corrupt("header out of bounds"));
    }
    let data = &bytes[8 + header_length as usize..];
    let header: serde_json::Map<String, Value> =
        serde_json::from_slice(&bytes[8..8 + header_length as usize])
            .map_err(|_| corrupt("header is not a JSON object"))?;
    let expected: HashMap<String, Vec<usize>> = config.tensors().into_iter().collect();
    let mut spans = Vec::new();
    for (name, entry) in &header {
        if name == "__metadata__" {
            continue;
        }
        let shape = expected
            .get(name)
            .ok_or_else(|| InferenceError::Unsupported(format!("{WEIGHTS}: unexpected tensor")))?;
        if entry.get("dtype").and_then(Value::as_str) != Some("F32") {
            return Err(InferenceError::Unsupported(format!(
                "{WEIGHTS}: only F32 tensors are supported"
            )));
        }
        let found: Option<Vec<usize>> = entry
            .get("shape")
            .and_then(Value::as_array)
            .map(|dims| {
                dims.iter()
                    .map(|d| d.as_u64().map(|d| d as usize))
                    .collect()
            })
            .and_then(|dims: Option<Vec<usize>>| dims);
        if found.as_ref() != Some(shape) {
            return Err(InferenceError::Unsupported(format!(
                "{WEIGHTS}: a tensor has another shape than config.json"
            )));
        }
        let offsets: Option<Vec<u64>> = entry
            .get("data_offsets")
            .and_then(Value::as_array)
            .filter(|o| o.len() == 2)
            .and_then(|o| o.iter().map(Value::as_u64).collect());
        let [begin, end] = offsets
            .and_then(|o| <[u64; 2]>::try_from(o).ok())
            .ok_or_else(|| corrupt("tensor without offsets"))?;
        let size = shape.iter().product::<usize>() as u64 * 4;
        if begin > end || end - begin != size || end > data.len() as u64 {
            return Err(corrupt("tensor offsets out of bounds"));
        }
        spans.push((begin as usize, end as usize, name.clone()));
    }
    if spans.len() != expected.len() {
        return Err(corrupt("a tensor is missing"));
    }
    spans.sort();
    let mut next = 0;
    for (begin, end, _) in &spans {
        if *begin != next {
            return Err(corrupt("tensors overlap or leave gaps"));
        }
        next = *end;
    }
    if next != data.len() {
        return Err(corrupt("bytes after the last tensor"));
    }
    let mut tensors = HashMap::new();
    for (begin, end, name) in spans {
        let values: Vec<f32> = data[begin..end]
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        if !values.iter().all(|v| v.is_finite()) {
            return Err(corrupt("a weight is not finite"));
        }
        tensors.insert(name, values);
    }
    Ok(tensors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_follows_the_python_arguments() {
        let c = Config::parse(br#"{"vocabulary":40,"width":16,"layers":2,"heads":2,"hidden":24}"#)
            .unwrap();
        assert_eq!(
            (c.vocabulary, c.width, c.layers, c.heads, c.hidden),
            (40, 16, 2, 2, 24)
        );
        assert_eq!(Config::parse(b"{}").unwrap().width, 96);
        for bad in [
            &br#"{"width":10,"heads":3}"#[..],
            br#"{"depth":3}"#,
            br#"{"width":-1}"#,
            br#"{"width":1.5}"#,
            br#"[]"#,
            b"not json",
        ] {
            assert!(Config::parse(bad).is_err());
        }
    }

    #[test]
    fn characters_keep_the_last_of_duplicates() {
        let ids = characters(br#"[null,null,null,null,"a","b","a","xy",""]"#, 9).unwrap();
        assert_eq!(ids[&'a'], 6);
        assert_eq!(ids[&'b'], 5);
        assert_eq!(ids.len(), 2);
        assert_eq!(
            characters(br#"[null,null,null,null,"a"]"#, 8).unwrap()[&'a'],
            4
        );
        assert!(characters(br#"[null,null,null,null,"a"]"#, 4).is_err());
        assert!(characters(br#"[1,2,3,4]"#, 4).is_err());
    }
}
