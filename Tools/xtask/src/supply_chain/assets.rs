//! The dictionaries and models that the app uses, against their recorded hashes.
use super::pins::ASSETS;
use crate::engine::{Engine, NEXT_JUDGE, PREFERENCE};
use crate::failure::{Failure, Result};
use crate::{files, json};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::path::Path;

/// In the directories of the engine's data, but never read by the app.
pub const UNUSED: &str = r"(^|/)(step-\d+\.safetensors|history\.json|documents\.json|reading-documents\.json|furigana-evidence\.json|Licenses/.*|\..*)$";

/// Read by the worker (docs/rust-worker.md): the search alone is built without it.
fn table(profile: &Value) -> Option<&str> {
    profile["validity"]["lexicon_table"].as_str()
}

fn found(root: &Path) -> Result<Map<String, Value>> {
    let unused = Regex::new(UNUSED).expect("a valid pattern");
    let profile = json::read(&root.join("Data/engine-profile.json"))?;
    let mut names = BTreeSet::new();
    for field in ["dictionary", "model", "orthography_model"] {
        names.insert(json::text(&profile, field)?);
    }
    names.extend(table(&profile));
    names.extend([NEXT_JUDGE, PREFERENCE]);
    let arguments = json::list(&profile, "base_arguments")?.iter();
    names.extend(
        arguments
            .filter_map(Value::as_str)
            .filter(|value| value.starts_with("build/data/")),
    );
    let mut found = Map::new();
    for name in names {
        let path = root.join(name);
        let files = if path.is_dir() {
            files::below(&path)?
        } else {
            // What the engine reads beside a model of one file (vocabulary.rs).
            vec![path.with_file_name("manifest.json"), path]
        };
        for file in files.iter().filter(|file| file.is_file()) {
            let name = files::name_in(root, file)?;
            if !unused.is_match(&name) {
                let bytes = file.metadata()?.len();
                found.insert(
                    name,
                    json!({"bytes": bytes, "sha256": files::sha256(file)?}),
                );
            }
        }
    }
    Ok(found)
}

pub fn record(root: &Path) -> Result<()> {
    let found = Value::Object(found(root)?);
    files::write(&root.join(ASSETS), json::ascii(json::indented(&found, 1)))
}

/// What is not as recorded, of what ENGINE needs.
pub fn compare(root: &Path, engine: Engine) -> Result<Vec<String>> {
    let profile = json::read(&root.join("Data/engine-profile.json"))?;
    // The table, and the manifest beside it.
    let table = table(&profile).filter(|_| engine == Engine::Lattice);
    let unneeded = |name: &str| {
        table.is_some_and(|table| {
            let manifest = Path::new(table).with_file_name("manifest.json");
            name == table || Path::new(name) == manifest
        })
    };
    let expected = json::read(&root.join(ASSETS))?;
    let expected = expected
        .as_object()
        .ok_or_else(|| Failure::from(format!("{ASSETS}: not an object")))?;
    let found = found(root)?;
    let names: BTreeSet<&String> = found.keys().chain(expected.keys()).collect();
    Ok(names
        .into_iter()
        .filter_map(|name| match (found.get(name), expected.get(name)) {
            (None, _) if unneeded(name) => None,
            (None, _) => Some(format!("{name}: missing")),
            (_, None) => Some(format!("{name}: not in the lock file")),
            (now, then) if now != then => Some(format!("{name}: changed")),
            _ => None,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::super::check::tests::copy;
    use super::*;

    #[test]
    fn changed_dictionaries_and_models_are_found() {
        let folder = copy();
        let profile = json::read(&folder.path("Data/engine-profile.json")).unwrap();
        let name = |field: &str| profile[field].as_str().unwrap().to_string();
        for field in ["dictionary", "model", "orthography_model"] {
            folder.write(&format!("{}/data.bin", name(field)), "one");
        }
        for value in profile["base_arguments"].as_array().unwrap() {
            if let Some(value) = value.as_str().filter(|value| value.ends_with(".bin")) {
                folder.write(value, "one");
            }
        }
        folder.write(NEXT_JUDGE, "one");
        folder.write(PREFERENCE, "one");
        let table = table(&profile).unwrap();
        folder.write(table, "one");
        let model = name("model");
        folder.write(
            &format!("{model}/step-000100.safetensors"),
            "kept from training",
        );
        folder.write(&format!("{model}/Licenses/a.txt"), "not read by the app");
        folder.write(&format!("{model}/.DS_Store"), "not read by the app");
        assert!(!compare(folder.root(), Engine::Rust).unwrap().is_empty());
        record(folder.root()).unwrap();
        assert!(compare(folder.root(), Engine::Rust).unwrap().is_empty());
        // The engine reads the manifest beside a model of one file.
        let beside = Path::new(table).with_file_name("manifest.json");
        let beside = beside.to_str().unwrap();
        folder.write(beside, "{}");
        let unknown = [format!("{beside}: not in the lock file")];
        assert_eq!(compare(folder.root(), Engine::Rust).unwrap(), unknown);
        record(folder.root()).unwrap();
        std::fs::remove_file(folder.path(beside)).unwrap();
        let missing = [format!("{beside}: missing")];
        assert_eq!(compare(folder.root(), Engine::Rust).unwrap(), missing);
        assert!(compare(folder.root(), Engine::Lattice).unwrap().is_empty());
        folder.write(beside, "{}");
        std::fs::remove_file(folder.path(table)).unwrap();
        let missing = [format!("{table}: missing")];
        assert_eq!(compare(folder.root(), Engine::Rust).unwrap(), missing);
        assert!(compare(folder.root(), Engine::Lattice).unwrap().is_empty());
        folder.write(table, "one");
        for unused in ["step-", "Licenses", "DS_Store"] {
            assert!(!folder.read(ASSETS).contains(unused), "{unused}");
        }
        folder.write(&format!("{model}/data.bin"), "two");
        folder.write(&format!("{model}/more.bin"), "new");
        std::fs::remove_file(folder.path(&format!("{}/data.bin", name("dictionary")))).unwrap();
        let found = compare(folder.root(), Engine::Rust).unwrap();
        let mut kinds: Vec<&str> = found
            .iter()
            .map(|line| line.rsplit(": ").next().unwrap())
            .collect();
        kinds.sort();
        assert_eq!(kinds, ["changed", "missing", "not in the lock file"]);
    }
}
