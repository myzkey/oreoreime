//! The files that Scripts/uninstall.sh removes: the app that Scripts/install.sh
//! put in place and, only when asked, what the app saved. Stopping the app and
//! taking it out of the input sources stay with the script.
use crate::failure::Result;
use crate::options::Options;
use crate::plist;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const BUNDLE: &str = "io.github.myzkey.inputmethod.oreoreime";
const APP: &str = "Library/Input Methods/OreoreIME.app";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// What Scripts/install.sh made.
    App,
    /// A directory that the app fills while it is used.
    Data,
    /// Written through the preferences daemon, so the script deletes it with `defaults`.
    Preferences,
}

struct Item {
    path: &'static str,
    kind: Kind,
    what: &'static str,
}

const ITEMS: [Item; 5] = [
    Item {
        path: APP,
        kind: Kind::App,
        what: "アプリ本体",
    },
    Item {
        path: "Library/Application Support/io.github.myzkey.oreoreime",
        kind: Kind::Data,
        what: "学習履歴・ユーザー辞書・ルール・統計（personal-ime.sqlite3）と更新前のバックアップ（UpdateBackups）",
    },
    Item {
        path: "Library/Preferences/io.github.myzkey.inputmethod.oreoreime.plist",
        kind: Kind::Preferences,
        what: "設定",
    },
    Item {
        path: "Library/Caches/io.github.myzkey.inputmethod.oreoreime",
        kind: Kind::Data,
        what: "更新の確認とダウンロードのキャッシュ",
    },
    Item {
        path: "Library/HTTPStorages/io.github.myzkey.inputmethod.oreoreime",
        kind: Kind::Data,
        what: "更新の確認の通信の記録",
    },
];

pub fn run(arguments: &[String]) -> Result<()> {
    let options = Options::parse(arguments, &[], &["--delete-data", "--dry-run"], 0)?;
    let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
    let steps = plan(Path::new(&home), options.has("--delete-data"))?;
    for step in &steps {
        let verb = match (step.remove, options.has("--dry-run")) {
            (false, _) => "残します",
            (true, true) => "削除します",
            (true, false) => "削除しました",
        };
        if !options.has("--dry-run") && step.remove && step.kind != Kind::Preferences {
            remove(&step.path)?;
        }
        println!("{verb}: {}（{}）", step.path.display(), step.what);
    }
    Ok(())
}

#[derive(Debug)]
struct Step {
    path: PathBuf,
    kind: Kind,
    what: &'static str,
    remove: bool,
}

/// What is there, and whether it goes. Refuses before anything is removed when
/// a path is not what the installation or the app makes.
fn plan(home: &Path, delete_data: bool) -> Result<Vec<Step>> {
    if !home.is_absolute() || home.parent().is_none() || !home.is_dir() {
        return Err(format!("Not a home directory: {}", home.display()).into());
    }
    let mut steps = Vec::new();
    for item in &ITEMS {
        let path = home.join(item.path);
        let Some(metadata) = metadata(&path)? else {
            continue;
        };
        let remove = item.kind == Kind::App || delete_data;
        if remove && metadata.is_symlink() {
            return Err(format!("A link, not removed: {}", path.display()).into());
        }
        match item.kind {
            Kind::App => check_app(&path)?,
            Kind::Data if remove && !metadata.is_dir() => {
                return Err(format!("Not a directory: {}", path.display()).into());
            }
            _ => {}
        }
        steps.push(Step {
            path,
            kind: item.kind,
            what: item.what,
            remove,
        });
    }
    Ok(steps)
}

/// Only the bundle of OreoreIME goes, not whatever else has its name.
fn check_app(app: &Path) -> Result<()> {
    let info = app.join("Contents/Info.plist");
    let identifier = if info.is_file() {
        plist::read(&info)?["CFBundleIdentifier"].clone()
    } else {
        serde_json::Value::Null
    };
    if !app.is_dir() || identifier != BUNDLE {
        return Err(format!("Not the OreoreIME app, not removed: {}", app.display()).into());
    }
    Ok(())
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(found) => Ok(Some(found)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{}: {error}", path.display()).into()),
    }
}

