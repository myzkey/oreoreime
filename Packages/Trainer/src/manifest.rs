//! What a model was made from: hashes of the data, the settings, the seed and the
//! code, so that it can be made again and nobody has to guess.
use crate::Result;
use oreoreime_core::sha256;
use serde_json::{json, Map, Value};
use std::{fs, path::Path};

macro_rules! sources {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_bytes!(concat!("../../", $name)).as_slice())),*]
    };
}

/// The code that numbers depend on, as it was when this program was built: the
/// trainer, and what makes the features.
const CODE: [(&str, &[u8]); 57] = sources![
    "CorpusIME/src/arrange/preference.rs",
    "CorpusIME/src/development.rs",
    "CorpusIME/src/morphology/characters.rs",
    "CorpusIME/src/morphology/dictionary.rs",
    "CorpusIME/src/morphology/features.rs",
    "CorpusIME/src/morphology/lattice.rs",
    "CorpusIME/src/morphology/matrix.rs",
    "CorpusIME/src/morphology/mod.rs",
    "CorpusIME/src/morphology/recorded.rs",
    "CorpusIME/src/python.rs",
    "CorpusIME/src/v2/cost.rs",
    "CorpusIME/src/validity/blake2b.rs",
    "CorpusIME/src/validity/features.rs",
    "CorpusIME/src/validity/lexicon.rs",
    "CorpusIME/src/validity/next/features.rs",
    "CorpusIME/src/validity/next/mod.rs",
    "CorpusIME/src/validity/next/model.rs",
    "IMEQuality/src/bzip2.rs",
    "IMEQuality/src/dataset/reading.rs",
    "IMEQuality/src/dataset/text.rs",
    "IMEQuality/src/gzip.rs",
    "IMEQuality/src/parquet.rs",
    "IMEQuality/src/random.rs",
    "IMEQuality/src/sentences.rs",
    "IMEQuality/src/stats.rs",
    "IMEQuality/src/table.rs",
    "IMEQuality/src/value.rs",
    "Trainer/Cargo.lock",
    "Trainer/src/blas.rs",
    "Trainer/src/calibration.rs",
    "Trainer/src/chance.rs",
    "Trainer/src/character.rs",
    "Trainer/src/character_model.rs",
    "Trainer/src/cost_weights.rs",
    "Trainer/src/everyday.rs",
    "Trainer/src/folds.rs",
    "Trainer/src/held_lexicon.rs",
    "Trainer/src/items.rs",
    "Trainer/src/layer.rs",
    "Trainer/src/lists.rs",
    "Trainer/src/local_costs.rs",
    "Trainer/src/local_costs_commands.rs",
    "Trainer/src/logistic.rs",
    "Trainer/src/long_weights.rs",
    "Trainer/src/manifest.rs",
    "Trainer/src/measure.rs",
    "Trainer/src/pcg.rs",
    "Trainer/src/preference.rs",
    "Trainer/src/preference_compare.rs",
    "Trainer/src/quality.rs",
    "Trainer/src/softmax.rs",
    "Trainer/src/standard.rs",
    "Trainer/src/table.rs",
    "Trainer/src/texts.rs",
    "Trainer/src/validity_compare.rs",
    "Trainer/src/validity_next.rs",
    "Trainer/src/validity_v1.rs",
];

/// One hash for all of the code: of the names and hashes of its files.
pub fn code() -> String {
    let lines = CODE.map(|(name, bytes)| format!("{}  {name}\n", sha256::hex(bytes)));
    sha256::hex(lines.concat().as_bytes())
}

/// The hash of this program: of the engine in it too, which finds the candidates. It
/// differs between computers, so it only says whether two results are of one program.
pub fn program() -> Result<String> {
    let bytes = std::env::current_exe().and_then(fs::read);
    Ok(sha256::hex(&bytes.map_err(|e| e.to_string())?))
}

#[derive(Default)]
pub struct Manifest {
    data: Map<String, Value>,
}

impl Manifest {
    /// Reads a file and notes what it was, under a name that says its part. Where
    /// it lies is nobody's business and is not noted.
    pub fn read(&mut self, part: &str, path: &Path) -> Result<Vec<u8>> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let bytes = fs::read(path).map_err(|e| format!("{name}: {e}"))?;
        let noted = json!({
            "file": name, "bytes": bytes.len(), "sha256": sha256::hex(&bytes),
        });
        self.data.insert(part.into(), noted);
        Ok(bytes)
    }
    pub fn sha256(&self, part: &str) -> &str {
        self.data[part]["sha256"].as_str().unwrap_or_default()
    }
    pub fn written(&self, settings: Value) -> Value {
        json!({ "data": self.data, "settings": settings, "code_sha256": code() })
    }
}

/// Writes a new file. One that is there is somebody's result.
pub fn write_new(path: &Path, value: &Value) -> Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if path.exists() {
        return Err(format!("{name} is there already"));
    }
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(|e| format!("{name}: {e}"))?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    fs::write(path, text + "\n").map_err(|e| format!("{name}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn all_code_that_makes_numbers_is_hashed() {
        let listed: BTreeSet<String> = CODE.map(|(name, _)| name.to_owned()).into();
        let packages = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut wanted = BTreeSet::new();
        for folder in [
            "CorpusIME/src/morphology",
            "CorpusIME/src/validity",
            "CorpusIME/src/validity/next",
            "Trainer/src",
        ] {
            for entry in fs::read_dir(packages.join(folder)).unwrap() {
                let name = entry.unwrap().file_name().into_string().unwrap();
                wanted.insert(format!("{folder}/{name}"));
            }
        }
        // What only reads arguments, tests, or judges with weights made before.
        for other in [
            "CorpusIME/src/morphology/cli.rs",
            "CorpusIME/src/morphology/tests.rs",
            "CorpusIME/src/validity/cli.rs",
            "CorpusIME/src/validity/mod.rs",
            "CorpusIME/src/validity/next",
            "CorpusIME/src/validity/next/tests.rs",
            "CorpusIME/src/validity/tests.rs",
            "Trainer/src/arguments.rs",
            "Trainer/src/lib.rs",
            "Trainer/src/main.rs",
        ] {
            assert!(wanted.remove(other), "{other}");
        }
        let missing: Vec<_> = wanted.difference(&listed).collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn a_manifest_names_files_and_never_their_folders() {
        let folder = std::env::temp_dir().join(format!("trainer-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("labels.tsv");
        fs::write(&path, "abc").unwrap();
        let mut manifest = Manifest::default();
        assert_eq!(manifest.read("labels", &path).unwrap(), b"abc");
        let written = manifest.written(json!({"seed": 1}));
        assert!(!written.to_string().contains("trainer-"));
        assert_eq!(
            manifest.sha256("labels"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(write_new(&path, &written).is_err());
        assert!(write_new(&folder.join("new.json"), &written).is_ok());
        fs::remove_dir_all(folder).unwrap();
    }
}
