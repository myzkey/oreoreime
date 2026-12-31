//! Embeds the pinned framework of the updater with its links, and signs it from
//! the inside out.
use crate::failure::Result;
use crate::files;
use crate::options::Options;
use regex::Regex;
use std::path::{Path, PathBuf};
use std::process::Command;

const FRAMEWORK: &str =
    ".build/artifacts/sparkle/Sparkle/Sparkle.xcframework/macos-arm64_x86_64/Sparkle.framework";

pub fn run(root: &Path, arguments: &[String]) -> Result<()> {
    let options = Options::parse(arguments, &[], &[], 1)?;
    let app = Path::new(&options.rest[0]);
    let executable = app.join("Contents/MacOS/OreoreIME");
    // A development rpath must not mask a missing embedded framework in QA.
    let commands = files::output(Command::new("otool").arg("-l").arg(&executable))?;
    let build = files::path_text(&root.join(".build"))?;
    for path in run_paths(&commands).filter(|path| path.starts_with(&build)) {
        files::succeed(
            Command::new("install_name_tool")
                .args(["-delete_rpath", path])
                .arg(&executable),
        )?;
    }
    let target = app.join("Contents/Frameworks/Sparkle.framework");
    if target.exists() {
        std::fs::remove_dir_all(&target)?;
    }
    files::create_directory(&app.join("Contents/Frameworks"))?;
    files::succeed(Command::new("ditto").arg(root.join(FRAMEWORK)).arg(&target))?;
    let identity = std::env::var_os("SIGNING_IDENTITY").unwrap_or_else(|| "-".into());
    let release = std::env::var_os("RELEASE_BUILD").is_some_and(|value| value == "1");
    for path in signed(&target)? {
        let mut codesign = Command::new("codesign");
        codesign.args(["--force", "--sign"]).arg(&identity);
        codesign.args(["--options", "runtime"]);
        if release {
            codesign.arg("--timestamp");
        }
        codesign.arg("--preserve-metadata=identifier,entitlements,flags");
        files::succeed(codesign.arg(path))?;
    }
    files::succeed(
        Command::new("codesign")
            .args(["--verify", "--strict", "--deep"])
            .arg(&target),
    )
}

fn run_paths(commands: &str) -> impl Iterator<Item = &str> {
    let pattern = Regex::new(r"cmd LC_RPATH\s+cmdsize \d+\s+path (.*?) \(offset");
    let found: Vec<&str> = pattern
        .expect("a valid pattern")
        .captures_iter(commands)
        .map(|found| found.get(1).expect("the path").as_str())
        .collect();
    found.into_iter()
}

/// What has a signature of its own, each before what contains it.
fn signed(framework: &Path) -> Result<Vec<PathBuf>> {
    let version = framework.join("Versions/B");
    let mut bundles = files::below(&version)?;
    bundles
        .retain(|path| path.is_dir() && path.extension().is_some_and(|e| e == "xpc" || e == "app"));
    bundles.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    let mut found = vec![version.join("Autoupdate")];
    found.extend(bundles);
    found.push(framework.to_path_buf());
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{arguments, Folder};

    #[test]
    fn run_paths_are_read_from_the_load_commands() {
        let commands = "Load command 1\n          cmd LC_RPATH\n      cmdsize 48\n         path /usr/lib/swift (offset 12)\nLoad command 2\n          cmd LC_LOAD_DYLIB\n      cmdsize 48\n         name /a (offset 24)\nLoad command 3\n          cmd LC_RPATH\n      cmdsize 80\n         path /a b/.build/out (offset 12)\n";
        let found: Vec<&str> = run_paths(commands).collect();
        assert_eq!(found, ["/usr/lib/swift", "/a b/.build/out"]);
    }

    #[test]
    fn the_inside_is_signed_first() {
        let folder = Folder::new();
        for name in [
            "Autoupdate",
            "Updater.app/Contents/Deep.xpc/a",
            "XPC/Installer.xpc/a",
            "Headers/a.h",
        ] {
            folder.write(&format!("S.framework/Versions/B/{name}"), "");
        }
        let framework = folder.path("S.framework");
        let found: Vec<String> = signed(&framework)
            .unwrap()
            .iter()
            .map(|path| files::name_in(folder.root(), path).unwrap())
            .collect();
        assert_eq!(
            found,
            [
                "S.framework/Versions/B/Autoupdate",
                "S.framework/Versions/B/Updater.app/Contents/Deep.xpc",
                "S.framework/Versions/B/XPC/Installer.xpc",
                "S.framework/Versions/B/Updater.app",
                "S.framework",
            ]
        );
    }

    #[test]
    fn an_app_without_its_program_is_an_error() {
        let folder = Folder::new();
        let app = folder.path("A.app");
        assert!(run(folder.root(), &arguments(&[app.to_str().unwrap()])).is_err());
    }
}
