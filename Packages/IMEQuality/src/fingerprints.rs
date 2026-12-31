//! What a result depends on. Everything is read whole: an engine is a few gigabytes,
//! which takes seconds.
use crate::{
    error::{Error, Result},
    hash, object,
    probe::BINARY,
    runtime::{Runtime, Worker},
    value::{Map, Value},
};
use oreoreime_core::sha256;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
};

const LOOKUPS: [&str; 2] = ["Data/postal-codes.tsv", "Data/loanwords.tsv"];
const PACKAGES: &str = r#"import importlib.metadata as m, json, sys; print(json.dumps([sys.version, sorted((d.metadata["Name"], d.version) for d in m.distributions())]))"#;

fn file(path: &Path) -> Result<String> {
    hash::file(path)
        .map_err(|error| Error::Unusable(format!("the engine is not complete: {error}")))
}

fn folder(folder: &Path) -> Result<Value> {
    fn below(top: &Path, folder: &Path, found: &mut BTreeMap<String, Value>) -> Result<()> {
        let unreadable = |e| Error::Unusable(format!("the engine is not complete: {e}"));
        for entry in std::fs::read_dir(folder).map_err(unreadable)? {
            let path = entry.map_err(unreadable)?.path();
            if path.is_dir() {
                // The texts of licences decide nothing.
                if !path.ends_with("Licenses") && !path.is_symlink() {
                    below(top, &path, found)?;
                }
            } else if path.is_file() {
                let name = path.strip_prefix(top).unwrap_or(&path);
                found.insert(name.to_string_lossy().into_owned(), file(&path)?.into());
            }
        }
        Ok(())
    }
    let mut files = BTreeMap::new();
    below(folder, folder, &mut files)?;
    if files.is_empty() {
        return Err(Error::Unusable(format!(
            "{}: nothing of the engine is there",
            folder.display()
        )));
    }
    Ok(files.into_iter().collect::<Map>().into())
}

fn output(root: &Path, program: &Path, words: &[&str]) -> Result<Vec<u8>> {
    let done = Command::new(program).args(words).current_dir(root).output();
    done.ok()
        .filter(|done| done.status.success())
        .map(|done| done.stdout)
        .ok_or_else(|| {
            let name = program.file_name().unwrap_or_default().display();
            Error::Unusable(format!("{name} did not say what it is"))
        })
}

/// The commit, and the hash of what was changed since.
pub fn commit(root: &Path) -> Result<String> {
    let git = |words: &[&str]| output(root, Path::new("git"), words);
    let parts = [
        "diff",
        "HEAD",
        "--",
        "Packages",
        "Tools",
        "Data",
        "Package.swift",
    ];
    let changed = git(&parts)?;
    let head = String::from_utf8_lossy(&git(&["rev-parse", "HEAD"])?)
        .trim()
        .to_owned();
    Ok(if changed.is_empty() {
        head
    } else {
        format!("{head}+{}", &sha256::hex(&changed)[..16])
    })
}

/// Of a path of this computer only what the last two parts are called.
fn named(value: &Value) -> Value {
    match value {
        Value::Map(map) => map
            .0
            .iter()
            .map(|(name, value)| (name.clone(), named(value)))
            .collect::<Map>()
            .into(),
        Value::List(list) => list.iter().map(named).collect(),
        Value::Text(text) if text.starts_with('/') => {
            let parts: Vec<&str> = text.split('/').filter(|part| !part.is_empty()).collect();
            parts[parts.len().saturating_sub(2)..].join("/").into()
        }
        other => other.clone(),
    }
}

