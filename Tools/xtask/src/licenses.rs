//! The notices of what others wrote.
use crate::failure::Result;
use crate::options::Options;
use crate::supply_chain::{
    engine_crates, DEVELOPMENT_LICENSES, DEVELOPMENT_LOCKS, ENGINE_LICENSES, ENGINE_LOCK,
};
use crate::{files, json};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The original license of the application, and that of the pinned updater.
pub fn collect(root: &Path, arguments: &[String]) -> Result<()> {
    Options::parse(arguments, &[], &[], 0)?;
    let destination = root.join("Licenses");
    files::create_directory(&destination)?;
    for (from, to) in [
        ("LICENSE", "OreoreIME-MIT.txt"),
        (".build/checkouts/Sparkle/LICENSE", "Sparkle.txt"),
    ] {
        files::copy(&root.join(from), &destination.join(to))?;
    }
    println!("Collected application and updater license texts");
    Ok(())
}

/// The complete notices of the crates that the lock files select, from their sources.
pub fn collect_rust(root: &Path, arguments: &[String]) -> Result<()> {
    let options = Options::parse(arguments, &["--output"], &["--development"], 0)?;
    let development = options.has("--development");
    // The workspace of the engine has the tools beside it, which the app does not.
    let (locks, manifest): (Vec<&str>, _) = if development {
        let locks = DEVELOPMENT_LOCKS.iter().copied().chain([ENGINE_LOCK]);
        (locks.collect(), DEVELOPMENT_LICENSES)
    } else {
        (vec![ENGINE_LOCK], ENGINE_LICENSES)
    };
    let output = match options.value("--output") {
        Some(output) => PathBuf::from(output),
        None => root.join(manifest).with_file_name(""),
    };
    let mut found: Vec<Value> = Vec::new();
    for lock in locks {
        let metadata = files::output(
            Command::new("cargo")
                .args([
                    "metadata",
                    "--locked",
                    "--format-version",
                    "1",
                    "--manifest-path",
                ])
                .arg(root.join(lock).with_file_name("Cargo.toml")),
        )?;
        let metadata: Value = serde_json::from_str(&metadata)?;
        for package in json::list(&metadata, "packages")? {
            if !found.iter().any(|known| known["id"] == package["id"]) {
                found.push(package.clone());
            }
        }
    }
    if !development {
        let engine = engine_crates(root)?;
        found.retain(|package| {
            engine
                .iter()
                .any(|c| package["name"] == *c.name && package["version"] == *c.version)
        });
    }
    let packages = copy_notices(&found, &output)?;
    let count = packages.len();
    let record = if development {
        json!({"scope": "Tools for development and their pinned dependencies; not in the app", "packages": packages})
    } else {
        let hash = files::sha256(&root.join(ENGINE_LOCK))?;
        json!({"scope": "Own Rust worker and its pinned dependencies", "cargo_lock_sha256": hash, "packages": packages})
    };
    files::write(&output.join("manifest.json"), json::indented(&record, 2))?;
    println!("Copied complete notices for {count} pinned crates");
    Ok(())
}

fn copy_notices(packages: &[Value], output: &Path) -> Result<Vec<Value>> {
    if output.symlink_metadata().is_ok() {
        // Notices of crates that are not used any more must not stay behind.
        return Err(format!("{}: exists already; remove it first", output.display()).into());
    }
    files::create_directory(output)?;
    let mut packages: Vec<&Value> = packages
        .iter()
        .filter(|package| !package["source"].is_null())
        .collect();
    packages.sort_by_key(|package| package["name"].as_str());
    packages
        .into_iter()
        .map(|package| {
            let (name, version) = (
                json::text(package, "name")?,
                json::text(package, "version")?,
            );
            let source = Path::new(json::text(package, "manifest_path")?).with_file_name("");
            let directory = format!("{name}-{version}");
            files::create_directory(&output.join(&directory))?;
            let mut notices = Vec::new();
            for file in notices_in(&source)? {
                let path = format!("{directory}/{}", files::name_in(&source, &file)?);
                let copy = output.join(&path);
                files::copy(&file, &copy)?;
                notices.push(json!({"path": path, "sha256": files::sha256(&copy)?}));
            }
            if notices.is_empty() {
                return Err(format!("Missing complete notices for {name}").into());
            }
            Ok(json!({
                "name": name,
                "version": version,
                "declared_license": package["license"],
                "source": package["source"],
                "notices": notices,
            }))
        })
        .collect()
}

fn notices_in(source: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(source)? {
        let path = entry?.path();
        let name = files::name_in(source, &path)?.to_uppercase();
        let notice = ["LICENSE", "COPYING", "NOTICE", "UNLICENSE"]
            .iter()
            .any(|start| name.starts_with(start));
        if notice && path.is_file() {
            found.push(path);
        }
    }
    found.sort();
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    fn metadata(folder: &Folder) -> Vec<Value> {
        let package = |name: &str, source: Value| json!({"name": name, "version": "1.0.0", "license": "MIT", "source": source, "manifest_path": folder.path(&format!("{name}/Cargo.toml"))});
        vec![
            package("b", json!("registry")),
            package("own", Value::Null),
            package("a", json!("registry")),
        ]
    }

    #[test]
    fn complete_notices_are_copied() {
        let folder = Folder::new();
        for name in [
            "b/LICENSE-MIT",
            "b/copying",
            "b/README.md",
            "a/UNLICENSE",
            "a/src/LICENSE",
        ] {
            folder.write(name, name);
        }
        let output = folder.path("out");
        let packages = copy_notices(&metadata(&folder), &output).unwrap();
        let names: Vec<&Value> = packages.iter().map(|package| &package["name"]).collect();
        assert_eq!(names, ["a", "b"]);
        assert_eq!(packages[1]["notices"][0]["path"], "b-1.0.0/LICENSE-MIT");
        assert_eq!(packages[1]["notices"].as_array().unwrap().len(), 2);
        assert_eq!(folder.read("out/b-1.0.0/copying"), "b/copying");
        assert!(!folder.path("out/b-1.0.0/README.md").exists());
        // What is there already is neither mixed with it nor overwritten.
        assert!(copy_notices(&metadata(&folder), &output).is_err());
    }

    #[test]
    fn a_crate_without_a_notice_is_an_error() {
        let folder = Folder::new();
        folder.write("a/LICENSE", "a");
        folder.write("b/README.md", "b");
        let error = copy_notices(&metadata(&folder), &folder.path("out")).unwrap_err();
        assert_eq!(error.message, "Missing complete notices for b");
    }

    #[test]
    fn the_updater_must_have_its_license() {
        let folder = Folder::new();
        folder.write("LICENSE", "own");
        assert!(collect(folder.root(), &[]).is_err());
        folder.write(".build/checkouts/Sparkle/LICENSE", "updater");
        collect(folder.root(), &[]).unwrap();
        assert_eq!(folder.read("Licenses/OreoreIME-MIT.txt"), "own");
        assert_eq!(folder.read("Licenses/Sparkle.txt"), "updater");
    }
}
