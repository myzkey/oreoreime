//! Which engine the app starts, and with what. Until #134 that is the worker in
//! Python, or with `--lattice` the search alone.
use crate::failure::{Failure, Result};
use crate::options::Options;
use crate::{files, json};
use serde_json::{json, Value};
use std::path::Path;

const WORKER: &str = "Packages/CorpusIME/Python/worker.py";
const PROGRAM: &str = "Packages/CorpusIME/target/release/oreoreime-corpus";

/// Resolves the data of this computer into build/engine, which Git ignores.
pub fn configure(root: &Path, arguments: &[String]) -> Result<()> {
    let options = Options::parse(arguments, &["--python", "--output"], &["--lattice"], 0)?;
    let path = |name: &str, default: &str| match options.value(name) {
        Some(path) => path.into(),
        None => root.join(default),
    };
    let python = path("--python", "build/data/wiki-tools/bin/python");
    let output = path("--output", "build/engine");
    let written = configured(root, options.has("--lattice"), &python, &output)?;
    println!("{written}");
    Ok(())
}

fn configured(root: &Path, lattice: bool, python: &Path, output: &Path) -> Result<String> {
    let mut config = json::read(&root.join("Data/engine-profile.json"))?;
    let dictionary = artifact(root, json::text(&config, "dictionary")?)?;
    let manifest = json::read(&Path::new(&dictionary).join("manifest.json"))?;
    if manifest.get("external_engine_assets_used") != Some(&Value::Bool(false)) {
        return Err("Independent dictionary provenance is required".into());
    }
    let program = artifact(root, PROGRAM)?;
    files::create_directory(output)?;
    let output = output.canonicalize()?;
    let runtime = if lattice {
        json!({
            "executable": program,
            "arguments": ["--dictionary", dictionary, "--weights", "[1,1,0.5,0,0,0,0,0,0]"],
        })
    } else {
        for field in ["dictionary", "model", "orthography_model"] {
            resolve(root, &mut config, field)?;
        }
        if let Some(validity) = config.get_mut("validity") {
            for field in ["weights", "morphology", "lexicon"] {
                resolve(root, validity, field)?;
            }
        }
        if let Some(ranking) = config.get_mut("v2_ranking") {
            resolve(root, ranking, "model")?;
        }
        let arguments = config["base_arguments"]
            .as_array_mut()
            .ok_or("No list in the field base_arguments")?;
        for value in arguments {
            let text = value.as_str().ok_or("base_arguments holds only text")?;
            if text.starts_with("build/data/") {
                *value = artifact(root, text)?.into();
            }
        }
        if !python.is_file() {
            return Err(
                "Python environment missing; create build/data/wiki-tools or use --lattice".into(),
            );
        }
        let profile = output.join("profile.json");
        files::write(&profile, json::indented(&config, 2))?;
        json!({
            // Not resolved: the environment is where the link to Python lies.
            "executable": files::path_text(&std::path::absolute(python)?)?,
            "arguments": [
                files::path_text(&root.join(WORKER))?,
                "--worker", program,
                "--configuration", files::path_text(&profile)?,
            ],
        })
    };
    let file = output.join("EngineRuntime.json");
    files::write(&file, json::indented(&runtime, 2))?;
    files::path_text(&file)
}

fn resolve(root: &Path, config: &mut Value, field: &str) -> Result<()> {
    let path = artifact(root, json::text(config, field)?)?;
    config[field] = path.into();
    Ok(())
}

fn artifact(root: &Path, name: &str) -> Result<String> {
    let path = root.join(name).canonicalize().map_err(|_| {
        Failure::from(format!(
            "Missing runtime data: {name}. See README.md for data setup."
        ))
    })?;
    files::path_text(&path)
}

