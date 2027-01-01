//! Scripts/uninstall.sh in a temporary home, with stand-ins for everything that
//! reaches the system, so neither the installed app nor the input sources or
//! the preferences of this computer are touched.
#![cfg(target_os = "macos")]
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const APP: &str = "Library/Input Methods/OreoreIME.app";
const DATA: &str = "Library/Application Support/io.github.myzkey.oreoreime/personal-ime.sqlite3";
const INFO: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>CFBundleIdentifier</key><string>io.github.myzkey.inputmethod.oreoreime</string></dict></plist>"#;
/// Every tool in one: notes its step, and fails if told so.
const STAND_IN: &str = r#"#!/bin/zsh -f
name=${0:t}
case "$name $*" in
  "xtask uninstall-files --dry-run"*) step=plan ;;
  "xtask uninstall-files"*) step=remove ;;
  "swift -") step=stop ;;
  "swift Scripts/input-source.swift disable") step=disable ;;
  "lsregister -u "*) step=unregister ;;
  "defaults delete io.github.myzkey.inputmethod.oreoreime") step=delete-preferences ;;
  "defaults delete io.github.myzkey.inputmethod.oreoreime OreoreIMERegisteredUpdateVersion") step=delete-key ;;
  "cargo build "*) exit 0 ;;
  *) step="unknown:$name $*" ;;
esac
print -r -- $step >> $FIXTURE/log
if [[ -f $FIXTURE/$step.fails ]]; then exit 1; fi
[[ $name == xtask ]] && exec $XTASK "$@"
exit 0
"#;

struct Fixture(PathBuf);

struct Outcome {
    code: Option<i32>,
    app: bool,
    data: bool,
    log: Vec<String>,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("xtask-uninstall-{}-{name}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let fixture = Self(path.canonicalize().unwrap());
        for tool in [
            "swift",
            "lsregister",
            "defaults",
            "cargo",
            "repository/Tools/xtask/target/debug/xtask",
        ] {
            fixture.write(tool, STAND_IN);
            let made = Command::new("chmod")
                .arg("+x")
                .arg(fixture.0.join(tool))
                .status();
            assert!(made.unwrap().success());
        }
        fixture.write(&format!("home/{APP}/Contents/Info.plist"), INFO);
        fixture.write("home/Library/Input Methods/other", "");
        fixture.write(&format!("home/{DATA}"), "");
        fixture.write("repository/Scripts/uninstall.sh", fixture.script());
        fixture
    }

    /// The real script with every tool that reaches the system replaced.
    fn script(&self) -> String {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let text = fs::read_to_string(root.join("Scripts/uninstall.sh")).unwrap();
        let at = |tool: &str| self.0.join(tool).to_str().unwrap().to_string();
        let mut script = String::new();
        for line in text.lines() {
            let line = if line.starts_with("task_lsregister=/System/") {
                format!("task_lsregister={}", at("lsregister"))
            } else if line.starts_with("task_defaults=") {
                format!("task_defaults={}", at("defaults"))
            } else {
                line.replace("swift Scripts/", &(at("swift") + " Scripts/"))
                    .replace("swift - ", &(at("swift") + " - "))
            };
            assert!(!line.contains("/System/"), "{line}");
            script += &(line + "\n");
        }
        script
    }

    fn write(&self, name: &str, contents: impl AsRef<[u8]>) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn run(&self, arguments: &[&str]) -> Outcome {
        let home = self.0.join("home");
        let status = Command::new("/bin/zsh")
            .arg("-f")
            .arg(self.0.join("repository/Scripts/uninstall.sh"))
            .args(arguments)
            .env("HOME", &home)
            .env("PATH", format!("{}:/usr/bin:/bin", self.0.display()))
            .env("FIXTURE", &self.0)
            .env("XTASK", env!("CARGO_BIN_EXE_xtask"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        // Neither the lock nor anything else of the folder goes.
        let mut left: Vec<_> = fs::read_dir(home.join("Library/Input Methods"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.retain(|name| name != "OreoreIME.app");
        assert_eq!(left, ["other"]);
        let log = fs::read_to_string(self.0.join("log")).unwrap_or_default();
        assert!(!log.contains("unknown:"), "{log}");
        Outcome {
            code: status.code(),
            app: home.join(APP).exists(),
            data: home.join(DATA).exists(),
            log: log.lines().map(str::to_string).collect(),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_app_goes_and_what_it_saved_stays() {
    let fixture = Fixture::new("default");
    let found = fixture.run(&[]);
    assert_eq!((found.code, found.app, found.data), (Some(0), false, true));
    let steps = [
        "plan",
        "stop",
        "disable",
        "unregister",
        "remove",
        "delete-key",
    ];
    assert_eq!(found.log, steps);
}

#[test]
fn the_saved_data_goes_only_when_asked_for() {
    let fixture = Fixture::new("data");
    let found = fixture.run(&["--delete-data"]);
    assert_eq!((found.code, found.app, found.data), (Some(0), false, false));
    assert_eq!(found.log.last().unwrap(), "delete-preferences");
}

#[test]
fn a_dry_run_touches_nothing() {
    let fixture = Fixture::new("dry");
    let found = fixture.run(&["--dry-run", "--delete-data"]);
    assert_eq!((found.code, found.app, found.data), (Some(0), true, true));
    assert_eq!(found.log, ["plan"]);
}

#[test]
fn an_app_in_use_stays() {
    let fixture = Fixture::new("in-use");
    fixture.write("stop.fails", "");
    let found = fixture.run(&["--delete-data"]);
    assert_eq!((found.code, found.app, found.data), (Some(1), true, true));
    assert_eq!(found.log, ["plan", "stop"]);
}

#[test]
fn another_app_in_its_place_is_refused_before_anything_is_stopped() {
    let fixture = Fixture::new("other");
    fixture.write(
        &format!("home/{APP}/Contents/Info.plist"),
        INFO.replace("inputmethod", "other"),
    );
    let found = fixture.run(&[]);
    assert_eq!((found.code, found.app), (Some(1), true));
    assert_eq!(found.log, ["plan"]);
}

#[test]
fn unknown_arguments_are_refused() {
    let fixture = Fixture::new("usage");
    let found = fixture.run(&["--everything"]);
    assert_eq!((found.code, found.app), (Some(2), true));
    assert!(found.log.is_empty());
}
