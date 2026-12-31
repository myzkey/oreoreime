//! Compares the input modes that macOS saved for OreoreIME with the installed app.
//!
//! Text Input Sources reports a source as enabled even when the saved entry still
//! names a mode that only a previous version declared. Such an entry is missing
//! from the input menu, so the saved names have to be checked separately.
use crate::failure::{Failure, Result};
use crate::options::Options;
use crate::{files, json, plist};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

const DOMAIN: &str = "com.apple.inputsources";
const KEY: &str = "AppleEnabledThirdPartyInputSources";

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Current,
    Stale,
    Missing,
}

pub fn run(arguments: &[String]) -> Result<()> {
    let app = Options::parse(arguments, &[], &[], 1)?.rest.remove(0);
    let info = plist::read(&Path::new(&app).join("Contents/Info.plist"))?;
    let mut found = state(&info, &saved()?)?;
    // Enabling a source is saved asynchronously.
    for _ in 0..5 {
        if found != State::Missing {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
        found = state(&info, &saved()?)?;
    }
    match found {
        State::Current => {
            println!("入力ソースの登録名は、インストールした版と一致しています。");
            Ok(())
        }
        State::Stale => Err(Failure::new(3, "以前の版の登録が残っているため、入力メニューに表示されないことがあります。\n再起動してから、「システム設定 → キーボード → 入力ソース → 編集」で OreoreIME を削除し、もう一度追加してください。")),
        State::Missing => Err(Failure::new(4, "入力ソースにまだ追加されていません。\n「システム設定 → キーボード → 入力ソース → 編集」の「＋」から OreoreIME を追加してください。")),
    }
}

/// The entries of input sources that do not come from Apple.
fn saved() -> Result<Value> {
    // `defaults` asks the preferences daemon, so unsaved changes are included.
    let text = files::output(Command::new("/usr/bin/defaults").args(["export", DOMAIN, "-"]))?;
    entries(&text)
}

fn entries(preferences: &str) -> Result<Value> {
    if !preferences.contains(&format!("<key>{KEY}</key>")) {
        plist::check(preferences)?;
        return Ok(json!([]));
    }
    plist::value(preferences, KEY)
}

fn state(info: &Value, saved: &Value) -> Result<State> {
    let bundle = json::text(info, "CFBundleIdentifier")?;
    let expected = json::object(&info["ComponentInputModeDict"]["tsInputModeListKey"])?;
    let expected: BTreeSet<&str> = expected.keys().map(String::as_str).collect();
    let modes: BTreeSet<&str> = saved
        .as_array()
        .ok_or("The saved input sources are not a list")?
        .iter()
        .filter(|entry| entry["Bundle ID"] == bundle)
        .filter_map(|entry| entry["Input Mode"].as_str())
        .filter(|mode| !mode.is_empty())
        .collect();
    Ok(if !modes.is_subset(&expected) {
        State::Stale
    } else if modes == expected {
        State::Current
    } else {
        State::Missing
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUNDLE: &str = "example.inputmethod.test";
    const JAPANESE: &str = "com.apple.inputmethod.Japanese";
    const ROMAN: &str = "com.apple.inputmethod.Roman";
    const OLD: &str = "example.inputmethod.test.Japanese";

    fn found(modes: &[&str], bundle: &str) -> State {
        let info = json!({"CFBundleIdentifier": BUNDLE, "ComponentInputModeDict": {"tsInputModeListKey": {JAPANESE: {}, ROMAN: {}}}});
        let mut saved =
            vec![json!({"Bundle ID": bundle, "InputSourceKind": "Keyboard Input Method"})];
        saved.extend(modes.iter().map(|mode| {
            json!({"Bundle ID": bundle, "Input Mode": mode, "InputSourceKind": "Input Mode"})
        }));
        state(&info, &json!(saved)).unwrap()
    }

    #[test]
    fn modes_of_the_installed_app_are_current() {
        assert_eq!(found(&[ROMAN, JAPANESE], BUNDLE), State::Current);
    }

    #[test]
    fn a_mode_name_of_a_previous_version_is_stale() {
        assert_eq!(found(&[OLD], BUNDLE), State::Stale);
        assert_eq!(found(&[JAPANESE, ROMAN, OLD], BUNDLE), State::Stale);
    }

    #[test]
    fn absent_or_partial_entries_are_missing() {
        assert_eq!(found(&[], BUNDLE), State::Missing);
        assert_eq!(found(&[JAPANESE], BUNDLE), State::Missing);
        assert_eq!(found(&[""], BUNDLE), State::Missing);
        assert_eq!(found(&[JAPANESE, ROMAN], "example.other"), State::Missing);
    }

    #[test]
    fn an_app_without_modes_is_an_error() {
        assert!(state(&json!({"CFBundleIdentifier": BUNDLE}), &json!([])).is_err());
        assert!(state(&json!({}), &json!([])).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn preferences_without_entries_are_not_an_error_but_damaged_ones_are() {
        let list = |entries: &str| {
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>a</key><data>AA==</data>{entries}</dict></plist>")
        };
        assert_eq!(entries(&list("")).unwrap(), json!([]));
        let one = list("<key>AppleEnabledThirdPartyInputSources</key><array><dict><key>Input Mode</key><string>か</string></dict></array>");
        assert_eq!(entries(&one).unwrap(), json!([{"Input Mode": "か"}]));
        for damaged in ["", "<plist", &one[..one.len() - 20]] {
            assert!(entries(damaged).is_err(), "{damaged}");
        }
    }
}
