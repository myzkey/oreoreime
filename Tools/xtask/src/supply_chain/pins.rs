//! What is pinned, as the lock files say it. Whatever a reader here does not
//! know is an error: nothing may pass a check by being skipped.
use crate::date::Date;
use crate::failure::{Failure, Result};
use crate::text::lines;
use crate::{files, json};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// The lock of the Rust workspace in Packages: the engine, which is part of the app,
/// and the tools for development beside it. Only what the engine reaches is in the
/// app: see engine_crates.
pub const ENGINE_LOCK: &str = "Packages/Cargo.lock";
/// The package of the engine in that lock.
pub const ENGINE_PACKAGE: &str = "oreoreime-corpus";
pub const ENGINE_LICENSES: &str = "Licenses/rust/manifest.json";
/// The crates of tools for development: checked and audited like those of the
/// engine, but not in the app and so not in its SBOM. A new tool is one line here,
/// or a member of the workspace in Packages, whose crates the engine does not reach.
pub const DEVELOPMENT_LOCKS: &[&str] = &["Tools/xtask/Cargo.lock"];
pub const DEVELOPMENT_LICENSES: &str = "Tools/xtask/Licenses/manifest.json";

/// Every Cargo.lock of the repository.
pub fn cargo_locks() -> impl Iterator<Item = &'static str> {
    std::iter::once(ENGINE_LOCK).chain(DEVELOPMENT_LOCKS.iter().copied())
}

pub const SWIFT: &str = "Package.resolved";
pub const SOURCES: &str = "Data/sources.lock.json";
pub const ASSETS: &str = "Data/engine-assets.lock.json";
pub const EXCEPTIONS: &str = "Configuration/audit-exceptions.json";
const LONGEST_EXCEPTION: i64 = 90;

#[derive(Debug, Default)]
pub struct Crate {
    pub name: String,
    pub version: String,
    pub source: String,
    pub checksum: String,
    /// As the lock writes them: `name`, or `name version`, perhaps with a source.
    pub dependencies: Vec<String>,
}

/// The crates of a Cargo.lock that come from somewhere else.
pub fn crates(root: &Path, name: &str) -> Result<Vec<Crate>> {
    let mut found = packages(root, name)?;
    found.retain(|package| !package.source.is_empty());
    Ok(found)
}

/// Every package of a Cargo.lock, those of the workspace too.
fn packages(root: &Path, name: &str) -> Result<Vec<Crate>> {
    parse_lock(&files::read(&root.join(name))?)
        .map_err(|error| Failure::from(format!("{name}: {error}")))
}

/// The crates of ENGINE_LOCK that the engine reaches, and so the app has. The tools
/// beside it in the workspace may have more.
pub fn engine_crates(root: &Path) -> Result<Vec<Crate>> {
    let mut found = reached(packages(root, ENGINE_LOCK)?, ENGINE_PACKAGE)
        .map_err(|error| Failure::from(format!("{ENGINE_LOCK}: {error}")))?;
    found.retain(|package| !package.source.is_empty());
    Ok(found)
}

fn reached(packages: Vec<Crate>, start: &str) -> std::result::Result<Vec<Crate>, String> {
    let matches = |package: &Crate, wanted: &str| {
        let mut words = wanted.split(' ');
        words.next() == Some(package.name.as_str())
            && words
                .next()
                .is_none_or(|version| version == package.version)
    };
    let mut wanted = vec![start.to_string()];
    let mut taken = vec![false; packages.len()];
    while let Some(name) = wanted.pop() {
        let mut found = packages
            .iter()
            .enumerate()
            .filter(|(_, p)| matches(p, &name));
        let (index, package) = found.next().ok_or_else(|| format!("no package {name}"))?;
        if found.next().is_some() {
            return Err(format!("more than one package {name}"));
        }
        if !std::mem::replace(&mut taken[index], true) {
            wanted.extend(package.dependencies.iter().cloned());
        }
    }
    let mut taken = taken.into_iter();
    Ok(packages
        .into_iter()
        .filter(|_| taken.next() == Some(true))
        .collect())
}

