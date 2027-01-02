//! The engine as a library for other systems, and whether it converts the same
//! way on each of them.
use crate::failure::{Failure, Result};
use crate::options::Options;
use crate::{files, json, test_dictionary};
use serde_json::{json, Value};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const TARGETS: [(&str, &[&str]); 4] = [
    ("macos", &["aarch64-apple-darwin", "x86_64-apple-darwin"]),
    ("ios", &["aarch64-apple-ios"]),
    (
        "ios-simulator",
        &["aarch64-apple-ios-sim", "x86_64-apple-ios"],
    ),
    ("windows", &["x86_64-pc-windows-msvc"]),
];
const CRATE: &str = "Packages/CorpusIME";
/// Where the workspace of the engine builds: Packages/Cargo.toml.
const BUILT: &str = "Packages/target";
const OUTPUT: &str = "build/portable";
const EXPECTED: &str = "Tests/Fixtures/portable-candidates.json";
const READINGS: [&str; 24] = [
    "きょう",
    "きょうは",
    "きょうはあめ",
    "きょうはあめです",
    "かんじ",
    "キョウ",
    "ほし",
    "が",
    "か\u{3099}",
    "き",
    "あ",
    "めあめ",
    "。",
    "「",
    "かっこ",
    "ねこ",
    "わらい",
    "ABC",
    "abcあめ",
    "123",
    "きょうは2",
    "ん",
    "きょうはあめですきょうはあめです",
    "🙂",
];
const MODULE: &str = "module COreoreIMECore {\n    header \"oreoreime_core.h\"\n    link \"sqlite3\"\n    export *\n}\n";

/// Builds into build/portable. The targets have to be installed with rustup.
pub fn build_library(root: &Path, arguments: &[String]) -> Result<()> {
    let options = Options::parse(arguments, &[], &[], 1)?;
    let output = root.join(OUTPUT);
    if options.rest[0] != "xcframework" {
        return build(root, &options.rest[0]).map(|_| ());
    }
    let headers = output.join("headers");
    files::create_directory(&headers)?;
    let header = "oreoreime_core.h";
    files::copy(
        &root.join(CRATE).join("include").join(header),
        &headers.join(header),
    )?;
    files::write(&headers.join("module.modulemap"), MODULE)?;
    let mut command = Command::new("xcodebuild");
    command.arg("-create-xcframework");
    for system in ["macos", "ios", "ios-simulator"] {
        command.arg("-library").arg(build(root, system)?);
        command.arg("-headers").arg(&headers);
    }
    let framework = output.join("OreoreIMECore.xcframework");
    if framework.exists() {
        std::fs::remove_dir_all(&framework)?;
    }
    files::succeed(command.arg("-output").arg(&framework))
}

/// The library for a system, with every one of its processors that is installed.
fn build(root: &Path, system: &str) -> Result<PathBuf> {
    let installed = files::output(Command::new("rustup").args(["target", "list", "--installed"]))?;
    let targets = targets(system, &installed)?;
    let name = if system == "windows" {
        "oreoreime_core.lib"
    } else {
        "liboreoreime_core.a"
    };
    let package = root.join(CRATE);
    let mut found = Vec::new();
    for target in targets {
        files::succeed(
            Command::new("cargo")
                .args(["rustc", "--lib", "--crate-type", "staticlib"])
                .args(["--release", "--locked", "--target", target])
                .arg("--manifest-path")
                .arg(package.join("Cargo.toml"))
                .env("MACOSX_DEPLOYMENT_TARGET", "15.0")
                .env("IPHONEOS_DEPLOYMENT_TARGET", "18.0"),
        )?;
        found.push(root.join(BUILT).join(target).join("release").join(name));
    }
    // A directory of its own: beside a dynamic library the linker would take that.
    let directory = root.join(OUTPUT).join(system);
    files::create_directory(&directory)?;
    let library = directory.join(name);
    if let [one] = &found[..] {
        files::copy(one, &library)?;
    } else {
        let mut lipo = Command::new("lipo");
        lipo.arg("-create").args(&found);
        files::succeed(lipo.arg("-output").arg(&library))?;
    }
    println!("{}", library.display());
    Ok(library)
}

fn targets(system: &str, installed: &str) -> Result<Vec<&'static str>> {
    let known = TARGETS
        .iter()
        .find(|(name, _)| *name == system)
        .ok_or_else(|| Failure::usage(format!("Unknown system: {system}")))?
        .1;
    let installed: Vec<&str> = installed.split_whitespace().collect();
    let found: Vec<&str> = known
        .iter()
        .copied()
        .filter(|target| installed.contains(target))
        .collect();
    if found.is_empty() {
        return Err(format!("Install a target first: rustup target add {}", known[0]).into());
    }
    Ok(found)
}

