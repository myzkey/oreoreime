//! Opt-in tests of the app that is installed on this Mac. They send no key
//! events and change no user data, but they run the real app, and the recovery
//! test replaces it for a while, so nothing happens without `--run`.
use crate::failure::{Failure, Result};
use crate::options::Options;
use crate::{files, json, plist};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const BUNDLE: &str = "io.github.myzkey.inputmethod.oreoreime";
const STAGES: &str = ".oreoreime-install.";

fn installed() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
    Ok(Path::new(&home).join("Library/Input Methods/OreoreIME.app"))
}

/// Whether `--run` was given; without it the command refuses with `why`.
fn confirmed(arguments: &[String], why: &str) -> Result<()> {
    if Options::parse(arguments, &[], &["--run"], 0)?.has("--run") {
        Ok(())
    } else {
        Err(Failure::usage(format!("--run is required: {why}")))
    }
}

/// Every file and link of a bundle: the hash of a file, the target of a link.
/// Directories are not listed, and links are not followed.
#[derive(Debug, PartialEq)]
enum Entry {
    File(String),
    Link(PathBuf),
}

fn manifest(app: &Path) -> Result<BTreeMap<String, Entry>> {
    let mut found = BTreeMap::new();
    for path in files::below(app)? {
        let kind = fs::symlink_metadata(&path)?.file_type();
        let entry = if kind.is_symlink() {
            Entry::Link(fs::read_link(&path)?)
        } else if path.is_file() {
            Entry::File(files::sha256(&path)?)
        } else {
            continue;
        };
        found.insert(files::name_in(app, &path)?, entry);
    }
    Ok(found)
}

/// The Info.plist of an OreoreIME bundle, and no other.
fn metadata(app: &Path) -> Result<Value> {
    let value = plist::read(&app.join("Contents/Info.plist"))?;
    identified(value)
}

fn identified(value: Value) -> Result<Value> {
    if value["CFBundleIdentifier"] != BUNDLE {
        return Err("Unexpected application identity".into());
    }
    Ok(value)
}

fn version(metadata: &Value) -> Result<String> {
    Ok(json::text(metadata, "CFBundleVersion")?.to_string())
}

