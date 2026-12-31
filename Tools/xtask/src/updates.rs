//! Public update configuration in a build. No private key is read.
use crate::failure::{Failure, Result};
use crate::options::Options;
use crate::{files, json};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn run(root: &Path, arguments: &[String]) -> Result<()> {
    let options = Options::parse(arguments, &[], &[], 1)?;
    let file = root.join("Configuration/Updates.local.json");
    let config = if file.exists() {
        json::read(&file)?
    } else {
        json!({})
    };
    // An empty variable turns off what the file sets.
    let setting = |variable: &str, field: &str| match std::env::var(variable) {
        Ok(value) => Ok(value),
        Err(std::env::VarError::NotPresent) if config.get(field).is_none() => Ok(String::new()),
        Err(std::env::VarError::NotPresent) => json::text(&config, field).map(str::to_string),
        Err(error) => Err(Failure::from(format!("{variable}: {error}"))),
    };
    let feed = setting("UPDATE_FEED_URL", "feedURL")?;
    let key = public_key(&setting("UPDATE_PUBLIC_KEY_FILE", "publicKeyFile")?)?;
    let update = update(&feed, &key)?;
    let info = Path::new(&options.rest[0]).join("Contents/Info.plist");
    write(&info, &with_update(read(&info)?, update)?)?;
    println!(
        "Update configuration: {}",
        if update.is_some() {
            "enabled"
        } else {
            "unconfigured; updater stays offline"
        }
    );
    Ok(())
}

/// What the file of a public key holds, or nothing without one.
fn public_key(file: &str) -> Result<String> {
    if file.is_empty() {
        return Ok(String::new());
    }
    let path = match (file.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(file),
    };
    // Neither by name nor behind a link.
    let real = path.canonicalize().unwrap_or_else(|_| path.clone());
    if [&path, &real]
        .iter()
        .any(|p| p.extension().is_some_and(|e| e == "private"))
    {
        return Err("Only a public key file may be embedded".into());
    }
    Ok(files::read(&path)?.trim().to_string())
}

/// The feed and key to embed; both or none.
fn update<'a>(feed: &'a str, key: &'a str) -> Result<Option<(&'a str, &'a str)>> {
    if feed.is_empty() && key.is_empty() {
        return Ok(None);
    }
    if !is_https(feed) {
        return Err("HTTPS update feed URL required".into());
    }
    if !is_32_bytes(key) {
        return Err("32-byte public key required".into());
    }
    Ok(Some((feed, key)))
}

/// An address with a host, and without credentials or a fragment.
fn is_https(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let host = rest.split(['/', '?']).next().unwrap_or_default();
    let odd = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '\\' | '#');
    scheme.eq_ignore_ascii_case("https")
        && !url.contains(odd)
        && !host.contains('@')
        && !host.is_empty()
        && !host.starts_with(':')
}

/// 32 bytes in Base64 are always 43 characters and one `=`.
fn is_32_bytes(key: &str) -> bool {
    key.len() == 44
        && key.strip_suffix('=').is_some_and(|key| {
            key.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
        })
}

fn with_update(mut info: Value, update: Option<(&str, &str)>) -> Result<Value> {
    let fields = info
        .as_object_mut()
        .ok_or("Info.plist is not a dictionary")?;
    for (name, value) in [
        ("OreoreIMEUpdatesEnabled", json!(update.is_some())),
        ("SUEnableAutomaticChecks", json!(true)),
        ("SUAutomaticallyUpdate", json!(true)),
        ("SUEnableSystemProfiling", json!(false)),
        ("SUShowReleaseNotes", json!(false)),
        ("SUVerifyUpdateBeforeExtraction", json!(true)),
        ("SURequireSignedFeed", json!(true)),
        ("SURequireFeedBundleIdentifier", json!(true)),
        ("SUScheduledCheckInterval", json!(86400)),
    ] {
        fields.insert(name.into(), value);
    }
    fields.remove("SUFeedURL");
    fields.remove("SUPublicEDKey");
    if let Some((feed, key)) = update {
        fields.insert("SUFeedURL".into(), json!(feed));
        fields.insert("SUPublicEDKey".into(), json!(key));
    }
    Ok(info)
}

fn read(info: &Path) -> Result<Value> {
    let text = files::output(
        Command::new("plutil")
            .args(["-convert", "json", "-o", "-", "--"])
            .arg(info),
    )?;
    Ok(serde_json::from_str(&text)?)
}

