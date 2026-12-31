//! Tests signing and configuration of updates with the tools of Sparkle, and keys
//! that are made for the test and thrown away.
use crate::failure::{Failure, Result};
use crate::files::{self, Temporary};
use crate::options::Options;
use crate::{json, plist, updates};
use serde_json::{json, Value};
use std::path::Path;
use std::process::{Command, Output};

const FEED: &str = "https://example.org/appcast.xml";
const APPCAST: &str = "<rss version=\"2.0\" xmlns:sparkle=\"http://www.andymatuschak.org/xml-namespaces/sparkle\"><channel><title>Fixture</title><sparkle:bundleIdentifier>io.github.myzkey.inputmethod.oreoreime</sparkle:bundleIdentifier></channel></rss>";
const INFO: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>io.github.myzkey.inputmethod.oreoreime</string></dict></plist>";
/// 32 bytes of 1: a key, but not that of the test.
const OTHER_KEY: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";

pub fn run(root: &Path, arguments: &[String]) -> Result<()> {
    Options::parse(arguments, &[], &[], 0)?;
    let results = checks(root)?;
    let report: Vec<Value> = results
        .iter()
        .map(|(id, passed)| json!({"id": id, "passed": passed}))
        .collect();
    let output = root.join("build/qa/updates");
    files::create_directory(&output)?;
    files::write(
        &output.join("packaging-tests.json"),
        json::indented(&report.into(), 2),
    )?;
    for (id, passed) in &results {
        println!("{} {id}", if *passed { "PASS" } else { "FAIL" });
    }
    if results.iter().all(|(_, passed)| *passed) {
        Ok(())
    } else {
        Err(Failure::reported())
    }
}

fn checks(root: &Path) -> Result<Vec<(&'static str, bool)>> {
    let mut results = Vec::new();
    let mut check = |id, passed| results.push((id, passed));
    let folder = Temporary::new()?;
    let work = folder.root();
    let keys = work.join("keys");
    let (secret, public) = (keys.join("ed25519.private"), keys.join("ed25519.public"));
    let swift = |script: &str| {
        let mut command = Command::new("swift");
        command.arg(root.join("Scripts").join(script));
        command
    };

    let made = done(swift("create-update-key.swift").arg(&keys))?;
    let key = files::read(&public)?.trim().to_string();
    check(
        "UPKG01",
        made && is_private(&secret)? && updates::is_32_bytes(&key),
    );
    let original = files::read_bytes(&secret)?;
    let again = done(swift("create-update-key.swift").arg(&keys))?;
    check("UPKG02", again && files::read_bytes(&secret)? == original);

    let contents = work.join("Fixture.app/Contents");
    files::create_directory(&contents)?;
    let info = contents.join("Info.plist");
    files::write(&info, INFO)?;
    let configure = |feed: &str, key: &Path| {
        done(
            Command::new(std::env::current_exe()?)
                .arg("configure-update-bundle")
                .arg(work.join("Fixture.app"))
                .env("UPDATE_FEED_URL", feed)
                .env("UPDATE_PUBLIC_KEY_FILE", key),
        )
    };
    let configured = configure(FEED, &public)?;
    let found = plist::read(&info)?;
    let signed = [
        "SURequireSignedFeed",
        "SURequireFeedBundleIdentifier",
        "SUVerifyUpdateBeforeExtraction",
    ];
    check(
        "UPKG03",
        configured
            && found["SUPublicEDKey"] == key.as_str()
            && signed.iter().all(|name| found[name] == true),
    );
    check(
        "UPKG04",
        !configure("http://example.org/appcast.xml", &public)?,
    );
    check("UPKG05", !configure(FEED, &secret)?);

    let archive = work.join("fixture.zip");
    files::succeed(
        Command::new("/usr/bin/zip")
            .current_dir(work)
            .args(["-q", "-r"])
            .arg(&archive)
            .arg("Fixture.app"),
    )?;
    let sign = |arguments: &[&str]| {
        let tool = root.join(".build/artifacts/sparkle/Sparkle/bin/sign_update");
        let mut command = Command::new(tool);
        command.args(arguments).arg("--ed-key-file").arg(&secret);
        command
    };
    let signature = output(sign(&["-p"]).arg(&archive))?;
    let text = String::from_utf8_lossy(&signature.stdout)
        .trim()
        .to_string();
    let verified = done(sign(&["--verify"]).arg(&archive).arg(&text))?;
    check("UPKG06", signature.status.success() && verified);
    let damaged = work.join("damaged.zip");
    let mut bytes = files::read_bytes(&archive)?;
    bytes.extend(b"changed");
    files::write(&damaged, bytes)?;
    check(
        "UPKG07",
        !done(sign(&["--verify"]).arg(&damaged).arg(&text))?,
    );

    let feed = work.join("appcast.xml");
    files::write(&feed, APPCAST)?;
    let signed = done(sign(&[]).arg(&feed))?;
    check("UPKG08", signed && done(sign(&["--verify"]).arg(&feed))?);
    let changed = files::read(&feed)?.replace("Fixture", "Changed");
    files::write(&feed, changed)?;
    check("UPKG09", !done(sign(&["--verify"]).arg(&feed))?);
    let mut other = swift("verify-update-key.swift");
    check("UPKG10", !done(other.arg(&secret).arg(OTHER_KEY))?);
    Ok(results)
}

/// Without what it prints: a refusal is expected of half of them.
fn output(command: &mut Command) -> Result<Output> {
    let name = command.get_program().to_string_lossy().into_owned();
    command
        .output()
        .map_err(|error| format!("{name}: {error}").into())
}

fn done(command: &mut Command) -> Result<bool> {
    Ok(output(command)?.status.success())
}

#[cfg(unix)]
fn is_private(path: &Path) -> Result<bool> {
    use std::os::unix::fs::MetadataExt;
    Ok(std::fs::metadata(path)?.mode() & 0o077 == 0)
}

#[cfg(not(unix))]
fn is_private(_: &Path) -> Result<bool> {
    Err("Updates are only for macOS".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_other_key_is_a_key() {
        assert!(updates::is_32_bytes(OTHER_KEY));
    }
}
