//! `embed-engine APP --bundle-data`, for release builds: the dictionaries and
//! models go into the app's `Resources/Engine/data`, and its profile names them
//! relative to its own folder. The engine reads that profile with `--bundled` and
//! refuses any path that leads out (docs/security.md#変換エンジンの実行).
//!
//! Every copy of a file under build/data is compared with its hash in
//! Data/engine-assets.lock.json; a file there that is not recorded is refused.
//! Files of the repository itself, such as Data/candidate-validity.json, are taken
//! as they are committed.
use crate::failure::{Failure, Result};
use crate::supply_chain::{ASSETS, UNUSED};
use crate::{files, json};
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// The same fields as the engine's `src/worker/bundled.rs`.
const FIELDS: [&str; 8] = [
    "/dictionary",
    "/model",
    "/orthography_model",
    "/validity/weights",
    "/validity/morphology",
    "/validity/lexicon_table",
    "/validity/next/model",
    "/preference/model",
];
const FLAGS: [&str; 7] = [
    "--dictionary",
    "--context-model",
    "--word-model",
    "--content-word-model",
    "--word-frequency",
    "--local-costs",
    "--semantic-model",
];
/// The folder in `Resources/Engine` that holds them.
const DATA: &str = "data";

struct Copier {
    root: PathBuf,
    engine: PathBuf,
    /// Where each recorded file is, once every link is resolved.
    locked: BTreeMap<PathBuf, (String, String)>,
    unused: Regex,
    /// The connection costs of the search, which a morphology folder with the same
    /// ones does not need of its own: the engine maps the search's (ranking.rs).
    matrix: Option<String>,
    copied: BTreeSet<String>,
    bytes: u64,
}

fn matrix_of(folder: &Path) -> Option<String> {
    let manifest = json::read(&folder.join("manifest.json")).ok()?;
    manifest["artifacts"]["matrix.bin"]["sha256"]
        .as_str()
        .map(str::to_owned)
}

impl Copier {
    /// The file's name in the repository, and its recorded hash.
    fn name(&self, real: &Path) -> Result<(String, Option<String>)> {
        if let Some((name, sha256)) = self.locked.get(real) {
            return Ok((name.clone(), Some(sha256.clone())));
        }
        match files::name_in(&self.root, real) {
            Ok(name) if !name.starts_with("build/") => Ok((name, None)),
            _ => Err(Failure::from(format!(
                "{}: not in {ASSETS}",
                real.display()
            ))),
        }
    }

    fn destination(name: &str) -> String {
        format!(
            "{DATA}/{}",
            name.strip_prefix("build/data/").unwrap_or(name)
        )
    }

    fn copy(&mut self, real: &Path) -> Result<String> {
        let (name, sha256) = self.name(real)?;
        let destination = Self::destination(&name);
        if !self.copied.insert(destination.clone()) {
            return Ok(destination);
        }
        let to = self.engine.join(&destination);
        files::create_directory(to.parent().ok_or("No folder")?)?;
        // The contents: a link is never copied as a link.
        self.bytes += fs::copy(real, &to).map_err(|e| format!("{name}: {e}"))?;
        if let Some(sha256) = sha256 {
            if files::sha256(&to)? != sha256 {
                return Err(format!("{name}: not as recorded in {ASSETS}").into());
            }
        }
        Ok(destination)
    }

    /// The file or the folder PATH in the app; what is put in the profile.
    fn take(&mut self, path: &str, searched: bool) -> Result<String> {
        if !path.starts_with('/') {
            return Err(format!("{path}: build/engine/profile.json names it relative").into());
        }
        let real = Path::new(path)
            .canonicalize()
            .map_err(|_| format!("{path}: missing"))?;
        if real.is_file() {
            let taken = self.copy(&real)?;
            // What the engine reads beside a model of one file.
            let manifest = real.with_file_name("manifest.json");
            if manifest.is_file() {
                self.copy(&manifest.canonicalize()?)?;
            }
            return Ok(taken);
        }
        let shared = !searched && self.matrix.is_some() && matrix_of(&real) == self.matrix;
        let mut folder = None;
        for file in files::below(&real)? {
            let relative = files::name_in(&real, &file)?;
            if !file.is_file() || self.unused.is_match(&relative) {
                continue;
            }
            if shared && relative == "matrix.bin" {
                continue;
            }
            let taken = self.copy(&file.canonicalize()?)?;
            let here = taken.strip_suffix(&format!("/{relative}"));
            let here = here.ok_or_else(|| format!("{path}: its files are not in one folder"))?;
            match &folder {
                None => folder = Some(here.to_owned()),
                Some(folder) if folder == here => {}
                Some(_) => return Err(format!("{path}: its files are not in one folder").into()),
            }
        }
        folder.ok_or_else(|| format!("{path}: empty").into())
    }
}

