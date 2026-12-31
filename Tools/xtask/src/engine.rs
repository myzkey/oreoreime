//! Which engine the app starts, and with what: the worker in Rust (#134), the one in
//! Python with `--engine python`, the way back for now, or the search alone with
//! `--lattice`.
use crate::failure::{Failure, Result};
use crate::options::Options;
use crate::supply_chain::ASSETS;
use crate::{files, json};
use serde_json::{json, Value};
use std::path::Path;

const WORKER: &str = "Packages/CorpusIME/Python/worker.py";
/// The judge that may take the place of v1's: `--judge next`.
pub const NEXT_JUDGE: &str = "Data/validity-next.json";
/// What orders the candidates after the judge: `--preference next`.
pub const PREFERENCE: &str = "Data/preference-next.json";
const PROGRAM: &str = "Packages/CorpusIME/target/release/oreoreime-corpus";
const TABLE_IS_MADE: &str =
    "Scripts/build.sh makes this table, or see docs/rust-worker.md; --engine python does without.";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Engine {
    Python,
    Rust,
    Lattice,
}

impl Engine {
    /// NAME is what follows `--engine`.
    pub fn chosen(name: Option<&str>, lattice: bool) -> Result<Self> {
        match (name, lattice) {
            (None, true) => Ok(Self::Lattice),
            (None | Some("rust"), false) => Ok(Self::Rust),
            (Some("python"), false) => Ok(Self::Python),
            _ => Err(Failure::usage(
                "Use --engine rust, --engine python or --lattice",
            )),
        }
    }
}

/// Resolves the data of this computer into build/engine, which Git ignores.
pub fn configure(root: &Path, arguments: &[String]) -> Result<()> {
    let valued = [
        "--engine",
        "--python",
        "--output",
        "--judge",
        "--preference",
    ];
    let options = Options::parse(arguments, &valued, &["--lattice"], 0)?;
    let engine = Engine::chosen(options.value("--engine"), options.has("--lattice"))?;
    let path = |name: &str, default: &str| match options.value(name) {
        Some(path) => path.into(),
        None => root.join(default),
    };
    let python = path("--python", "build/data/wiki-tools/bin/python");
    let output = path("--output", "build/engine");
    // Only the worker in Rust has these (docs/validity-next.md, docs/preference.md).
    let asked = |name: &str, present: &str| match options.value(name) {
        None => Ok(false),
        Some(value) if value == present => Ok(false),
        Some("next") if engine == Engine::Rust => Ok(true),
        _ => Err(Failure::usage(format!(
            "Use {name} next with --engine rust"
        ))),
    };
    let next = Next {
        judge: asked("--judge", "v1")?,
        preference: asked("--preference", "none")?,
    };
    let written = configured(root, engine, next, &python, &output)?;
    println!("{written}");
    Ok(())
}

/// What takes part only when asked for.
struct Next {
    judge: bool,
    preference: bool,
}

/// The model NAME, and what the lock file says that it is.
fn recorded(root: &Path, name: &str) -> Result<Value> {
    let recorded = json::read(&root.join(ASSETS))?;
    let sha256 = recorded[name]["sha256"].as_str();
    Ok(json!({
        "model": artifact(root, name)?,
        "sha256": sha256.ok_or_else(|| Failure::from(format!("{name} is not in the lock file")))?,
    }))
}