fn parse_lock(text: &str) -> std::result::Result<Vec<Crate>, String> {
    let mut found: Vec<Crate> = Vec::new();
    let mut in_list = false;
    for line in lines(text) {
        let unknown = || format!("unknown line: {line}");
        if in_list {
            in_list = line != "]";
            let item = line.strip_prefix(" \"").and_then(|l| l.strip_suffix("\","));
            if in_list && item.is_none_or(|item| item.contains(['"', '\\'])) {
                return Err(unknown());
            }
            if let (true, Some(item), Some(package)) = (in_list, item, found.last_mut()) {
                package.dependencies.push(item.into());
            }
            continue;
        }
        match line {
            "" => continue,
            "[[package]]" => {
                found.push(Crate::default());
                continue;
            }
            _ if line.starts_with('#') => continue,
            _ => {}
        }
        let (key, value) = line.split_once(" = ").ok_or_else(unknown)?;
        let Some(package) = found.last_mut() else {
            // The version of the format, before the first package.
            if key == "version" && matches!(value, "3" | "4") {
                continue;
            }
            return Err(unknown());
        };
        let field = match key {
            "name" => &mut package.name,
            "version" => &mut package.version,
            "source" => &mut package.source,
            "checksum" => &mut package.checksum,
            "dependencies" if value == "[" => {
                in_list = true;
                continue;
            }
            _ => return Err(unknown()),
        };
        let value = value.strip_prefix('"').and_then(|v| v.strip_suffix('"'));
        match value {
            Some(value)
                if field.is_empty() && !value.is_empty() && !value.contains(['"', '\\']) =>
            {
                *field = value.into()
            }
            _ => return Err(unknown()),
        }
    }
    if in_list || found.is_empty() {
        return Err("cut off".into());
    }
    if found
        .iter()
        .any(|c| c.name.is_empty() || c.version.is_empty())
    {
        return Err("a package without a name or version".into());
    }
    Ok(found)
}

#[derive(Debug)]
pub struct SwiftPackage {
    pub name: String,
    pub url: String,
    pub version: Option<String>,
    pub revision: String,
}

impl SwiftPackage {
    /// `github.com/owner/name`
    pub fn short(&self) -> &str {
        let url = self.url.strip_prefix("https://").unwrap_or(&self.url);
        url.strip_suffix(".git").unwrap_or(url)
    }

    pub fn release(&self) -> Result<&str> {
        self.version
            .as_deref()
            .ok_or_else(|| format!("{SWIFT}: {} is not a release", self.name).into())
    }
}

pub fn swift_packages(root: &Path) -> Result<Vec<SwiftPackage>> {
    let resolved = json::read(&root.join(SWIFT))?;
    json::list(&resolved, "pins")?
        .iter()
        .map(|pin| {
            let state = &pin["state"];
            Ok(SwiftPackage {
                name: json::text(pin, "identity")?.into(),
                url: json::text(pin, "location")?.into(),
                version: state["version"].as_str().map(str::to_string),
                revision: state["revision"].as_str().unwrap_or_default().into(),
            })
        })
        .collect()
}

/// Problems of the list of accepted vulnerabilities, and until when each that
/// still holds is accepted.
pub fn exceptions(root: &Path, today: Date) -> Result<(Vec<String>, BTreeMap<String, Date>)> {
    let list = json::read(&root.join(EXCEPTIONS))?;
    let (mut problems, mut known) = (Vec::new(), BTreeMap::new());
    let items = list
        .as_array()
        .ok_or_else(|| Failure::from(format!("{EXCEPTIONS}: not a list")))?;
    for item in items {
        let id = json::text(item, "id")?;
        let until = item["until"]
            .as_str()
            .and_then(Date::parse)
            .ok_or_else(|| Failure::from(format!("{EXCEPTIONS}: {id} has no day of its end")))?;
        if !json::says(item.get("reason")) {
            problems.push(format!("{EXCEPTIONS}: {id} has no reason"));
        }
        if until > today.after(LONGEST_EXCEPTION) {
            problems.push(format!(
                "{EXCEPTIONS}: {id} lasts longer than {LONGEST_EXCEPTION} days"
            ));
        }
        if until < today {
            problems.push(format!("{EXCEPTIONS}: {id} ended on {until}"));
        } else {
            known.insert(id.to_string(), until);
        }
    }
    Ok((problems, known))
}