/// Compares the command line, and a host that has the engine in its own process,
/// with the recorded candidates. The dictionary is written anew each time.
pub fn test(root: &Path, arguments: &[String]) -> Result<()> {
    let count = arguments.iter().filter(|a| !a.starts_with('-')).count();
    let options = Options::parse(arguments, &[], &["--record"], count.min(1))?;
    let system = options.rest.first().map_or("macos", String::as_str);
    if !["macos", "ios-simulator", "windows"].contains(&system) {
        return Err(Failure::usage(format!("Not tested on: {system}")));
    }
    let manifest = root.join(CRATE).join("Cargo.toml");
    files::succeed(
        Command::new("cargo")
            .args(["build", "--release", "--locked", "--manifest-path"])
            .arg(&manifest),
    )?;
    let program = program(
        &root.join(BUILT).join("release"),
        "oreoreime-corpus",
        system,
    );
    let folder = files::Temporary::new()?;
    let dictionary = folder.root().join("dictionary");
    test_dictionary::make(&dictionary)?;
    let expected = root.join(EXPECTED);
    let found = command_line(&program, &dictionary, folder.root())?;
    if options.has("--record") {
        files::write(&expected, json::indented(&found, 1))?;
    }
    if found != json::read(&expected)? {
        return Err("The command line found other candidates than recorded".into());
    }
    println!("Command line: {} readings as recorded", READINGS.len());
    build(root, system)?;
    let host = host(root, system)?;
    let run = |command: &mut Command, seconds: u64| {
        command.arg(&dictionary).arg(&expected);
        command.args(settings(&dictionary)?);
        finish(command, seconds)
    };
    if system != "ios-simulator" {
        return run(&mut Command::new(host), 120);
    }
    let (device, started) = simulator()?;
    let mut spawn = Command::new("xcrun");
    spawn.args(["simctl", "spawn", &device]).arg(host);
    let tested = run(&mut spawn, 180);
    if started {
        let mut shutdown = Command::new("xcrun");
        let ended = finish(shutdown.args(["simctl", "shutdown", &device]), 120);
        return tested.and(ended);
    }
    tested
}

fn program(directory: &Path, name: &str, system: &str) -> PathBuf {
    let end = if system == "windows" { ".exe" } else { "" };
    directory.join(format!("{name}{end}"))
}

fn finish(command: &mut Command, seconds: u64) -> Result<()> {
    let name = command.get_program().to_string_lossy().into_owned();
    let status = files::within(Duration::from_secs(seconds), command)?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{name} failed: {status}").into())
    }
}

fn settings(dictionary: &Path) -> Result<Vec<String>> {
    Ok(vec![
        "--context-model".into(),
        files::path_text(&dictionary.join("context.bin"))?,
        "--word-model".into(),
        files::path_text(&dictionary.join("words.bin"))?,
        "--weights".into(),
        "[1,1,0.5,0.5,0.5,0,0,0,0]".into(),
    ])
}

fn command_line(program: &Path, dictionary: &Path, folder: &Path) -> Result<Value> {
    let requests: String = READINGS
        .iter()
        .map(|reading| json!({"reading": reading, "limit": 100, "final": true}).to_string() + "\n")
        .collect();
    let (input, output) = (folder.join("requests"), folder.join("answers"));
    files::write(&input, requests)?;
    let mut command = Command::new(program);
    command.arg("--dictionary").arg(dictionary);
    command.args(settings(dictionary)?);
    command.stdin(File::open(&input)?);
    command.stdout(File::create(&output)?);
    finish(&mut command, 60)?;
    answers(&files::read(&output)?)
}

fn answers(output: &str) -> Result<Value> {
    let lines: Vec<&str> = output.lines().collect();
    if lines.len() != READINGS.len() {
        return Err("The command line did not answer every request".into());
    }
    let mut rows = Vec::new();
    for (reading, line) in READINGS.iter().zip(lines) {
        let row: Value = serde_json::from_str(line.strip_prefix("OREOREIME:").unwrap_or(line))?;
        // Like the session, which has no use for a single phrase.
        let phrases: Vec<Vec<&Value>> = json::list(&row, "phrases")?
            .iter()
            .map(|found| match found.as_array() {
                Some(found) if found.len() > 1 => found.iter().map(|pair| &pair[1]).collect(),
                _ => Vec::new(),
            })
            .collect();
        let candidates = json::list(&row, "surfaces")?;
        rows.push(json!({"reading": reading, "candidates": candidates, "phrases": phrases}));
    }
    Ok(rows.into())
}

