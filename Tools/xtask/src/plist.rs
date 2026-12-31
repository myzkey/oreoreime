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
    // plutil of macOS 15 refuses `-extract KEY json` when anything else in the
    // list has no JSON form, such as data. Only the value goes to JSON here.
    let value = extract(list, &[key, "xml1"])?;
    let directory = files::Temporary::new()?;
    let file = directory.root().join("value.plist");
    files::write(&file, value)?;
    read(&file)
}

/// An error unless this is a property list.
pub fn check(list: &str) -> Result<()> {
    files::answer(plutil().args(["-lint", "-s", "--", "-"]), list).map(|_| ())
}

/// Like `value`, as text: `true` for a yes. For what JSON has only inside of lists.
pub fn raw(list: &str, key: &str) -> Result<String> {
    extract(list, &[key, "raw", "-n"])
}

/// The list goes to a file that only this user can read and that goes afterwards.
fn extract(list: &str, how: &[&str]) -> Result<String> {
    let directory = files::Temporary::new()?;
    let file = directory.root().join("list.plist");
    files::write(&file, list)?;
    let mut command = plutil();
    command
        .arg("-extract")
        .args(how)
        .args(["-o", "-", "--"])
        .arg(&file);
    files::output(&mut command)
}