fn write(info: &Path, value: &Value) -> Result<()> {
    let mut running = Command::new("plutil")
        .args(["-convert", "xml1", "-o"])
        .arg(info)
        .args(["--", "-"])
        .stdin(Stdio::piped())
        .spawn()?;
    if let Some(mut input) = running.stdin.take() {
        input.write_all(value.to_string().as_bytes())?;
    }
    if running.wait()?.success() {
        Ok(())
    } else {
        Err(format!("{}: could not be written", info.display()).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    const FEED: &str = "https://example.org/appcast.xml";

    fn key() -> String {
        "AQ".repeat(21) + "A="
    }

    #[test]
    fn a_feed_and_a_key_belong_together() {
        assert_eq!(update("", "").unwrap(), None);
        assert!(update(FEED, &key()).unwrap().is_some());
        assert!(update(FEED, "").is_err());
        assert!(update("", &key()).is_err());
    }

    #[test]
    fn only_https_without_credentials_or_a_fragment() {
        for good in [
            FEED,
            "https://example.org",
            "HTTPS://example.org:8443/a?b=c",
            "https://[::1]/a",
        ] {
            assert!(update(good, &key()).is_ok(), "{good}");
        }
        for wrong in [
            "http://example.org/a",
            "example.org/a",
            "https:example.org",
            "https://",
            "https:///a",
            "https://:443/a",
            "https://user@example.org/a",
            "https://user:word@example.org/a",
            "https://example.org/a#b",
            "https://example.org/a#",
            "https://example.org/a b",
            "https://example.org/\na",
            "https://example.org\\@other.org/",
            "file:///a",
            " https://example.org",
        ] {
            assert!(update(wrong, &key()).is_err(), "{wrong}");
        }
    }

    #[test]
    fn only_a_key_of_32_bytes() {
        let key = key();
        for wrong in [
            &key[1..],
            &key[..43],
            &key.replace('=', "A"),
            &key.replacen('A', "-", 1),
            &key.replacen('A', "\n", 1),
            &(key.clone() + "AAAA"),
            "AA==",
        ] {
            assert!(update(FEED, wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_private_key_is_never_read() {
        let folder = Folder::new();
        folder.write("ed25519.public", key() + "\n");
        folder.write("ed25519.private", key());
        let read = |name: &str| public_key(folder.path(name).to_str().unwrap());
        assert_eq!(read("ed25519.public").unwrap(), key());
        assert_eq!(public_key("").unwrap(), "");
        assert!(read("ed25519.private").is_err());
        assert!(read("none.public").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(folder.path("ed25519.private"), folder.path("link.public"))
                .unwrap();
            assert!(read("link.public").is_err());
        }
    }

    #[test]
    fn updates_have_to_be_signed_whether_configured_or_not() {
        let info = json!({"CFBundleName": "a", "SUFeedURL": "http://old", "SUPublicEDKey": "old", "SURequireSignedFeed": false});
        for update in [None, Some((FEED, "key"))] {
            let found = with_update(info.clone(), update).unwrap();
            for name in [
                "SURequireSignedFeed",
                "SURequireFeedBundleIdentifier",
                "SUVerifyUpdateBeforeExtraction",
            ] {
                assert_eq!(found[name], true, "{name}");
            }
            assert_eq!(found["CFBundleName"], "a");
            assert_eq!(found["OreoreIMEUpdatesEnabled"], update.is_some());
            assert_eq!(
                found.get("SUFeedURL").and_then(Value::as_str),
                update.map(|u| u.0)
            );
            assert_eq!(
                found.get("SUPublicEDKey").and_then(Value::as_str),
                update.map(|u| u.1)
            );
        }
        assert!(with_update(json!([]), None).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_property_list_keeps_its_values() {
        let folder = Folder::new();
        folder.write("Info.plist", "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>b</key><string>か &amp; &lt;</string><key>a</key><array><true/><integer>1</integer></array></dict></plist>");
        let path = folder.path("Info.plist");
        let value = read(&path).unwrap();
        assert_eq!(value, json!({"a": [true, 1], "b": "か & <"}));
        write(&path, &value).unwrap();
        assert_eq!(read(&path).unwrap(), value);
        assert!(folder.read("Info.plist").contains("<true/>"));
        assert!(read(&folder.path("none.plist")).is_err());
    }
}