fn host(root: &Path, system: &str) -> Result<PathBuf> {
    let output = root.join(OUTPUT);
    let library = files::path_text(&output.join(system))?;
    let mut arguments: Vec<String> = ["build", "-c", "release", "--package-path"]
        .map(String::from)
        .into();
    arguments.push(files::path_text(&root.join("Packages/IMECore"))?);
    arguments.push("--scratch-path".into());
    arguments.push(files::path_text(&output.join(format!("swift-{system}")))?);
    arguments.extend(["--product", "portable-host", "-Xlinker"].map(String::from));
    arguments.push(if system == "windows" {
        format!("/LIBPATH:{library}")
    } else {
        format!("-L{library}")
    });
    if system == "ios-simulator" {
        let mut xcrun = Command::new("xcrun");
        xcrun.args(["--sdk", "iphonesimulator", "--show-sdk-path"]);
        let processor = match std::env::consts::ARCH {
            "aarch64" => "arm64",
            other => other,
        };
        arguments.push("--triple".into());
        arguments.push(format!("{processor}-apple-ios18.0-simulator"));
        arguments.push("--sdk".into());
        arguments.push(files::output(&mut xcrun)?.trim().into());
    }
    files::succeed(Command::new("swift").args(&arguments))?;
    arguments.push("--show-bin-path".into());
    let shown = files::output(Command::new("swift").args(&arguments))?;
    let directory = shown.trim().lines().last();
    let directory = directory.ok_or("swift did not say where the host is")?;
    Ok(program(Path::new(directory), "portable-host", system))
}

/// An iPhone that is running, started if none is; and whether it was.
fn simulator() -> Result<(String, bool)> {
    let devices = |state: &str| -> Result<Vec<String>> {
        let mut command = Command::new("xcrun");
        command.args(["simctl", "list", "devices", state, "-j"]);
        phones(&serde_json::from_str(&files::output(&mut command)?)?)
    };
    if let Some(booted) = devices("booted")?.into_iter().next() {
        return Ok((booted, false));
    }
    let device = devices("available")?
        .pop()
        .ok_or("No iPhone simulator is installed")?;
    let mut boot = Command::new("xcrun");
    finish(boot.args(["simctl", "bootstatus", &device, "-b"]), 600)?;
    Ok((device, true))
}

fn phones(list: &Value) -> Result<Vec<String>> {
    let mut found = Vec::new();
    for (runtime, devices) in json::object(&list["devices"])? {
        for device in devices.as_array().into_iter().flatten() {
            if runtime.contains(".iOS-")
                && device["isAvailable"] != false
                && json::text(device, "name")?.contains("iPhone")
            {
                found.push(json::text(device, "udid")?.into());
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_installed_targets_are_built() {
        let installed = "aarch64-apple-darwin\nx86_64-apple-ios\naarch64-apple-ios-sim\n";
        assert_eq!(
            targets("macos", installed).unwrap(),
            ["aarch64-apple-darwin"]
        );
        assert_eq!(
            targets("ios-simulator", installed).unwrap(),
            ["aarch64-apple-ios-sim", "x86_64-apple-ios"]
        );
        let error = targets("ios", installed).unwrap_err();
        assert!(error
            .message
            .ends_with("rustup target add aarch64-apple-ios"));
        assert_eq!(targets("linux", installed).unwrap_err().code, 2);
    }

    #[test]
    fn every_reading_needs_an_answer() {
        let line = "OREOREIME:{\"surfaces\": [\"a\", \"b\", \"c\"], \"phrases\": [[[1, \"x\"], [1, \"y\"]], [[2, \"z\"]], null]}\n";
        let found = answers(&line.repeat(READINGS.len())).unwrap();
        assert_eq!(
            found[0],
            json!({"reading": "きょう", "candidates": ["a", "b", "c"], "phrases": [["x", "y"], [], []]})
        );
        assert!(answers(&line.repeat(READINGS.len() - 1)).is_err());
        assert!(answers(&"OREOREIME:{}\n".repeat(READINGS.len())).is_err());
    }

    #[test]
    fn only_phones_that_can_run_are_used() {
        let list = json!({"devices": {
            "com.apple.CoreSimulator.SimRuntime.iOS-18-0": [
                {"name": "iPad", "udid": "1"}, {"name": "iPhone 16", "udid": "2", "isAvailable": true},
                {"name": "iPhone 17", "udid": "3", "isAvailable": false}, {"name": "iPhone 15", "udid": "4"}],
            "com.apple.CoreSimulator.SimRuntime.watchOS-11-0": [{"name": "iPhone", "udid": "5"}],
        }});
        assert_eq!(phones(&list).unwrap(), ["2", "4"]);
        assert!(phones(&json!({})).is_err());
    }

    #[test]
    fn wrong_arguments_build_nothing() {
        for wrong in [&["linux"][..], &["macos", "windows"], &["--other"]] {
            let arguments = crate::testing::arguments(wrong);
            let error = test(Path::new("/none"), &arguments).unwrap_err();
            assert_eq!(error.code, 2, "{wrong:?}");
        }
    }
}