/// Links inside are removed, not followed.
fn remove(path: &Path) -> Result<()> {
    fs::remove_dir_all(path).map_err(|error| format!("{}: {error}", path.display()).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    fn info(identifier: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>CFBundleIdentifier</key><string>{identifier}</string></dict></plist>"#
        )
    }

    /// A home with the app, everything that the app saves, and something else.
    fn home() -> Folder {
        let home = Folder::new();
        home.write(&format!("{APP}/Contents/Info.plist"), info(BUNDLE));
        home.write("Library/Input Methods/Other.app/Contents/Info.plist", "");
        for item in &ITEMS[1..] {
            let name = match item.kind {
                Kind::Preferences => item.path.to_string(),
                _ => format!("{}/file", item.path),
            };
            home.write(&name, "");
        }
        home
    }

    fn removed(home: &Folder, delete_data: bool) -> Vec<(String, Kind)> {
        let steps = plan(home.root(), delete_data).unwrap();
        let name = |step: &Step| {
            step.path
                .strip_prefix(home.root())
                .unwrap()
                .display()
                .to_string()
        };
        steps
            .iter()
            .filter(|step| step.remove)
            .map(|step| (name(step), step.kind))
            .collect()
    }

    #[test]
    fn only_the_app_goes_unless_the_data_is_asked_for() {
        let home = home();
        assert_eq!(removed(&home, false), [(APP.to_string(), Kind::App)]);
        let all = removed(&home, true);
        assert_eq!(all.len(), ITEMS.len());
        assert!(ITEMS
            .iter()
            .all(|item| all.contains(&(item.path.into(), item.kind))));
    }

    #[test]
    fn what_is_not_there_is_not_listed() {
        let home = Folder::new();
        home.write(
            "Library/Caches/io.github.myzkey.inputmethod.oreoreime/file",
            "",
        );
        assert!(removed(&home, false).is_empty());
        assert_eq!(removed(&home, true).len(), 1);
    }

    #[test]
    fn removing_leaves_the_rest_of_the_home() {
        let home = home();
        for step in plan(home.root(), false).unwrap() {
            if step.remove {
                remove(&step.path).unwrap();
            }
        }
        assert!(!home.path(APP).exists());
        assert!(home.path("Library/Input Methods/Other.app").exists());
        assert!(ITEMS[1..].iter().all(|item| home.path(item.path).exists()));
    }

    #[test]
    fn another_app_with_the_name_is_refused() {
        for contents in [Some(info("com.example.other")), Some(String::new()), None] {
            let home = Folder::new();
            match &contents {
                Some(text) => home.write(&format!("{APP}/Contents/Info.plist"), text),
                None => home.write(APP, ""),
            }
            assert!(plan(home.root(), false).is_err(), "{contents:?}");
            assert!(home.path(APP).exists());
        }
    }

    #[test]
    fn links_are_refused_where_something_would_be_removed() {
        let home = home();
        let elsewhere = Folder::new();
        elsewhere.write("file", "");
        let data = home.path(ITEMS[1].path);
        fs::remove_dir_all(&data).unwrap();
        std::os::unix::fs::symlink(elsewhere.root(), &data).unwrap();
        // Kept, it does no harm.
        assert!(plan(home.root(), false).is_ok());
        assert!(plan(home.root(), true).is_err());
        let app = home.path(APP);
        fs::remove_dir_all(&app).unwrap();
        std::os::unix::fs::symlink(elsewhere.root(), &app).unwrap();
        assert!(plan(home.root(), false).is_err());
        assert!(elsewhere.path("file").exists());
    }

    #[test]
    fn a_path_that_is_not_a_home_is_refused() {
        let home = home();
        for wrong in [
            Path::new("/").to_path_buf(),
            PathBuf::from("relative/home"),
            home.path("missing"),
        ] {
            assert!(plan(&wrong, false).is_err(), "{}", wrong.display());
        }
    }
}
