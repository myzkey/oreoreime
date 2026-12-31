//! What tests with windows need: a desktop that is unlocked, and an app that is
//! opened as a user opens it.
use crate::failure::{Failure, Result};
use crate::options::Options;
use crate::{files, json, plist};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// Not a failure of the test: it could not be tried.
const BLOCKED: u8 = 77;

/// Reads whether the screen is locked, without changing it or asking for permissions.
pub fn check_session(root: &Path, arguments: &[String]) -> Result<()> {
    Options::parse(arguments, &[], &[], 0)?;
    let ready =
        files::output(Command::new("/usr/sbin/ioreg").args(["-n", "Root", "-d", "1", "-a"]))
            .and_then(|registry| ready(&registry));
    let reason = match ready {
        Ok(true) => None,
        Ok(false) => Some("desktop-locked-or-no-console"),
        Err(_) => Some("console-state-unavailable"),
    };
    let status = if reason.is_none() { "ready" } else { "blocked" };
    files::create_directory(&root.join("build/qa"))?;
    files::write(
        &root.join("build/qa/ui-session-status.json"),
        json::indented(&json!({"status": status, "reason": reason}), 2),
    )?;
    println!("UI session: {status}");
    match reason {
        None => Ok(()),
        Some(_) => Err(Failure::new(BLOCKED, "")),
    }
}

/// Whether someone sits at an unlocked screen, from the root of the registry.
fn ready(registry: &str) -> Result<bool> {
    let document = registry
        .split_once("<plist")
        .and_then(|(_, rest)| rest.split_once('>'))
        .ok_or("Not a property list")?
        .1;
    let at = |name: &str| match document.trim_start().starts_with("<array") {
        true => format!("0.{name}"),
        false => name.to_string(),
    };
    let has = |name: &str| registry.contains(&format!("<key>{name}</key>"));
    let users = if has("IOConsoleUsers") {
        plist::value(registry, &at("IOConsoleUsers"))?
    } else {
        json!([])
    };
    let locked = if has("IOConsoleLocked") {
        plist::raw(registry, &at("IOConsoleLocked"))?.parse().ok()
    } else {
        None
    };
    unlocked(&users, locked)
}

fn unlocked(users: &Value, locked: Option<bool>) -> Result<bool> {
    let users = users.as_array().ok_or("The users are not a list")?;
    let console = users.iter().any(|user| {
        // The first is how macOS spells it.
        let on = user.get("kCGSSessionOnConsoleKey");
        on.or(user.get("kCGSessionOnConsoleKey")) == Some(&json!(true))
    });
    let locked = match locked {
        Some(locked) => locked,
        None => {
            let flags = users
                .iter()
                .filter_map(|user| user["CGSSessionScreenIsLocked"].as_bool());
            flags
                .reduce(|a, b| a || b)
                .ok_or("Unknown whether the screen is locked")?
        }
    };
    Ok(console && !locked)
}

/// Opens an app that tests itself, and reads its report.
pub fn run_app(arguments: &[String]) -> Result<()> {
    let paths = Options::parse(arguments, &[], &[], 2)?.rest;
    let (app, report) = (Path::new(&paths[0]), Path::new(&paths[1]));
    let folder = app.parent().ok_or("The app is not in a folder")?;
    let (stdout, stderr) = (
        folder.join("native-stdout.log"),
        folder.join("native-stderr.log"),
    );
    files::write(&stdout, "")?;
    files::write(&stderr, "")?;
    // Through LaunchServices, as the settings are opened: an app that is started on
    // the command line may stay inactive, and a recorder of keys needs a key window.
    let mut open = Command::new("open");
    open.args(["-n", "-W", "--stdout"]).arg(&stdout);
    open.arg("--stderr").arg(&stderr).arg(app);
    open.args(["--args", "--output"]).arg(report);
    let ended = files::within(Duration::from_secs(90), &mut open);
    print!("{}", files::read(&stdout)?);
    eprint!("{}", files::read(&stderr)?);
    let status = ended.map_err(|failure| {
        let message = failure.message;
        format!("The test did not end; no successful acceptance was recorded. {message}")
    })?;
    if !status.success() {
        let code = status.code().and_then(|code| u8::try_from(code).ok());
        return Err(Failure::new(code.unwrap_or(1), ""));
    }
    if passed(&json::read(report)?) {
        Ok(())
    } else {
        Err(Failure::reported())
    }
}

/// At least one check, and each passed.
fn passed(checks: &Value) -> bool {
    checks
        .as_array()
        .is_some_and(|checks| !checks.is_empty() && checks.iter().all(|c| c["passed"] == true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_unlocked_console_is_ready() {
        let on = json!([{"kCGSSessionOnConsoleKey": true}]);
        let other = json!([{"kCGSessionOnConsoleKey": true}]);
        let off = json!([{"kCGSSessionOnConsoleKey": false, "kCGSessionOnConsoleKey": true}]);
        assert!(unlocked(&on, Some(false)).unwrap());
        assert!(unlocked(&other, Some(false)).unwrap());
        assert!(!unlocked(&on, Some(true)).unwrap());
        assert!(!unlocked(&off, Some(false)).unwrap());
        assert!(!unlocked(&json!([]), Some(false)).unwrap());
        assert!(unlocked(&on, None).is_err());
        let user = |locked: bool| json!([{"kCGSSessionOnConsoleKey": true, "CGSSessionScreenIsLocked": locked}]);
        assert!(unlocked(&user(false), None).unwrap());
        assert!(!unlocked(&user(true), None).unwrap());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_registry_is_a_dictionary_or_a_list_with_one() {
        let root = "<dict><key>a</key><data>AA==</data><key>IOConsoleLocked</key><false/><key>IOConsoleUsers</key><array><dict><key>kCGSSessionOnConsoleKey</key><true/></dict></array></dict>";
        let list = |root: &str| {
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n{root}\n</plist>\n")
        };
        assert!(ready(&list(root)).unwrap());
        assert!(ready(&list(&format!("<array>{root}</array>"))).unwrap());
        assert!(!ready(&list(&root.replace("<false/>", "<true/>"))).unwrap());
        assert!(ready(&list("<dict/>")).is_err());
        assert!(ready("").is_err());
    }

    #[test]
    fn a_report_without_checks_is_no_success() {
        assert!(passed(&json!([{"passed": true}, {"passed": true}])));
        for wrong in [
            json!([]),
            json!({}),
            json!([{"passed": true}, {"passed": false}]),
            json!([{}]),
        ] {
            assert!(!passed(&wrong), "{wrong}");
        }
    }
}
