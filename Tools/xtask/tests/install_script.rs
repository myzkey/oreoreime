//! Scripts/install.sh, stopped at each of its steps. It runs in a temporary home
//! with stand-ins for everything that reaches the system, so neither the
//! installed app nor the input sources of this computer are touched.
#![cfg(target_os = "macos")]
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const APP: &str = "Library/Input Methods/OreoreIME.app";
const STEPS: [&str; 12] = [
    "test-bundle",
    "codesign",
    "stop",
    "unregister",
    "begin",
    "unregister-build",
    "register-app",
    "register",
    "enable",
    "open",
    "commit",
    "check-saved",
];
/// Every tool in one: notes its step, and fails or sends a signal once if told so.
const STAND_IN: &str = r#"#!/bin/zsh -f
name=${0:t}
case "$name $*" in
  "xtask install-transaction "*) step=$2 ;;
  "xtask check-saved-input-source "*) step=check-saved ;;
  "swift -") step=stop ;;
  "swift Scripts/test-bundle.swift "*) step=test-bundle ;;
  "swift Scripts/input-source.swift "*) step=$2 ;;
  "open -g "*) step=open ;;
  "lsregister -f "*) step=register-app ;;
  "lsregister -u "*/build/OreoreIME.app) step=unregister-build ;;
  "lsregister -u "*) step=unregister ;;
  "codesign --verify "*) step=codesign ;;
  "cargo build "*) exit 0 ;;
  *) step="unknown:$name" ;;
esac
print -r -- $step >> $FIXTURE/log
if [[ -f $FIXTURE/$step.fails ]]; then rm $FIXTURE/$step.fails; exit 1; fi
if [[ -f $FIXTURE/$step.signal ]]; then
  signal=$(<$FIXTURE/$step.signal); rm $FIXTURE/$step.signal
  kill -$signal $(<"$HOME/Library/Input Methods/.oreoreime-install.lock/pid")
fi
[[ $name == xtask && $step != check-saved ]] && exec $XTASK "$@"
exit 0
"#;

struct Fixture(PathBuf);

struct Outcome {
    code: Option<i32>,
    app: Option<String>,
    log: Vec<String>,
}