/// Name, version and license of the crates whose notices were collected.
pub fn collected(root: &Path, licenses: &str) -> Result<Vec<(String, String, Value)>> {
    let manifest = json::read(&root.join(licenses))?;
    json::list(&manifest, "packages")?
        .iter()
        .map(|package| {
            Ok((
                json::text(package, "name")?.into(),
                json::text(package, "version")?.into(),
                package["declared_license"].clone(),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCK: &str = "# made by cargo\nversion = 4\n\n[[package]]\nname = \"own\"\nversion = \"0.1.0\"\ndependencies = [\n \"a\",\n \"b 1.0.0\",\n]\n\n[[package]]\nname = \"a\"\nversion = \"1.2.3\"\nsource = \"registry\"\nchecksum = \"00\"\n";

    #[test]
    fn lock_files_are_read_whole_or_not_at_all() {
        let found = parse_lock(LOCK).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].dependencies, ["a", "b 1.0.0"]);
        assert_eq!((&*found[1].name, &*found[1].version), ("a", "1.2.3"));
        assert_eq!((&*found[1].source, &*found[1].checksum), ("registry", "00"));
        for (old, new) in [
            ("source =", "sources ="),
            ("source = \"registry\"", "source = 'registry'"),
            ("source = \"registry\"", "source=\"registry\""),
            ("source = \"registry\"", "source = \"\""),
            (
                "[[package]]\nname = \"a\"",
                "[[patch.unused]]\nname = \"a\"",
            ),
            ("name = \"a\"\n", ""),
            ("name = \"a\"", "name = \"a\"\nname = \"b\""),
            (" \"a\",", " a,"),
            ("]\n\n", ""),
            ("version = 4", "version = 9"),
            (LOCK, ""),
        ] {
            assert!(LOCK.contains(old), "{old}");
            assert!(parse_lock(&LOCK.replacen(old, new, 1)).is_err(), "{new}");
        }
    }

    #[test]
    fn the_engine_has_only_what_it_reaches() {
        let lock = r#"version = 4

[[package]]
name = "engine"
version = "0.1.0"
dependencies = [
 "a 1.0.0",
]

[[package]]
name = "tool"
version = "0.1.0"
dependencies = [
 "a 2.0.0",
 "engine",
 "c",
]

[[package]]
name = "a"
version = "1.0.0"
source = "registry"
checksum = "00"
dependencies = [
 "b",
]

[[package]]
name = "a"
version = "2.0.0"
source = "registry"
checksum = "00"

[[package]]
name = "b"
version = "1.0.0"
source = "registry"
checksum = "00"
dependencies = [
 "engine",
]

[[package]]
name = "c"
version = "1.0.0"
source = "registry"
checksum = "00"
"#;
        let names = |start: &str| -> Vec<String> {
            let found = reached(parse_lock(lock).unwrap(), start).unwrap();
            found
                .iter()
                .map(|p| format!("{} {}", p.name, p.version))
                .collect()
        };
        assert_eq!(names("engine"), ["engine 0.1.0", "a 1.0.0", "b 1.0.0"]);
        assert_eq!(names("tool").len(), 6);
        assert!(reached(parse_lock(lock).unwrap(), "a").is_err());
        assert!(reached(parse_lock(lock).unwrap(), "none").is_err());
    }

    #[test]
    fn the_app_has_the_crates_of_the_engine_alone() {
        let root = crate::testing::repository();
        let engine = engine_crates(&root).unwrap();
        assert!(engine.iter().any(|c| c.name == "serde_json"));
        assert!(engine.len() <= crates(&root, ENGINE_LOCK).unwrap().len());
        assert!(crates(&root, ENGINE_LOCK)
            .unwrap()
            .iter()
            .all(|c| c.name != ENGINE_PACKAGE));
    }
}
