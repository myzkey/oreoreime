//! Whether what is written down is complete and pinned. Needs no network.
use super::pins::{
    self, ASSETS, DEVELOPMENT_LICENSES, ENGINE_LICENSES, ENGINE_LOCK, PYTHON, SOURCES, SWIFT,
};
use super::workflow;
use crate::date::Date;
use crate::failure::Result;
use crate::text::is_hex;
use crate::{files, json};
use serde_json::Value;
use std::path::Path;

pub fn check(root: &Path, today: Date) -> Result<Vec<String>> {
    let mut problems = pins::exceptions(root, today)?.0;
    let engine = pins::collected(root, ENGINE_LICENSES)?;
    let development = pins::collected(root, DEVELOPMENT_LICENSES)?;
    for lock in pins::cargo_locks() {
        for package in pins::crates(root, lock)? {
            let (name, version) = (&package.name, &package.version);
            if !package
                .source
                .starts_with("registry+https://github.com/rust-lang/crates.io-index")
                || !is_hex(&package.checksum, 64)
            {
                problems.push(format!("{lock}: {name} has no checksum from crates.io"));
            }
            // The app ships only the notices of the engine, so its crates need them
            // there. A tool may also use what the engine uses.
            let others: &[_] = if lock == ENGINE_LOCK {
                &[]
            } else {
                &development
            };
            if !engine
                .iter()
                .chain(others)
                .any(|(n, v, license)| n == name && v == version && json::says(Some(license)))
            {
                problems.push(format!(
                    "{lock}: no license of {name} {version}; run cargo xtask collect-rust-licenses"
                ));
            }
        }
    }
    if let Err(error) = pins::wheels(root) {
        problems.push(error.message);
    }
    for package in pins::swift_packages(root)? {
        if !is_hex(&package.revision, 40) || !package.url.starts_with("https://") {
            problems.push(format!(
                "{SWIFT}: {} is not pinned to a commit",
                package.name
            ));
        }
    }
    for (key, source) in json::object(&json::read(&root.join(SOURCES))?)? {
        if !has_origin(key, source) {
            problems.push(format!(
                "{SOURCES}: {key} lacks its origin, license or hash"
            ));
        }
    }
    for (name, asset) in json::object(&json::read(&root.join(ASSETS))?)? {
        if !hashed(asset) || !json::says(asset.get("bytes")) {
            problems.push(format!("{ASSETS}: {name} has no hash"));
        }
    }
    for path in files::below(&root.join(".github/workflows"))? {
        let name = files::name_in(&root.join(".github/workflows"), &path)?;
        if path.is_file() && (name.ends_with(".yml") || name.ends_with(".yaml")) {
            let found = workflow::problems(&files::read(&path)?);
            problems.extend(found.iter().map(|problem| format!("{name}: {problem}")));
        }
    }
    Ok(problems)
}

fn hashed(value: &Value) -> bool {
    value["sha256"]
        .as_str()
        .is_some_and(|hash| is_hex(hash, 64))
}

fn has_origin(key: &str, source: &Value) -> bool {
    ["id", "url", "revision", "license", "role"]
        .into_iter()
        // The license of the dictionary is a choice of several: license_selection.
        .filter(|field| key != "dictionary" || !matches!(*field, "license" | "role"))
        .all(|field| json::says(source.get(field)))
        && hashed(source)
        && source["url"]
            .as_str()
            .is_some_and(|url| url.starts_with("https://"))
}

