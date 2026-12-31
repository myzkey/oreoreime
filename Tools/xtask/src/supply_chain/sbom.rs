//! A CycloneDX list of everything in a build. This program is not in it.
use super::assets;
use super::pins::{self, ASSETS, ENGINE_LICENSES, ENGINE_LOCK, SOURCES};
use crate::date;
use crate::engine::Engine;
use crate::failure::{Failure, Result};
use crate::json;
use serde_json::{json, Value};
use std::path::Path;
use std::process::{Command, Stdio};

pub fn sbom(root: &Path, engine: Engine) -> Result<Value> {
    let licenses = pins::collected(root, ENGINE_LICENSES)?;
    let mut components = Vec::new();
    for found in pins::crates(root, ENGINE_LOCK)? {
        let mut package = package("cargo", &found.name, &found.version);
        package["hashes"] = json!([{"alg": "SHA-256", "content": found.checksum}]);
        if let Some((_, _, license)) = licenses.iter().find(|(name, ..)| *name == found.name) {
            package["licenses"] = json!([{ "expression": license }]);
        }
        components.push(package);
    }
    for found in pins::swift_packages(root)? {
        let mut package = package("swift", found.short(), found.release()?);
        package["properties"] = json!([{"name": "revision", "value": found.revision}]);
        components.push(package);
    }
    if engine == Engine::Python {
        for found in pins::wheels(root)? {
            components.push(package("pypi", &found.name, &found.version));
        }
    }
    for (key, source) in json::object(&json::read(&root.join(SOURCES))?)? {
        let id = json::text(source, "id")?;
        let license = [source.get("license"), source.get("license_selection")]
            .into_iter()
            .find(|license| json::says(*license))
            .ok_or_else(|| Failure::from(format!("{SOURCES}: {key} has no license")))?;
        components.push(json!({
            "type": "data",
            "bom-ref": format!("source:{id}"),
            "name": id,
            "version": source["revision"],
            "hashes": [{"alg": "SHA-256", "content": source["sha256"]}],
            "licenses": [{"license": {"name": license}}],
            "externalReferences": [{"type": "distribution", "url": source["url"]}],
        }));
    }
    for (name, asset) in json::object(&json::read(&root.join(ASSETS))?)? {
        let model = name.ends_with(".safetensors");
        components.push(json!({
            "type": if model { "machine-learning-model" } else { "data" },
            "bom-ref": format!("asset:{name}"),
            "name": name,
            "hashes": [{"alg": "SHA-256", "content": asset["sha256"]}],
        }));
    }
    let changed = !printed(
        root,
        &["git", "status", "--porcelain", "--untracked-files=no"],
    )
    .is_empty();
    let swift = printed(root, &["swift", "--version"]);
    let checked = engine != Engine::Lattice && assets::compare(root, engine)?.is_empty();
    let build = [
        ("commit", printed(root, &["git", "rev-parse", "HEAD"])),
        ("changedSinceCommit", changed.to_string()),
        ("rust", printed(root, &["rustc", "--version"])),
        (
            "swift",
            swift.lines().next().unwrap_or("unknown").to_string(),
        ),
        ("system", printed(root, &["sw_vers", "-productVersion"])),
        ("engineDataChecked", checked.to_string()),
    ]
    .map(|(key, value)| json!({"name": format!("build:{key}"), "value": value}));
    Ok(json!({
        "bomFormat": "CycloneDX",
        "specVersion": "1.6",
        "version": 1,
        "metadata": {
            "timestamp": date::timestamp(),
            "component": {"type": "application", "name": "OreoreIME"},
            "properties": build,
        },
        "components": components,
    }))
}

fn package(kind: &str, name: &str, version: &str) -> Value {
    let url = format!("pkg:{kind}/{name}@{version}");
    json!({"type": "library", "bom-ref": url, "purl": url, "name": name, "version": version})
}

/// What a command says about this computer, or `unknown`.
fn printed(root: &Path, command: &[&str]) -> String {
    let done = Command::new(command[0])
        .args(&command[1..])
        .current_dir(root)
        .stderr(Stdio::null())
        .output();
    match done {
        Ok(done) if done.status.success() => {
            String::from_utf8_lossy(&done.stdout).trim().to_string()
        }
        _ => "unknown".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::repository;
    use std::collections::BTreeSet;

    #[test]
    fn the_list_of_a_build_names_everything() {
        let found = sbom(&repository(), Engine::Lattice).unwrap();
        let components = found["components"].as_array().unwrap();
        let all = |field: &str| -> BTreeSet<&str> {
            components
                .iter()
                .filter_map(|c| c[field].as_str())
                .collect()
        };
        let names = all("name");
        for name in [
            "serde_json",
            "github.com/sparkle-project/Sparkle",
            "unidic-cwj-202512",
        ] {
            assert!(names.contains(name), "{name}");
        }
        // Neither what the engine without a model does not use, nor this program.
        assert!(!names.contains("mlx") && !names.contains("regex"));
        assert_eq!(all("bom-ref").len(), components.len());
        let rust = sbom(&repository(), Engine::Rust).unwrap().to_string();
        assert!(!rust.contains("pkg:pypi/") && rust.contains("lexicon.bin"));
        assert!(rust.contains(crate::engine::NEXT_JUDGE));
        assert!(rust.contains(crate::engine::PREFERENCE));
        if let Ok(home) = std::env::var("HOME") {
            assert!(!found.to_string().contains(&home));
        }
        assert!(components
            .iter()
            .filter(|c| c["purl"]
                .as_str()
                .is_some_and(|url| url.starts_with("pkg:cargo/")))
            .all(|c| json::says(c["licenses"][0].get("expression"))));
    }
}
