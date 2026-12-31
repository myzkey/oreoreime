//! Fetches the public sources that Data/sources.lock.json pins, and builds the
//! dictionary of the engine from them.
use crate::failure::{Failure, Result};
use crate::options::Options;
use crate::{files, json, word_frequency};
use serde_json::Value;
use std::path::Path;
use std::process::Command;

const DICTIONARY: &str = "build/data/engine/dictionary";

pub fn run(root: &Path, arguments: &[String]) -> Result<()> {
    let options = Options::parse(arguments, &[], &["--wikipedia", "--download-only"], 0)?;
    let sources = json::read(&root.join("Data/sources.lock.json"))?;
    let directory = root.join("build/data/raw");
    files::create_directory(&directory)?;
    let mut wanted = vec!["frequency", "dictionary"];
    if options.has("--wikipedia") {
        wanted.push("text");
    }
    for name in wanted {
        fetch(&sources[name], &directory, download)?;
    }
    if options.has("--download-only") {
        return Ok(());
    }
    let output = root.join(DICTIONARY);
    if output.exists() {
        return Err("Dictionary already exists; move it aside before rebuilding".into());
    }
    build(root, &output)?;
    word_frequency::run(root, &[])
}

#[cfg(any(target_os = "macos", windows))]
fn build(root: &Path, output: &Path) -> Result<()> {
    crate::prepare_dictionary::make(root, output, None)
}

/// SQLite comes with macOS and Windows only.
#[cfg(not(any(target_os = "macos", windows)))]
fn build(_: &Path, _: &Path) -> Result<()> {
    Err("The dictionary is built on macOS and Windows only".into())
}

/// Only what has the recorded size and hash gets its name, and what has the name
/// is checked again.
fn fetch(
    source: &Value,
    directory: &Path,
    download: impl Fn(&str, &Path) -> Result<()>,
) -> Result<()> {
    let name = json::text(source, "file")?;
    if name.contains(['/', '\\']) || name.starts_with('.') {
        return Err(format!("Not the name of a file: {name}").into());
    }
    let check = |path: &Path| -> Result<()> {
        let size = std::fs::metadata(path)?.len();
        if source["bytes"].as_u64() == Some(size)
            && files::sha256(path)? == json::text(source, "sha256")?
        {
            return Ok(());
        }
        Err(Failure::from(format!("{name}: not what is recorded")))
    };
    let destination = directory.join(name);
    if destination.exists() {
        return check(&destination);
    }
    let part = directory.join(format!("{name}.part"));
    println!("Downloading {}", json::text(source, "id")?);
    download(json::text(source, "url")?, &part)?;
    if let Err(failure) = check(&part) {
        std::fs::remove_file(&part)?;
        return Err(failure);
    }
    Ok(std::fs::rename(&part, &destination)?)
}

fn download(url: &str, to: &Path) -> Result<()> {
    let mut command = Command::new("curl");
    command.args(["--disable", "--fail", "--location", "--globoff"]);
    command.args(["--proto", "=https", "--output"]).arg(to);
    files::succeed(command.args(["--url", url]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    use serde_json::json;

    fn source() -> Value {
        json!({"id": "a", "file": "a.zip", "url": "https://example.org/a.zip", "bytes": 3,
            "sha256": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"})
    }

    #[test]
    fn only_what_is_recorded_is_kept() {
        let folder = Folder::new();
        let gives = |text: &'static str| {
            move |url: &str, to: &Path| {
                assert_eq!(url, "https://example.org/a.zip");
                files::write(to, text)
            }
        };
        for wrong in ["abd", "abcd", ""] {
            assert!(fetch(&source(), folder.root(), gives(wrong)).is_err());
            assert!(files::below(folder.root()).unwrap().is_empty());
        }
        fetch(&source(), folder.root(), gives("abc")).unwrap();
        assert_eq!(folder.read("a.zip"), "abc");
        // It is not fetched again, but looked at.
        let never = |_: &str, _: &Path| -> Result<()> { panic!("a download") };
        fetch(&source(), folder.root(), never).unwrap();
        folder.write("a.zip", "abd");
        assert!(fetch(&source(), folder.root(), never).is_err());
        let mut elsewhere = source();
        elsewhere["file"] = json!("../a.zip");
        assert!(fetch(&elsewhere, folder.root(), never).is_err());
    }

    #[test]
    fn only_https_is_asked() {
        let folder = Folder::new();
        let file = folder.path("a");
        folder.write("b", "b");
        assert!(download("http://127.0.0.1/a", &file).is_err());
        assert!(download(&format!("file://{}", folder.path("b").display()), &file).is_err());
        assert!(!file.exists());
    }
}