/// Lock files that nothing here looks at.
pub fn unknown_locks(names: &[String]) -> Vec<String> {
    let known = |name: &str| {
        pins::cargo_locks().any(|lock| lock == name) || name == PYTHON || name == SWIFT
    };
    names
        .iter()
        .filter(|name| {
            let file = name.rsplit('/').next().unwrap_or(name);
            let lock = matches!(file, "Cargo.lock" | "Package.resolved")
                || file.starts_with("requirements") && file.ends_with(".txt");
            lock && !known(name)
        })
        .map(|name| format!("{name}: not covered by the checks of the supply chain"))
        .collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::supply_chain::pins::{DEVELOPMENT_LOCKS, EXCEPTIONS};
    use crate::testing::{repository, Folder};
    use serde_json::json;

    pub fn today() -> Date {
        Date::parse("2026-12-30").unwrap()
    }

    pub fn copy() -> Folder {
        let folder = Folder::new();
        folder.take(&[
            ENGINE_LICENSES,
            DEVELOPMENT_LICENSES,
            PYTHON,
            SWIFT,
            SOURCES,
            ASSETS,
            EXCEPTIONS,
            "Data/engine-profile.json",
        ]);
        folder.take(&pins::cargo_locks().collect::<Vec<_>>());
        folder
    }

    /// One accepted vulnerability, with some of its fields changed.
    pub fn accept(folder: &Folder, changes: &[(&str, &str)]) {
        let mut item = json!({"id": "CVE-1", "reason": "not reached", "until": "2027-01-31"});
        for (field, value) in changes {
            item[field] = json!(value);
        }
        folder.write(EXCEPTIONS, json!([item]).to_string());
    }

    #[test]
    fn the_repository_is_pinned() {
        let none: Vec<String> = Vec::new();
        assert_eq!(check(&repository(), Date::today()).unwrap(), none);
        assert_eq!(check(copy().root(), today()).unwrap(), none);
        let names = files::of_repository(&repository()).unwrap();
        assert!(pins::cargo_locks().all(|lock| names.iter().any(|name| name == lock)));
        assert_eq!(unknown_locks(&names), none);
    }

    #[test]
    fn lock_files_that_nothing_checks_are_found() {
        let names = [
            "Tools/new/Cargo.lock",
            "requirements-dev.txt",
            "a/Package.resolved",
            "Cargo.toml",
            SWIFT,
        ];
        assert_eq!(unknown_locks(&names.map(String::from)).len(), 3);
    }

    #[test]
    fn missing_pins_are_found() {
        let folder = copy();
        for (name, old, new) in [
            (ENGINE_LOCK, "checksum = \"", "checksum = \"x"),
            (DEVELOPMENT_LOCKS[0], "checksum = \"", "checksum = \"x"),
            (
                DEVELOPMENT_LOCKS[0],
                "registry+https://github.com/rust-lang/crates.io-index",
                "git+https://example.org/a",
            ),
            (
                DEVELOPMENT_LICENSES,
                "\"declared_license\": \"",
                "\"declared_license\": \"\", \"x\": \"",
            ),
            (DEVELOPMENT_LICENSES, "\"version\": \"", "\"version\": \"9"),
            (PYTHON, "numpy==", "numpy>="),
            (PYTHON, "--hash=sha256:", "--hash=md5:"),
            (SWIFT, "\"revision\" : \"", "\"revision\" : \"main"),
            (SWIFT, "\"location\" : \"https:", "\"location\" : \"http:"),
            (SOURCES, "\"url\": \"https:", "\"url\": \"http:"),
            (SOURCES, "\"sha256\": \"", "\"sha256\": \"x"),
            (SOURCES, "\"revision\": \"", "\"revision\": \"\", \"x\": \""),
            (ASSETS, "\"sha256\": \"", "\"sha256\": \"x"),
            (ASSETS, "\"bytes\": ", "\"bytes\": 0, \"x\": "),
        ] {
            let before = folder.read(name);
            folder.replace(name, old, new);
            assert_eq!(
                check(folder.root(), today()).unwrap().len(),
                1,
                "{name}: {new}"
            );
            folder.write(name, before);
        }
        // What cannot be read does not pass either.
        for name in [ENGINE_LOCK, SWIFT, SOURCES, ASSETS, EXCEPTIONS] {
            let before = folder.read(name);
            folder.write(name, "?");
            assert!(check(folder.root(), today()).is_err(), "{name}");
            folder.write(name, before);
        }
    }

    #[test]
    fn workflows_of_the_repository_are_checked() {
        let folder = copy();
        folder.write(".github/workflows/a.yaml", "on: pull_request_target\n");
        let found = check(folder.root(), today()).unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found.iter().all(|problem| problem.starts_with("a.yaml: ")));
    }

    #[test]
    fn exceptions_end() {
        let folder = copy();
        for (changes, wrong) in [
            (&[][..], false),
            (&[("until", "2026-12-30")], false),
            (&[("until", "2026-12-29")], true),
            (&[("until", "2027-06-30")], true),
            (&[("reason", "")], true),
        ] {
            accept(&folder, changes);
            let found = check(folder.root(), today()).unwrap();
            assert_eq!(!found.is_empty(), wrong, "{changes:?}");
        }
        accept(&folder, &[("until", "some day")]);
        assert!(check(folder.root(), today()).is_err());
    }
}
