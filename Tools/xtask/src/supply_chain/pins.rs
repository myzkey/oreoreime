//! What is pinned, as the lock files say it. Whatever a reader here does not
//! know is an error: nothing may pass a check by being skipped.
use crate::date::Date;
use crate::failure::{Failure, Result};
use crate::text::lines;
use crate::{files, json};
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// The crates of the engine, which are part of the app.
pub const ENGINE_LOCK: &str = "Packages/CorpusIME/Cargo.lock";
pub const ENGINE_LICENSES: &str = "Licenses/rust/manifest.json";
/// The crates of tools for development: checked and audited like those of the
/// engine, but not in the app and so not in its SBOM. A new tool is one line here.
pub const DEVELOPMENT_LOCKS: &[&str] = &[
    "Tools/xtask/Cargo.lock",
    "Packages/IMEQuality/Cargo.lock",
    "Packages/Trainer/Cargo.lock",
];
pub const DEVELOPMENT_LICENSES: &str = "Tools/xtask/Licenses/manifest.json";

/// Every Cargo.lock of the repository.
pub fn cargo_locks() -> impl Iterator<Item = &'static str> {
    std::iter::once(ENGINE_LOCK).chain(DEVELOPMENT_LOCKS.iter().copied())
}

pub const PYTHON: &str = "Packages/CorpusIME/Python/requirements.txt";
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
}

/// The crates of a Cargo.lock that come from somewhere else.
pub fn crates(root: &Path, name: &str) -> Result<Vec<Crate>> {
    parse_lock(&files::read(&root.join(name))?)
        .map_err(|error| Failure::from(format!("{name}: {error}")))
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
    found.retain(|package| !package.source.is_empty());
    Ok(found)
}

#[derive(Debug)]
pub struct Wheel {
    pub name: String,
    pub version: String,
}

/// Name and version of each requirement; a line without a hash is an error.
pub fn wheels(root: &Path) -> Result<Vec<Wheel>> {
    let pinned = Regex::new(r"^([A-Za-z0-9._-]+)==([^\s;]+)((?:\s+--hash=sha256:[0-9a-f]{64})+)$")
        .expect("a valid pattern");
    let text = files::read(&root.join(PYTHON))?
        .replace("\r\n", "\n")
        .replace("\\\n", " ");
    let mut found = Vec::new();
    for line in lines(&text) {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let Some(parts) = pinned.captures(line) else {
            let start: String = line.chars().take(60).collect();
            return Err(format!("{PYTHON}: not pinned with a hash: {start}").into());
        };
        found.push(Wheel {
            name: parts[1].into(),
            version: parts[2].into(),
        });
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
        assert_eq!(found.len(), 1);
        assert_eq!((&*found[0].name, &*found[0].version), ("a", "1.2.3"));
        assert_eq!((&*found[0].source, &*found[0].checksum), ("registry", "00"));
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
}
