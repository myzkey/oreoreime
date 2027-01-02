//! Which engine is configured, as `cargo xtask configure-engine` writes it: the
//! worker in Rust (docs/rust-worker.md).
use crate::{
    child::Lines,
    error::{unusable, Error, Result},
    object,
    value::Value,
};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

#[derive(Debug)]
pub struct Runtime {
    pub executable: PathBuf,
    /// The program that has the search in it: the worker itself.
    pub search: PathBuf,
    pub configuration: PathBuf,
    pub profile: Value,
    given: Value,
}

impl Runtime {
    pub fn read(file: &Path) -> Result<Self> {
        let parsed = |path: &Path| Value::parse(&std::fs::read(path).ok()?).ok();
        let unknown = || {
            Error::Unusable(format!(
                "{}: not an engine that can be asked",
                file.display()
            ))
        };
        let given = parsed(file).ok_or_else(unknown)?;
        let arguments = given["arguments"].as_list().unwrap_or_default();
        let words: Option<Vec<&str>> = arguments.iter().map(Value::as_str).collect();
        let executable = given["executable"].as_str().ok_or_else(unknown)?;
        // One program for all; what the worker in Python was started with is not
        // taken any more.
        let place = match words.ok_or_else(unknown)?[..] {
            ["worker", "--configuration", _] => 2,
            _ => return Err(unknown()),
        };
        let configuration = PathBuf::from(arguments[place].as_str().unwrap_or_default());
        let profile = parsed(&configuration).filter(|profile| profile.as_map().is_some());
        let (executable, search) = (executable.into(), executable.into());
        let found = Self {
            executable,
            search,
            configuration,
            profile: profile.ok_or_else(unknown)?,
            given,
        };
        found.base()?;
        Ok(found)
    }

    pub fn base(&self) -> Result<Vec<String>> {
        let list = self.profile["base_arguments"].as_list();
        let words: Option<Vec<String>> =
            list.and_then(|list| list.iter().map(|w| w.as_str().map(str::to_owned)).collect());
        words.map_or_else(
            || {
                let name = self.configuration.display();
                unusable(format!("{name}: no base_arguments"))
            },
            Ok,
        )
    }

    /// Where a file or folder is that follows this argument.
    pub fn argument(&self, name: &str) -> Result<PathBuf> {
        let words = self.base()?;
        let at = words.iter().position(|word| word == name);
        at.and_then(|at| words.get(at + 1))
            .map(PathBuf::from)
            .ok_or_else(|| Error::Unusable(format!("the profile has no {name}")))
    }

    /// The worker itself, without the app around it.
    pub fn worker(&self) -> Result<Lines> {
        let words = self.given["arguments"].items();
        let mut command = Command::new(&self.executable);
        command
            .args(words.filter_map(Value::as_str))
            .env_clear()
            .env("PATH", "/usr/bin:/bin");
        Lines::start(&mut command)
            .map_err(|e| Error::Unusable(format!("the worker did not start: {e}")))
    }

    /// Whether the engine answers with all of its parts. The worker in Rust answers from
    /// the dictionary alone while it opens the others, or when they cannot be used, and
    /// says so only to those who ask with a trace.
    pub fn check(&self) -> Result<()> {
        const PATIENCE: Duration = Duration::from_secs(60);
        let mut worker = self.worker()?;
        let started = Instant::now();
        loop {
            worker.send(&object! {"reading": "きょう", "limit": 8usize, "trace": true});
            let answer = worker.answer(PATIENCE.as_secs_f64()).ok();
            let answer = answer.and_then(|answer| Value::parse(&answer).ok());
            let Some(answer) = answer else {
                return unusable("the worker did not answer");
            };
            let alone = answer["ranking"].as_str();
            if alone == Some("opening") && started.elapsed() < PATIENCE {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            if let Some(why) = alone.or(answer["fallback"].as_str()) {
                return unusable(format!("the worker does not answer as configured: {why}"));
            }
            if answer["surfaces"].items().len() == 0 {
                return unusable("the worker found nothing for a common word");
            }
            return Ok(());
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A made-up configuration of the worker in FOLDER.
    pub fn written(folder: &Path, profile: &Value) -> PathBuf {
        let configuration = folder.join("profile.json").display().to_string();
        std::fs::write(&configuration, profile.line()).unwrap();
        let program = folder.join("search").display().to_string();
        let words = vec!["worker".to_owned(), "--configuration".into(), configuration];
        let file = folder.join("EngineRuntime.json");
        let value = object! {"executable": program, "arguments": words};
        std::fs::write(&file, value.line()).unwrap();
        file
    }

    pub fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("ime-quality-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn the_worker_is_known() {
        let folder = folder("runtime");
        let profile = object! {"base_arguments": vec!["--dictionary", "d"], "model": "m"};
        let runtime = Runtime::read(&written(&folder, &profile)).unwrap();
        assert_eq!(runtime.search, folder.join("search"));
        assert_eq!(runtime.executable, runtime.search);
        assert_eq!(runtime.argument("--dictionary").unwrap(), Path::new("d"));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// A made-up worker in Rust that gives these answers, one a request.
    pub fn answering(name: &str, answers: &[&str]) -> Runtime {
        let folder = folder(name);
        let file = written(&folder, &object! {"base_arguments": Vec::<Value>::new()});
        let lines = answers.join("\n");
        let script = format!("#!/bin/sh\nwhile read -r line; do read -r answer <&3 || exit 0; echo \"OREOREIME:$answer\"; done 3<<'END'\n{lines}\nEND\n");
        let program = folder.join("search");
        std::fs::write(&program, script).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        Runtime::read(&file).unwrap()
    }

    #[test]
    fn a_worker_that_answers_from_the_dictionary_alone_is_noticed() {
        let whole = r#"{"surfaces":["今日"]}"#;
        let opening = r#"{"surfaces":["今日"],"ranking":"opening"}"#;
        let check = |answers: &[&str]| answering("runtime-check", answers).check();
        check(&[opening, opening, whole]).unwrap();
        for wrong in [
            r#"{"surfaces":["今日"],"ranking":"unusable"}"#,
            r#"{"surfaces":["今日"],"engine":"v1","fallback":"error"}"#,
            r#"{"surfaces":[]}"#,
            "no JSON",
        ] {
            assert!(check(&[wrong]).is_err(), "{wrong}");
        }
        assert!(check(&[]).is_err());
    }

    #[test]
    fn what_is_no_configuration_of_a_worker_is_told() {
        let folder = folder("runtime-wrong");
        let file = written(&folder, &object! {"model": "m"});
        assert!(Runtime::read(&file).is_err(), "no base_arguments");
        for text in [
            r#"{"executable": "x", "arguments": ["--dictionary", "d"]}"#,
            r#"{"executable": "x", "arguments": ["worker", "--configuration"]}"#,
            r#"{"arguments": ["worker", "--configuration", "p"]}"#,
            // The worker in Python, which is gone.
            r#"{"executable": "p", "arguments": ["w.py", "--worker", "s", "--configuration", "c"]}"#,
            "{",
        ] {
            std::fs::write(&file, text).unwrap();
            assert!(matches!(Runtime::read(&file), Err(Error::Unusable(_))));
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