/// Stays the same when a directory is moved, unlike its path.
fn identity(path: &Path) -> Result<(u64, u64)> {
    let found = fs::metadata(path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok((found.dev(), found.ino()))
}

// The recovery test.

pub fn recovery(root: &Path, arguments: &[String]) -> Result<()> {
    confirmed(
        arguments,
        "this test exercises the real installed application",
    )?;
    match recover(root) {
        Ok(true) => Ok(()),
        Ok(false) => Err(Failure::reported()),
        Err(failure) if failure.code == 1 => {
            Err(format!("Recovery integration test stopped: {}", failure.message).into())
        }
        Err(failure) => Err(failure),
    }
}

/// The current input source and the entries of OreoreIME in the catalog.
fn catalog(root: &Path) -> Result<(String, Vec<String>)> {
    let status = files::output(
        Command::new("swift")
            .current_dir(root)
            .args(["Scripts/input-source.swift", "status"]),
    )?;
    parse_catalog(&status)
}

fn parse_catalog(status: &str) -> Result<(String, Vec<String>)> {
    let current = status
        .lines()
        .find_map(|line| line.strip_prefix("Current: "))
        .ok_or("The input sources did not say which one is current")?;
    let mut own: Vec<String> = status
        .lines()
        .filter(|line| line.starts_with(BUNDLE))
        .map(str::to_string)
        .collect();
    own.sort();
    Ok((current.to_string(), own))
}

/// The names in a directory that start with `prefix` and end with `suffix`.
fn named(directory: &Path, prefix: &str, suffix: &str) -> Result<BTreeSet<PathBuf>> {
    let mut found = BTreeSet::new();
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(found),
        Err(error) => return Err(format!("{}: {error}", directory.display()).into()),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(prefix)
            && name.ends_with(suffix)
            && name.len() >= prefix.len() + suffix.len()
        {
            found.insert(entry.path());
        }
    }
    Ok(found)
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn recover(root: &Path) -> Result<bool> {
    let installed = installed()?;
    let parent = installed.parent().ok_or("No folder of input methods")?;
    let qa = root.join("build/qa");
    let output = qa.join("install-recovery");
    metadata(&root.join("build/OreoreIME.app"))?;
    let before_version = version(&metadata(&installed)?)?;
    let before = manifest(&installed)?;
    let before_identity = identity(&installed)?;
    let (current, before_catalog) = catalog(root)?;
    if !current.starts_with("com.apple.") {
        return Err("Select a system input source before this recovery test".into());
    }
    let pending = Command::new("/usr/bin/defaults")
        .args(["read", BUNDLE, "OreoreIMEUpdateSourceRestore"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if pending.success() {
        return Err("An existing restore intent must finish before this test".into());
    }
    let lock = parent.join(".oreoreime-install.lock");
    if exists(&lock) {
        return Err("Another installation is in progress".into());
    }
    let stages_before = named(parent, STAGES, "")?;
    let journals_before = named(&qa, "install-", ".json")?;
    files::create_directory(&output)?;
    let log = output.join("installer.log");
    let stream = fs::File::create(&log).map_err(|error| format!("{}: {error}", log.display()))?;
    // The installer owns rollback. Never end it on a timeout mid-exchange.
    let result = Command::new("/bin/zsh")
        .current_dir(root)
        .args(["Scripts/install.sh", "--use-built-bundle"])
        .env("OREOREIME_INSTALL_TEST_FAILURE", "after-register")
        .stdout(stream.try_clone()?)
        .stderr(stream)
        .status()?;
    let (after_current, after_catalog) = catalog(root)?;
    let journals: Vec<PathBuf> = named(&qa, "install-", ".json")?
        .difference(&journals_before)
        .cloned()
        .collect();
    let states = journals
        .iter()
        .map(|path| json::read(path))
        .collect::<Result<Vec<_>>>()?;
    let mut checks = Map::new();
    let mut check = |name: &str, passed: bool| {
        checks.insert(name.into(), passed.into());
    };
    check(
        "previous_directory_inode_restored",
        identity(&installed)? == before_identity,
    );
    check(
        "new_bundle_retained_separately",
        states.len() == 1 && states.iter().all(failed_bundle_is_the_new_staged_inode),
    );
    check(
        "injected_failure_reached",
        !result.success() && files::read(&log)?.contains("Injected registration-phase failure"),
    );
    check(
        "entire_previous_bundle_restored",
        manifest(&installed)? == before,
    );
    check(
        "previous_version_restored",
        version(&metadata(&installed)?)? == before_version,
    );
    check("previous_catalog_restored", after_catalog == before_catalog);
    check("system_input_unchanged", after_current == current);
    check("lock_released", !exists(&lock));
    check(
        "staging_cleaned",
        named(parent, STAGES, "")? == stages_before,
    );
    check(
        "rollback_recorded",
        journals.len() == 1 && states.iter().all(|state| state["phase"] == "rolled-back"),
    );
    let report = recovery_report(checks, &before_version);
    let text = json::ascii(json::indented(&report, 2));
    files::write(&output.join("result.json"), &text)?;
    print!("{text}");
    Ok(report["passed"] == true)
}

/// The bundle that failed is kept beside the backup, and it is the one that
/// was staged, not a copy.
fn failed_bundle_is_the_new_staged_inode(state: &Value) -> bool {
    let Some(backup) = state["backup"].as_str() else {
        return false;
    };
    let failed = Path::new(backup).with_extension("failed");
    failed.is_dir()
        && identity(&failed)
            .is_ok_and(|(device, inode)| state["new_identity"] == json!([device, inode]))
}

fn recovery_report(checks: Map<String, Value>, previous_version: &str) -> Value {
    let passed = checks.values().all(|value| *value == true);
    json!({"passed": passed, "checks": checks, "previous_version": previous_version})
}

// The engine of the installed app.

pub fn engine(root: &Path, arguments: &[String]) -> Result<()> {
    confirmed(arguments, "this test executes the installed engine")?;
    let app = installed()?;
    let metadata = plist::read(&app.join("Contents/Info.plist"))?;
    let metadata = identified(metadata)
        .map_err(|_| Failure::from("Unexpected installed application identity"))?;
    signature(&app)?;
    let before = manifest(&app)?;
    let mut checks = Map::new();
    for name in ["conversion", "symbol"] {
        let items = json::read(&root.join(format!("Tests/Fixtures/{name}-corpus.json")))?;
        let items = items.as_array().ok_or("A corpus is not a list")?;
        let first = items.first().ok_or("A corpus is empty")?;
        // Repeat within the live worker, then verify a fresh worker starts too.
        let mut repeated = items.clone();
        repeated.push(first.clone());
        let mut rows = requests(&app, &repeated, 100)?;
        rows.extend(requests(&app, std::slice::from_ref(first), 30)?);
        let passed = rows.iter().filter(|row| row["passed"] == true).count();
        checks.insert(
            name.into(),
            json!({"passed": passed, "total": rows.len(), "cases": rows}),
        );
    }
    let unchanged = before == manifest(&app)?;
    signature(&app)?;
    let report = engine_report(version(&metadata)?, unchanged, checks);
    let destination = root.join("build/qa/install-runtime/result.json");
    files::create_directory(destination.parent().ok_or("No folder for the result")?)?;
    files::write(&destination, json::ascii(json::indented(&report, 2)))?;
    let mut summary = report.clone();
    if let Some(fields) = summary.as_object_mut() {
        fields.remove("checks");
    }
    print!("{}", json::ascii(json::one_line(&summary)));
    for (name, result) in json::object(&report["checks"])? {
        println!("Installed {name}: {}/{}", result["passed"], result["total"]);
    }
    if report["passed"] == true {
        Ok(())
    } else {
        Err(Failure::reported())
    }
}

fn signature(app: &Path) -> Result<()> {
    files::succeed(
        Command::new("codesign")
            .args(["--verify", "--strict", "--deep"])
            .arg(app),
    )
}

/// Asks a new worker of the installed app for the readings of `items`.
fn requests(app: &Path, items: &[Value], limit: usize) -> Result<Vec<Value>> {
    let folder = files::Temporary::new()?;
    let input = folder.root().join("input");
    let output = folder.root().join("output");
    let mut lines = String::new();
    for item in items {
        lines += &json::one_line(&json!({"reading": json::text(item, "reading")?, "limit": limit}));
    }
    files::write(&input, lines)?;
    let status = files::within(
        Duration::from_secs(90),
        Command::new(app.join("Contents/MacOS/OreoreIME"))
            .arg("--engine-worker")
            .env_remove("OREOREIME_ENGINE_CONFIG")
            .stdin(fs::File::open(&input)?)
            .stdout(fs::File::create(&output)?)
            .stderr(Stdio::null()),
    )?;
    if !status.success() {
        return Err("Installed engine worker did not exit successfully".into());
    }
    judge(items, &files::read(&output)?, limit)
}

/// Whether each answer holds the expected surface among at most `limit`
/// different, non-empty ones.
fn judge(items: &[Value], output: &str, limit: usize) -> Result<Vec<Value>> {
    let rows = output
        .lines()
        .filter_map(|line| line.strip_prefix("OREOREIME:"))
        .map(serde_json::from_str::<Value>)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if rows.len() != items.len() {
        return Err("Installed engine response count did not match requests".into());
    }
    items
        .iter()
        .zip(&rows)
        .map(|(item, row)| {
            let surfaces = json::list(row, "surfaces")?;
            let texts: Vec<&str> = surfaces.iter().filter_map(Value::as_str).collect();
            let different: BTreeSet<&str> = texts.iter().copied().collect();
            let passed = (1..=limit).contains(&surfaces.len())
                && texts.len() == surfaces.len()
                && different.len() == surfaces.len()
                && texts.iter().all(|text| !text.is_empty())
                && texts.contains(&json::text(item, "surface")?);
            Ok(json!({"id": item["id"], "passed": passed}))
        })
        .collect()
}

fn engine_report(build: String, unchanged: bool, checks: Map<String, Value>) -> Value {
    let all = checks
        .values()
        .all(|check| check["passed"] == check["total"]);
    json!({
        "installedBuild": build,
        "bundle_unchanged": unchanged,
        "strict_signature_after_runtime": true,
        "checks": checks,
        "passed": unchanged && all,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{arguments, Folder};

    #[test]
    fn nothing_runs_without_run() {
        for command in [recovery, engine] {
            let root = Path::new("/nonexistent");
            assert_eq!(command(root, &[]).unwrap_err().code, 2);
            assert_eq!(command(root, &arguments(&["--dry"])).unwrap_err().code, 2);
            assert_eq!(command(root, &arguments(&["a"])).unwrap_err().code, 2);
        }
        assert!(confirmed(&arguments(&["--run"]), "").is_ok());
        assert!(confirmed(&arguments(&["--run=1"]), "").is_err());
    }

    #[test]
    fn a_manifest_holds_files_and_links_but_not_directories() {
        let folder = Folder::new();
        folder.write("A.app/Contents/Info.plist", "abc");
        folder.write("A.app/Contents/Resources/empty", "");
        std::os::unix::fs::symlink("Resources", folder.path("A.app/Contents/Link")).unwrap();
        let app = folder.path("A.app");
        let found = manifest(&app).unwrap();
        assert_eq!(
            found,
            BTreeMap::from([
                (
                    "Contents/Info.plist".to_string(),
                    Entry::File(
                        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into()
                    )
                ),
                ("Contents/Link".to_string(), Entry::Link("Resources".into())),
                (
                    "Contents/Resources/empty".to_string(),
                    Entry::File(
                        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".into()
                    )
                ),
            ])
        );
        folder.write("A.app/Contents/Resources/empty", "x");
        assert_ne!(manifest(&app).unwrap(), found);
        folder.write("A.app/Contents/Resources/empty", "");
        assert_eq!(manifest(&app).unwrap(), found);
        fs::create_dir(folder.path("A.app/Contents/New")).unwrap();
        assert_eq!(manifest(&app).unwrap(), found);
    }

    #[test]
    fn only_oreoreime_is_accepted() {
        let value = json!({"CFBundleIdentifier": BUNDLE, "CFBundleVersion": "7"});
        assert_eq!(version(&identified(value).unwrap()).unwrap(), "7");
        assert!(identified(json!({"CFBundleIdentifier": "example.other"})).is_err());
        assert!(identified(json!({})).is_err());
        assert!(version(&json!({"CFBundleVersion": 7})).is_err());
    }

    #[test]
    fn the_catalog_is_read_from_the_status() {
        let status = format!(
            "{BUNDLE}.Roman\nsomething\n{BUNDLE}.Japanese\nCurrent: com.apple.keylayout.ABC\n"
        );
        let (current, own) = parse_catalog(&status).unwrap();
        assert_eq!(current, "com.apple.keylayout.ABC");
        assert_eq!(
            own,
            [format!("{BUNDLE}.Japanese"), format!("{BUNDLE}.Roman")]
        );
        assert!(parse_catalog("nothing\n").is_err());
    }

    #[test]
    fn stages_and_records_are_found_by_name() {
        let folder = Folder::new();
        for name in [
            "install-a.json",
            "install-.json",
            "install-b.log",
            "other.json",
            ".oreoreime-install.x",
        ] {
            folder.write(name, "");
        }
        folder.write("install-recovery/result.json", "");
        let names = |prefix, suffix| -> Vec<String> {
            named(folder.root(), prefix, suffix)
                .unwrap()
                .iter()
                .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(
            names("install-", ".json"),
            ["install-.json", "install-a.json"]
        );
        assert_eq!(names(STAGES, ""), [".oreoreime-install.x"]);
        assert!(named(&folder.path("none"), STAGES, "").unwrap().is_empty());
    }

    #[test]
    fn the_failed_bundle_has_to_be_the_staged_one() {
        let folder = Folder::new();
        fs::create_dir(folder.path("1.failed")).unwrap();
        let (device, inode) = identity(&folder.path("1.failed")).unwrap();
        let backup = folder.path("1.backup");
        let state =
            |identity| json!({"backup": backup.to_str().unwrap(), "new_identity": identity});
        assert!(failed_bundle_is_the_new_staged_inode(&state(json!([
            device, inode
        ]))));
        assert!(!failed_bundle_is_the_new_staged_inode(&state(json!([
            device,
            inode + 1
        ]))));
        assert!(!failed_bundle_is_the_new_staged_inode(
            &json!({"new_identity": [device, inode]})
        ));
        let missing = json!({"backup": folder.path("2.backup").to_str().unwrap(), "new_identity": [device, inode]});
        assert!(!failed_bundle_is_the_new_staged_inode(&missing));
    }

    #[test]
    fn the_recovery_report_passes_only_when_every_check_does() {
        let mut checks = Map::new();
        checks.insert("b".into(), true.into());
        checks.insert("a".into(), true.into());
        let report = recovery_report(checks.clone(), "5");
        assert_eq!(
            json::indented(&report, 2),
            "{\n  \"passed\": true,\n  \"checks\": {\n    \"b\": true,\n    \"a\": true\n  },\n  \"previous_version\": \"5\"\n}\n"
        );
        checks.insert("c".into(), false.into());
        assert_eq!(recovery_report(checks, "5")["passed"], false);
    }

    #[test]
    fn answers_are_judged() {
        let items = [
            json!({"id": "A", "reading": "か", "surface": "下"}),
            json!({"id": "B", "reading": "き", "surface": "木"}),
        ];
        let judged = |output: &str, limit| -> Vec<bool> {
            judge(&items, output, limit)
                .unwrap()
                .iter()
                .map(|row| row["passed"] == true)
                .collect()
        };
        let good = "noise\nOREOREIME:{\"surfaces\": [\"下\", \"化\"]}\nOREOREIME:{\"surfaces\": [\"木\"]}\n";
        assert_eq!(judged(good, 100), [true, true]);
        assert_eq!(
            judge(&items, good, 1).unwrap()[0],
            json!({"id": "A", "passed": false})
        );
        let wrong =
            "OREOREIME:{\"surfaces\": [\"下\", \"下\"]}\nOREOREIME:{\"surfaces\": [\"気\"]}\n";
        assert_eq!(judged(wrong, 100), [false, false]);
        let odd =
            "OREOREIME:{\"surfaces\": [\"下\", \"\"]}\nOREOREIME:{\"surfaces\": [\"木\", 1]}\n";
        assert_eq!(judged(odd, 100), [false, false]);
        let empty = "OREOREIME:{\"surfaces\": []}\nOREOREIME:{\"surfaces\": [\"木\"]}\n";
        assert_eq!(judged(empty, 100), [false, true]);
        assert!(judge(&items, "OREOREIME:{\"surfaces\": [\"下\"]}\n", 100).is_err());
        assert!(judge(&items, "OREOREIME:{}\nOREOREIME:{}\n", 100).is_err());
        assert!(judge(&items, "OREOREIME:no\nOREOREIME:{}\n", 100).is_err());
    }

    #[test]
    fn the_engine_report_passes_only_with_every_case_and_an_unchanged_bundle() {
        let mut checks = Map::new();
        checks.insert(
            "conversion".into(),
            json!({"passed": 2, "total": 2, "cases": []}),
        );
        let report = engine_report("9".into(), true, checks.clone());
        assert_eq!(
            json::one_line(&report),
            "{\"installedBuild\": \"9\", \"bundle_unchanged\": true, \"strict_signature_after_runtime\": true, \"checks\": {\"conversion\": {\"passed\": 2, \"total\": 2, \"cases\": []}}, \"passed\": true}\n"
        );
        assert_eq!(
            engine_report("9".into(), false, checks.clone())["passed"],
            false
        );
        checks.insert(
            "symbol".into(),
            json!({"passed": 1, "total": 2, "cases": []}),
        );
        assert_eq!(engine_report("9".into(), true, checks)["passed"], false);
    }
}