/// One hash for each part, and what they were made of, without any path of this
/// computer.
pub fn engine(root: &Path, configuration: &Path) -> Result<(Value, Value)> {
    let runtime = Runtime::read(configuration)?;
    let profile = &runtime.profile;
    let place = |name: &str| {
        let found = profile[name].as_str().map(PathBuf::from);
        found.ok_or_else(|| Error::Unusable(format!("the profile has no {name}")))
    };
    let mut program = object! {
        "probe": file(&root.join(BINARY))?,
        "search": file(&runtime.search)?,
    };
    let mut data = object! {
        "dictionary": folder(&place("dictionary")?)?,
        "orthography": folder(&place("orthography_model")?)?,
    };
    for name in ["--context-model", "--word-model", "--content-word-model"] {
        let own = runtime.argument(name)?;
        let own = own.parent().unwrap_or(Path::new("."));
        data.set(name.trim_start_matches('-'), folder(own)?);
    }
    match &runtime.worker {
        Worker::Python { script } => {
            let said = output(root, &runtime.executable, &["-c", PACKAGES])?;
            let said = Value::parse(&said)
                .map_err(|e| Error::Unusable(format!("the packages of Python: {e}")))?;
            program.set("packages", said.digest());
            let beside = script.parent().unwrap_or(Path::new("."));
            let files = std::fs::read_dir(beside)
                .map_err(|e| Error::Unusable(format!("the engine is not complete: {e}")))?;
            let files = files.filter_map(|entry| Some(entry.ok()?.path()));
            for path in files.filter(|path| path.extension().is_some_and(|e| e == "py")) {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                program.set(&name, file(&path)?);
            }
        }
        Worker::Rust => {
            program.set("worker", "rust");
            // Only this worker reads its words from a table of its own.
            if let Some(table) = profile["validity"]["lexicon_table"].as_str() {
                data.set("lexicon", object! {"lexicon.bin": file(Path::new(table))?});
            }
        }
    }
    for name in LOOKUPS {
        data.set(name, file(&root.join(name))?);
    }
    let parts = object! {
        "engine": program,
        "model": folder(&place("model")?)?,
        "dictionary": data,
        "profile": named(profile),
    };
    let prints = parts
        .pairs()
        .map(|(name, part)| (name.clone(), Value::from(part.digest())));
    Ok((prints.collect::<Map>().into(), parts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::tests as made;

    /// A made-up repository with an engine in it.
    fn engine_in(name: &str, rust: bool) -> (PathBuf, PathBuf) {
        let root = made::folder(name);
        let put = |name: &str, text: &str| {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path.display().to_string()
        };
        for name in LOOKUPS.into_iter().chain([BINARY, "search"]) {
            put(name, name);
        }
        put("python/worker.py", "import model");
        put("python/notes.txt", "x");
        // What stands for Python says what is installed.
        let python = PathBuf::from(put("python3", "#!/bin/sh\necho '[\"3.14\", []]'\n"));
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).unwrap();
        let folder = |name: &str| {
            let path = put(&format!("data/{name}/a.bin"), name);
            put(&format!("data/{name}/Licenses/MIT"), name);
            path
        };
        let above = |path: String| path.trim_end_matches("/a.bin").to_owned();
        let base = [
            "--context-model".into(),
            folder("context"),
            "--word-model".into(),
            folder("word"),
            "--content-word-model".into(),
            folder("content"),
        ];
        let profile = object! {
            "base_arguments": base.to_vec(),
            "dictionary": above(folder("dictionary")),
            "model": above(folder("model")),
            "orthography_model": above(folder("orthography")),
            "validity": object! {"lexicon_table": put("data/lexicon.bin", "words"), "threshold": 0.9},
        };
        let runtime = made::written(&root, rust, &profile);
        (root, runtime)
    }

    #[test]
    fn each_part_has_its_own_hash_for_both_workers() {
        let mut seen = Vec::new();
        for rust in [false, true] {
            let (root, runtime) = engine_in(&format!("prints-{rust}"), rust);
            let (before, parts) = engine(&root, &runtime).unwrap();
            // Nobody learns from it where this computer keeps what.
            assert!(!parts.line().contains(root.to_str().unwrap()));
            assert!(!parts.line().contains("MIT\""));
            assert_eq!(engine(&root, &runtime).unwrap().0, before);
            let of_python = [
                ("python/worker.py", "engine"),
                ("python3", "engine"),
                ("data/lexicon.bin", "none"),
            ];
            let of_rust = [
                ("data/lexicon.bin", "dictionary"),
                ("python/worker.py", "none"),
                ("python3", "none"),
            ];
            let changes = [
                ("search", "engine"),
                (BINARY, "engine"),
                ("data/model/a.bin", "model"),
                ("data/word/a.bin", "dictionary"),
                ("data/orthography/a.bin", "dictionary"),
                ("data/word/Licenses/MIT", "none"),
                ("Data/loanwords.tsv", "dictionary"),
            ];
            for (name, part) in changes
                .into_iter()
                .chain(if rust { of_rust } else { of_python })
            {
                let place = root.join(name);
                let old = std::fs::read_to_string(&place).unwrap();
                std::fs::write(&place, old.replace("3.14", "3.15") + "\n#").unwrap();
                let (after, _) = engine(&root, &runtime).unwrap();
                for name_of in ["engine", "model", "dictionary", "profile"] {
                    let same = before[name_of] == after[name_of];
                    // Of Python itself only what it says counts.
                    assert_eq!(same, name_of != part, "{name}: {name_of}, rust {rust}");
                }
                std::fs::write(&place, old).unwrap();
            }
            seen.push(before);
            std::fs::remove_file(root.join("data/lexicon.bin")).unwrap();
            assert_eq!(engine(&root, &runtime).is_err(), rust);
            std::fs::remove_dir_all(&root).unwrap();
        }
        assert!(seen[0]["engine"] != seen[1]["engine"]);
        assert!(seen[0]["model"] == seen[1]["model"]);
    }

    #[test]
    fn paths_are_named_by_their_ends() {
        let value = object! {"a": "/one/two/three", "b": vec!["/x", "y/z"], "c": 1usize};
        assert_eq!(
            named(&value),
            object! {"a": "two/three", "b": vec!["x", "y/z"], "c": 1usize}
        );
    }
}