impl Fixture {
    fn new(name: &str, installed: bool) -> Self {
        let path = std::env::temp_dir().join(format!("xtask-{}-{name}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let fixture = Self(path.canonicalize().unwrap());
        let tools = [
            "swift",
            "open",
            "lsregister",
            "codesign",
            "cargo",
            "repository/Tools/xtask/target/debug/xtask",
        ];
        for tool in tools {
            fixture.write(tool, STAND_IN);
            let made = Command::new("chmod")
                .arg("+x")
                .arg(fixture.0.join(tool))
                .status();
            assert!(made.unwrap().success());
        }
        fixture.write("repository/build/OreoreIME.app/version", "new");
        fixture.write("home/Library/Input Methods/other", "");
        if installed {
            fixture.write(&format!("home/{APP}/version"), "old");
        }
        fixture.write("repository/Scripts/install.sh", fixture.script());
        fixture
    }

    /// The real script with every tool that reaches the system replaced.
    fn script(&self) -> String {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let text = fs::read_to_string(root.join("Scripts/install.sh")).unwrap();
        let at = |tool: &str| self.0.join(tool).to_str().unwrap().to_string();
        let mut script = String::new();
        for line in text.lines() {
            let line = if line.starts_with("task_lsregister=/System/") {
                format!("task_lsregister={}", at("lsregister"))
            } else {
                line.replace("swift Scripts/", &(at("swift") + " Scripts/"))
                    .replace("swift - ", &(at("swift") + " - "))
                    .replace("open -g ", &(at("open") + " -g "))
                    .replace("codesign --", &(at("codesign") + " --"))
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

    fn run(&self) -> Outcome {
        let home = self.0.join("home");
        let status = Command::new("/bin/zsh")
            .arg("-f")
            .arg(self.0.join("repository/Scripts/install.sh"))
            .arg("--use-built-bundle")
            .env("HOME", &home)
            .env("PATH", format!("{}:/usr/bin:/bin", self.0.display()))
            .env("FIXTURE", &self.0)
            .env("XTASK", env!("CARGO_BIN_EXE_xtask"))
            .env_remove("OREOREIME_INSTALL_TEST_FAILURE")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        // Neither the lock nor the staged app is left behind.
        let mut left: Vec<_> = fs::read_dir(home.join("Library/Input Methods"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.retain(|name| name != "OreoreIME.app");
        assert_eq!(left, ["other"]);
        let log = fs::read_to_string(self.0.join("log")).unwrap();
        assert!(!log.contains("unknown:"), "{log}");
        Outcome {
            code: status.code(),
            app: fs::read_to_string(home.join(APP).join("version")).ok(),
            log: log.lines().map(str::to_string).collect(),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What has to follow once the old app was unregistered.
const RESTORED: [&str; 5] = ["unregister", "rollback", "register-app", "register", "open"];

#[test]
fn an_installation_goes_through_every_step_and_can_be_repeated() {
    let fixture = Fixture::new("whole", true);
    for _ in 0..2 {
        let found = fixture.run();
        assert_eq!((found.code, found.app.as_deref()), (Some(0), Some("new")));
        assert_eq!(found.log, STEPS);
        fs::remove_file(fixture.0.join("log")).unwrap();
    }
}

/// All at once: each spends its time waiting for other programs.
fn each<T: Send>(cases: impl IntoIterator<Item = T>, check: impl Fn(T) + Sync) {
    std::thread::scope(|scope| {
        for case in cases {
            scope.spawn(|| check(case));
        }
    });
}

#[test]
fn a_failure_of_any_step_restores_the_old_app_and_registers_it_again() {
    each(STEPS.into_iter().enumerate(), |(number, step)| {
        let fixture = Fixture::new(&format!("failure-{step}"), true);
        fixture.write(&format!("{step}.fails"), "");
        let found = fixture.run();
        // The app works without these; the user is told what is left to do.
        if ["enable", "check-saved"].contains(&step) {
            assert_eq!((found.code, found.app.as_deref()), (Some(0), Some("new")));
            return;
        }
        assert_eq!(found.code, Some(1), "{step}");
        assert_eq!(found.app.as_deref(), Some("old"), "{step}");
        let restored = found.log.ends_with(&RESTORED.map(String::from));
        assert_eq!(restored, number >= 3, "{step}");
    });
}

#[test]
fn an_interruption_at_any_step_restores_the_old_app_and_registers_it_again() {
    for (signal, code) in [("INT", 130), ("TERM", 143), ("HUP", 129)] {
        each(STEPS.into_iter().enumerate().skip(2), |(number, step)| {
            let fixture = Fixture::new(&format!("{signal}-{step}"), true);
            fixture.write(&format!("{step}.signal"), signal);
            let found = fixture.run();
            assert_eq!(found.code, Some(code), "{step}");
            // Once the exchange is recorded as complete, it stays.
            let version = if number < 10 { "old" } else { "new" };
            assert_eq!(found.app.as_deref(), Some(version), "{signal} {step}");
            let restored = found.log.ends_with(&RESTORED.map(String::from));
            assert_eq!(restored, (3..=10).contains(&number), "{signal} {step}");
        });
    }
}

#[test]
fn a_failed_first_installation_leaves_no_app() {
    each(["begin", "register", "open", "commit"], |step| {
        let fixture = Fixture::new(&format!("first-{step}"), false);
        fixture.write(&format!("{step}.fails"), "");
        let found = fixture.run();
        assert_eq!((found.code, found.app), (Some(1), None), "{step}");
        assert_eq!(found.log.last().unwrap(), "rollback", "{step}");
    });
}
