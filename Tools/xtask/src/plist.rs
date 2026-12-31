//! Property lists, read with the tool of macOS.
use crate::failure::Result;
use crate::files;
use serde_json::Value;
use std::path::Path;
use std::process::Command;

fn plutil() -> Command {
    Command::new("/usr/bin/plutil")
}

/// A file that holds nothing but what JSON has, too.
pub fn read(file: &Path) -> Result<Value> {
    let mut command = plutil();
    command
        .args(["-convert", "json", "-o", "-", "--"])
        .arg(file);
    Ok(serde_json::from_str(&files::output(&mut command)?)?)
}

/// One value, named by its keys with dots between. The rest of the list may hold
/// what JSON does not have.
pub fn value(list: &str, key: &str) -> Result<Value> {
    let mut command = plutil();
    command.args(["-extract", key, "json", "-o", "-", "--", "-"]);
    Ok(serde_json::from_str(&files::answer(&mut command, list)?)?)
}

/// An error unless this is a property list.
pub fn check(list: &str) -> Result<()> {
    files::answer(plutil().args(["-lint", "-s", "--", "-"]), list).map(|_| ())
}

/// Like `value`, as text: `true` for a yes. For what JSON has only inside of lists.
pub fn raw(list: &str, key: &str) -> Result<String> {
    let mut command = plutil();
    command.args(["-extract", key, "raw", "-n", "-o", "-", "--", "-"]);
    files::answer(&mut command, list)
}