fn configured(
    root: &Path,
    engine: Engine,
    next: Next,
    python: &Path,
    output: &Path,
) -> Result<String> {
    let mut config = json::read(&root.join("Data/engine-profile.json"))?;
    let dictionary = artifact(root, json::text(&config, "dictionary")?)?;
    let manifest = json::read(&Path::new(&dictionary).join("manifest.json"))?;
    if manifest.get("external_engine_assets_used") != Some(&Value::Bool(false)) {
        return Err("Independent dictionary provenance is required".into());
    }
    let program = artifact(root, PROGRAM)?;
    files::create_directory(output)?;
    let output = output.canonicalize()?;
    let runtime = if engine == Engine::Lattice {
        json!({
            "executable": program,
            "arguments": ["--dictionary", dictionary, "--weights", "[1,1,0.5,0,0,0,0,0,0]"],
        })
    } else {
        for field in ["dictionary", "model", "orthography_model"] {
            resolve(root, &mut config, field)?;
        }
        if let Some(validity) = config.get_mut("validity") {
            // The words of the dictionary, in the form that each of them reads.
            let (lexicon, other) = match engine {
                Engine::Rust => ("lexicon_table", "lexicon"),
                _ => ("lexicon", "lexicon_table"),
            };
            if let Some(validity) = validity.as_object_mut() {
                validity.shift_remove(other);
            }
            for field in ["weights", "morphology", lexicon] {
                resolve(root, validity, field).map_err(|error| match field {
                    "lexicon_table" => Failure::from(format!("{} {TABLE_IS_MADE}", error.message)),
                    _ => error,
                })?;
            }
            if next.judge {
                validity["next"] = recorded(root, NEXT_JUDGE)?;
            }
        }
        if next.preference {
            config["preference"] = recorded(root, PREFERENCE)?;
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
        if engine == Engine::Python && !python.is_file() {
            return Err(
                "Python environment missing; create build/data/wiki-tools or leave --engine python out"
                    .into(),
            );
        }
        let profile = output.join("profile.json");
        files::write(&profile, json::indented(&config, 2))?;
        let profile = files::path_text(&profile)?;
        if engine == Engine::Rust {
            json!({"executable": program, "arguments": ["worker", "--configuration", profile]})
        } else {
            json!({
                // Not resolved: the environment is where the link to Python lies.
                "executable": files::path_text(&std::path::absolute(python)?)?,
                "arguments": [
                    files::path_text(&root.join(WORKER))?,
                    "--worker", program,
                    "--configuration", profile,
                ],
            })
        }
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
    // A copy: what is tried in build/engine later must not change the app.
    let take = |profile: &Value| -> Result<&str> {
        let profile = profile.as_str().ok_or("The configuration is not a path")?;
        files::copy(Path::new(profile), &resources.join("Engine/profile.json"))?;
        Ok("@RESOURCES@/Engine/profile.json")
    };
    let texts: Vec<&str> = arguments.iter().filter_map(Value::as_str).collect();
    match texts[..] {
        ["--dictionary", ..] => config["executable"] = program,
        ["worker", "--configuration", _] => {
            config["executable"] = program;
            config["arguments"] = json!(["worker", "--configuration", take(&arguments[2])?]);
        }
        [_, "--worker", _, "--configuration", _] => {
            config["arguments"] = json!([
                "@RESOURCES@/Engine/worker.py",
                "--worker",
                program,
                "--configuration",
                take(&arguments[4])?,
            ]);
        }
        _ => return Err("build/engine/EngineRuntime.json: unexpected arguments".into()),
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
        "validity": {"weights": "Data/v.json", "morphology": "build/data/o", "lexicon": "build/data/l.npz", "lexicon_table": "build/data/l.bin", "threshold": 0.9},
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

    fn make(folder: &Folder, engine: Engine) -> Result<String> {
        configured(
            folder.root(),
            engine,
            Next {
                judge: false,
                preference: false,
            },
            &folder.path("python"),
            &folder.path("build/engine"),
        )
    }

    #[test]
    fn paths_of_this_computer_are_filled_in() {
        let folder = repository();
        let at = |name: &str| folder.path(name).to_str().unwrap().to_string();
        let written = make(&folder, Engine::Python).unwrap();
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
        assert!(make(&folder, Engine::Python).is_err());
        let runtime = json::read(Path::new(&make(&folder, Engine::Lattice).unwrap())).unwrap();
        assert_eq!(runtime["arguments"][0], "--dictionary");
        assert_eq!(runtime["arguments"][3], "[1,1,0.5,0,0,0,0,0,0]");
    }

    #[test]
    fn the_worker_in_rust_needs_its_own_table_and_no_python() {
        let folder = repository();
        let at = |name: &str| folder.path(name).to_str().unwrap().to_string();
        let error = make(&folder, Engine::Rust).unwrap_err().message;
        assert!(error.contains("l.bin") && error.contains("--engine python"));
        folder.write("build/data/l.bin", "");
        for name in ["python", "build/data/l.npz"] {
            std::fs::remove_file(folder.path(name)).unwrap();
        }
        let runtime = json::read(Path::new(&make(&folder, Engine::Rust).unwrap())).unwrap();
        assert_eq!(
            runtime,
            json!({"executable": at(PROGRAM), "arguments": ["worker", "--configuration", at("build/engine/profile.json")]})
        );
        let profile = json::read(&folder.path("build/engine/profile.json")).unwrap();
        assert_eq!(
            profile["validity"],
            json!({"weights": at("Data/v.json"), "morphology": at("build/data/o"), "lexicon_table": at("build/data/l.bin"), "threshold": 0.9})
        );
        folder.write("A.app/Contents/Resources/Engine/oreoreime-corpus", "");
        let app = arguments(&[&at("A.app")]);
        embed(folder.root(), &app).unwrap();
        assert_eq!(
            folder.read("A.app/Contents/Resources/EngineRuntime.json"),
            "{\"executable\": \"@RESOURCES@/Engine/oreoreime-corpus\", \"arguments\": [\"worker\", \"--configuration\", \"@RESOURCES@/Engine/profile.json\"]}\n"
        );
        assert_eq!(
            folder.read("A.app/Contents/Resources/Engine/profile.json"),
            folder.read("build/engine/profile.json")
        );
    }

    #[test]
    fn the_next_judge_is_only_used_when_asked_for() {
        let folder = repository();
        let make = |more: &[&str]| {
            configure(folder.root(), &arguments(more))?;
            json::read(&folder.path("build/engine/profile.json"))
        };
        folder.write("build/data/l.bin", "");
        folder.write(NEXT_JUDGE, "{}");
        folder.write(ASSETS, "{}");
        let rust = ["--engine", "rust", "--judge", "next"];
        assert!(make(&rust).is_err());
        folder.write(ASSETS, format!(r#"{{"{NEXT_JUDGE}": {{"sha256": "ab"}}}}"#));
        let model = folder.path(NEXT_JUDGE);
        assert_eq!(
            make(&rust).unwrap()["validity"]["next"],
            json!({"model": model.to_str().unwrap(), "sha256": "ab"})
        );
        for without in [&rust[..2], &["--engine", "rust", "--judge", "v1"]] {
            assert_eq!(make(without).unwrap()["validity"].get("next"), None);
        }
        assert_eq!(make(&rust[2..]).unwrap(), make(&rust).unwrap());
        for wrong in [["python", "next"], ["rust", "v3"]] {
            let wrong = ["--engine", wrong[0], "--judge", wrong[1]];
            assert_eq!(make(&wrong).unwrap_err().code, 2);
        }

        let preferring = ["--engine", "rust", "--preference", "next"];
        folder.write(PREFERENCE, "{}");
        assert!(make(&preferring).is_err());
        folder.write(ASSETS, format!(r#"{{"{PREFERENCE}": {{"sha256": "cd"}}}}"#));
        let model = folder.path(PREFERENCE);
        let made = make(&preferring).unwrap();
        assert_eq!(
            made["preference"],
            json!({"model": model.to_str().unwrap(), "sha256": "cd"})
        );
        assert_eq!(made["validity"].get("next"), None);
        assert_eq!(make(&rust[..2]).unwrap().get("preference"), None);
        // Rust is the default, and the only one that has it.
        assert_eq!(make(&preferring[2..]).unwrap(), made);
        let python = ["--engine", "python", "--preference", "next"];
        assert_eq!(make(&python).unwrap_err().code, 2);
    }

    #[test]
    fn one_engine_is_chosen() {
        for (name, lattice, engine) in [
            (None, false, Engine::Rust),
            (Some("python"), false, Engine::Python),
            (Some("rust"), false, Engine::Rust),
            (None, true, Engine::Lattice),
        ] {
            assert_eq!(Engine::chosen(name, lattice).unwrap(), engine);
        }
        for (name, lattice) in [
            (Some("rust"), true),
            (Some("python"), true),
            (Some("swift"), false),
        ] {
            assert_eq!(Engine::chosen(name, lattice).unwrap_err().code, 2);
        }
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
            assert!(make(&folder, Engine::Python).is_err(), "{name}");
            std::fs::rename(&away, &path).unwrap();
        }
        assert!(make(&folder, Engine::Python).is_ok());
        for manifest in [r#"{"external_engine_assets_used": true}"#, "{}"] {
            folder.write("build/data/d/manifest.json", manifest);
            for engine in [Engine::Python, Engine::Rust, Engine::Lattice] {
                let error = make(&folder, engine).unwrap_err();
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
        make(&folder, Engine::Python).unwrap();
        embed(folder.root(), &app).unwrap();
        assert_eq!(
            folder.read("A.app/Contents/Resources/EngineRuntime.json"),
            format!("{{\"executable\": \"{}\", \"arguments\": [\"@RESOURCES@/Engine/worker.py\", \"--worker\", \"@RESOURCES@/Engine/oreoreime-corpus\", \"--configuration\", \"@RESOURCES@/Engine/profile.json\"]}}\n", folder.path("python").display())
        );
        assert_eq!(
            folder.read("A.app/Contents/Resources/Engine/profile.json"),
            folder.read("build/engine/profile.json")
        );
        make(&folder, Engine::Lattice).unwrap();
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