/// Writes the configuration of build/engine into an app, for the engine that
/// Scripts/build.sh has put there.
pub fn embed(root: &Path, arguments: &[String]) -> Result<()> {
    let options = Options::parse(arguments, &[], &[], 1)?;
    let resources = Path::new(&options.rest[0]).join("Contents/Resources");
    let mut config = json::read(&root.join("build/engine/EngineRuntime.json"))?;
    let program = json!("@RESOURCES@/Engine/oreoreime-corpus");
    let arguments = json::list(&config, "arguments")?.clone();
    if arguments.first() == Some(&json!("--dictionary")) {
        config["executable"] = program;
    } else {
        let [_, worker, _, name, profile] = &arguments[..] else {
            return Err("build/engine/EngineRuntime.json: unexpected arguments".into());
        };
        if (worker, name) != (&json!("--worker"), &json!("--configuration")) {
            return Err("build/engine/EngineRuntime.json: unexpected arguments".into());
        }
        // A copy: what is tried in build/engine later must not change the app.
        let profile = profile.as_str().ok_or("The configuration is not a path")?;
        files::copy(Path::new(profile), &resources.join("Engine/profile.json"))?;
        config["arguments"] = json!([
            "@RESOURCES@/Engine/worker.py",
            worker,
            program,
            name,
            "@RESOURCES@/Engine/profile.json",
        ]);
    }
    files::write(
        &resources.join("EngineRuntime.json"),
        json::ascii(json::one_line(&config)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{arguments, Folder};

    const PROFILE: &str = r#"{"weights": [1, 0.5], "dictionary": "build/data/d", "model": "build/data/m",
        "orthography_model": "build/data/o", "base_arguments": ["--dictionary", "build/data/d", "--rarity", "[1.5,1e7,9]"],
        "validity": {"weights": "Data/v.json", "morphology": "build/data/o", "lexicon": "build/data/l.npz", "threshold": 0.9},
        "v2_ranking": {"model": "Data/r.json"}}"#;

    fn repository() -> Folder {
        let folder = Folder::new();
        folder.write("Data/engine-profile.json", PROFILE);
        folder.write(
            "build/data/d/manifest.json",
            r#"{"external_engine_assets_used": false}"#,
        );
        for name in [
            "build/data/m/a",
            "build/data/o/a",
            "build/data/l.npz",
            "Data/v.json",
            "Data/r.json",
            "python",
            PROGRAM,
        ] {
            folder.write(name, "");
        }
        folder
    }

    fn make(folder: &Folder, lattice: bool) -> Result<String> {
        configured(
            folder.root(),
            lattice,
            &folder.path("python"),
            &folder.path("build/engine"),
        )
    }

    #[test]
    fn paths_of_this_computer_are_filled_in() {
        let folder = repository();
        let at = |name: &str| folder.path(name).to_str().unwrap().to_string();
        let written = make(&folder, false).unwrap();
        assert_eq!(written, at("build/engine/EngineRuntime.json"));
        let runtime = json::read(Path::new(&written)).unwrap();
        assert_eq!(
            runtime,
            json!({"executable": at("python"), "arguments": [at(WORKER), "--worker", at(PROGRAM), "--configuration", at("build/engine/profile.json")]})
        );
        let profile = json::read(&folder.path("build/engine/profile.json")).unwrap();
        assert_eq!(
            profile["base_arguments"],
            json!([
                "--dictionary",
                at("build/data/d"),
                "--rarity",
                "[1.5,1e7,9]"
            ])
        );
        assert_eq!(
            profile["validity"],
            json!({"weights": at("Data/v.json"), "morphology": at("build/data/o"), "lexicon": at("build/data/l.npz"), "threshold": 0.9})
        );
        assert_eq!(profile["v2_ranking"]["model"], at("Data/r.json"));
        assert_eq!(profile["weights"], json!([1, 0.5]));
    }

    #[test]
    fn the_search_alone_needs_neither_python_nor_models() {
        let folder = repository();
        for name in ["python", "build/data/m/a", "Data/v.json"] {
            std::fs::remove_file(folder.path(name)).unwrap();
        }
        assert!(make(&folder, false).is_err());
        let runtime = json::read(Path::new(&make(&folder, true).unwrap())).unwrap();
        assert_eq!(runtime["arguments"][0], "--dictionary");
        assert_eq!(runtime["arguments"][3], "[1,1,0.5,0,0,0,0,0,0]");
    }

    #[test]
    fn missing_data_and_dictionaries_of_others_are_refused() {
        let folder = repository();
        for name in [
            "build/data/m/a",
            "build/data/l.npz",
            "Data/r.json",
            "python",
            PROGRAM,
        ] {
            let path = folder.path(name);
            let away = folder.path("away");
            // The directory of the model, not a file in it.
            let path = if name.ends_with("/a") {
                path.parent().unwrap().to_path_buf()
            } else {
                path
            };
            std::fs::rename(&path, &away).unwrap();
            assert!(make(&folder, false).is_err(), "{name}");
            std::fs::rename(&away, &path).unwrap();
        }
        assert!(make(&folder, false).is_ok());
        for manifest in [r#"{"external_engine_assets_used": true}"#, "{}"] {
            folder.write("build/data/d/manifest.json", manifest);
            for lattice in [false, true] {
                let error = make(&folder, lattice).unwrap_err();
                assert_eq!(
                    error.message,
                    "Independent dictionary provenance is required"
                );
            }
        }
    }

    #[test]
    fn the_app_refers_only_to_itself() {
        let folder = repository();
        folder.write("A.app/Contents/Resources/Engine/worker.py", "");
        let app = arguments(&[folder.path("A.app").to_str().unwrap()]);
        make(&folder, false).unwrap();
        embed(folder.root(), &app).unwrap();
        assert_eq!(
            folder.read("A.app/Contents/Resources/EngineRuntime.json"),
            format!("{{\"executable\": \"{}\", \"arguments\": [\"@RESOURCES@/Engine/worker.py\", \"--worker\", \"@RESOURCES@/Engine/oreoreime-corpus\", \"--configuration\", \"@RESOURCES@/Engine/profile.json\"]}}\n", folder.path("python").display())
        );
        assert_eq!(
            folder.read("A.app/Contents/Resources/Engine/profile.json"),
            folder.read("build/engine/profile.json")
        );
        make(&folder, true).unwrap();
        embed(folder.root(), &app).unwrap();
        let runtime =
            json::read(&folder.path("A.app/Contents/Resources/EngineRuntime.json")).unwrap();
        assert_eq!(runtime["executable"], "@RESOURCES@/Engine/oreoreime-corpus");
        folder.write(
            "build/engine/EngineRuntime.json",
            r#"{"executable": "a", "arguments": ["b", "c"]}"#,
        );
        assert!(embed(folder.root(), &app).is_err());
    }
}