/// Copies what PROFILE names into ENGINE and names it there instead. How many
/// bytes were copied.
pub fn bundle(root: &Path, profile: &mut Value, engine: &Path) -> Result<u64> {
    let root = root.canonicalize()?;
    let recorded = json::read(&root.join(ASSETS))?;
    let mut locked = BTreeMap::new();
    for (name, entry) in json::object(&recorded)? {
        let sha256 = json::text(entry, "sha256")?.to_owned();
        if let Ok(real) = root.join(name).canonicalize() {
            locked.insert(real, (name.clone(), sha256));
        }
    }
    let arguments = profile["base_arguments"].as_array_mut();
    let arguments = arguments.ok_or("The profile has no base_arguments")?;
    let dictionary = FLAGS[0];
    let search = arguments
        .iter()
        .position(|a| a.as_str() == Some(dictionary));
    let search = search
        .and_then(|at| arguments.get(at + 1))
        .and_then(Value::as_str);
    let search = search.ok_or("The profile has no dictionary")?.to_owned();
    let mut copier = Copier {
        root,
        engine: engine.to_path_buf(),
        locked,
        unused: Regex::new(UNUSED).expect("a valid pattern"),
        matrix: matrix_of(Path::new(&search)),
        copied: BTreeSet::new(),
        bytes: 0,
    };
    let mut take = |value: &mut Value, searched: bool| -> Result<()> {
        let path = value.as_str().ok_or("A path in the profile is not text")?;
        *value = copier.take(path, searched)?.into();
        Ok(())
    };
    for flag in FLAGS {
        // Where the engine looks: the first one.
        let at = arguments.iter().position(|a| a.as_str() == Some(flag));
        if let Some(value) = at.and_then(|at| arguments.get_mut(at + 1)) {
            take(value, flag == dictionary)?;
        }
    }
    for field in FIELDS {
        if let Some(value) = profile.pointer_mut(field).filter(|v| !v.is_null()) {
            let searched = value.as_str() == Some(&search);
            take(value, searched)?;
        }
    }
    Ok(copier.bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    use serde_json::json;

    const MATRIX: &str = r#"{"artifacts": {"matrix.bin": {"sha256": "m"}}}"#;

    /// build/data as the lock records it, and a profile that names it.
    fn repository() -> (Folder, Value) {
        let folder = Folder::new();
        let mut lock = serde_json::Map::new();
        for (name, contents) in [
            ("build/data/engine/dictionary/manifest.json", MATRIX),
            ("build/data/engine/dictionary/matrix.bin", "costs"),
            ("build/data/engine/dictionary/lexicon.sqlite3", "words"),
            ("build/data/engine/words/manifest.json", MATRIX),
            ("build/data/engine/words/matrix.bin", "costs"),
            ("build/data/engine/words/sys.dic", "words"),
            ("build/data/engine/word/wordlm.bin", "model"),
            ("build/data/engine/word/manifest.json", "{}"),
            ("build/data/engine/neural/best.safetensors", "weights"),
        ] {
            folder.write(name, contents);
            let sha256 = files::sha256(&folder.path(name)).unwrap();
            lock.insert(
                name.into(),
                json!({"bytes": contents.len(), "sha256": sha256}),
            );
        }
        folder.write(ASSETS, Value::Object(lock).to_string());
        // Never read by the app, and not recorded.
        folder.write("build/data/engine/neural/step-000100.safetensors", "old");
        folder.write("build/data/engine/dictionary/Licenses/a.txt", "notice");
        folder.write("Data/v.json", "{}");
        let at = |name: &str| folder.path(name).to_str().unwrap().to_owned();
        let profile = json!({
            "dictionary": at("build/data/engine/dictionary"),
            "model": at("build/data/engine/neural"),
            "orthography_model": at("build/data/engine/words"),
            "base_arguments": ["--dictionary", at("build/data/engine/dictionary"), "--word-model", at("build/data/engine/word/wordlm.bin"), "--rarity", "[1]"],
            "validity": {"weights": at("Data/v.json"), "morphology": at("build/data/engine/words"), "threshold": 0.9},
        });
        (folder, profile)
    }

    fn listed(folder: &Path) -> Vec<String> {
        let found = files::below(folder).unwrap().into_iter();
        let found = found.filter(|file| file.is_file());
        found
            .map(|file| files::name_in(folder, &file).unwrap())
            .collect()
    }

    #[test]
    fn the_app_holds_what_its_profile_names_and_nothing_else() {
        let (folder, mut profile) = repository();
        let engine = folder.path("A.app/Contents/Resources/Engine");
        let bytes = bundle(folder.root(), &mut profile, &engine).unwrap();
        assert_eq!(
            profile,
            json!({
                "dictionary": "data/engine/dictionary", "model": "data/engine/neural",
                "orthography_model": "data/engine/words",
                "base_arguments": ["--dictionary", "data/engine/dictionary", "--word-model", "data/engine/word/wordlm.bin", "--rarity", "[1]"],
                "validity": {"weights": "data/Data/v.json", "morphology": "data/engine/words", "threshold": 0.9},
            })
        );
        // The morphology has the search's connection costs: they are there once.
        assert_eq!(
            listed(&engine),
            [
                "data/Data/v.json",
                "data/engine/dictionary/lexicon.sqlite3",
                "data/engine/dictionary/manifest.json",
                "data/engine/dictionary/matrix.bin",
                "data/engine/neural/best.safetensors",
                "data/engine/word/manifest.json",
                "data/engine/word/wordlm.bin",
                "data/engine/words/manifest.json",
                "data/engine/words/sys.dic",
            ]
        );
        let sizes: u64 = listed(&engine)
            .iter()
            .map(|name| engine.join(name).metadata().unwrap().len())
            .sum();
        assert_eq!(bytes, sizes);
    }

    #[test]
    fn other_costs_of_the_morphology_are_taken_too() {
        let (folder, mut profile) = repository();
        let other = r#"{"artifacts": {"matrix.bin": {"sha256": "n"}}}"#;
        folder.write("build/data/engine/words/manifest.json", other);
        let mut lock = json::read(&folder.path(ASSETS)).unwrap();
        let path = folder.path("build/data/engine/words/manifest.json");
        lock["build/data/engine/words/manifest.json"]["sha256"] =
            files::sha256(&path).unwrap().into();
        folder.write(ASSETS, lock.to_string());
        let engine = folder.path("Engine");
        bundle(folder.root(), &mut profile, &engine).unwrap();
        assert!(engine.join("data/engine/words/matrix.bin").is_file());
    }

    #[test]
    fn what_is_not_as_recorded_is_refused() {
        type Change = fn(&Folder);
        let changes: [(&str, Change); 3] = [
            ("changed", |f| {
                f.write("build/data/engine/word/wordlm.bin", "other")
            }),
            ("not recorded", |f| {
                f.write("build/data/engine/neural/more.bin", "new")
            }),
            ("missing", |f| {
                fs::remove_file(f.path("build/data/engine/word/wordlm.bin")).unwrap()
            }),
        ];
        for (what, change) in changes {
            let (folder, mut profile) = repository();
            change(&folder);
            let result = bundle(folder.root(), &mut profile, &folder.path("Engine"));
            assert!(result.is_err(), "{what}");
        }
        let (folder, mut profile) = repository();
        profile["model"] = "build/data/engine/neural".into();
        assert!(bundle(folder.root(), &mut profile, &folder.path("Engine")).is_err());
    }

    #[test]
    fn links_are_followed_to_what_is_recorded() {
        let (folder, mut profile) = repository();
        // As in a worktree whose build/data is the main checkout's.
        let elsewhere = Folder::new();
        fs::rename(folder.path("build/data"), elsewhere.path("data")).unwrap();
        std::os::unix::fs::symlink(elsewhere.path("data"), folder.path("build/data")).unwrap();
        let engine = folder.path("Engine");
        bundle(folder.root(), &mut profile, &engine).unwrap();
        assert!(engine.join("data/engine/word/wordlm.bin").is_file());
        assert!(!engine.join("data/engine/word/wordlm.bin").is_symlink());
    }
}
