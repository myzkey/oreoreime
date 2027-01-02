//! `worker --configuration PROFILE --bundled`: the profile inside the app
//! (docs/security.md#変換エンジンの実行). Every file that it names is written
//! relative to the profile's folder and must stay in it: no absolute path, no
//! `..`, and no symbolic link that leads out. They are opened by their resolved
//! paths. What is reported names the field, never a path.
use serde_json::Value;
use std::path::{Component, Path};

/// The fields of the profile that name a file or a folder. `cargo xtask
/// embed-engine --bundle-data` copies the same ones into the app.
pub const FIELDS: [&str; 8] = [
    "/dictionary",
    "/model",
    "/orthography_model",
    "/validity/weights",
    "/validity/morphology",
    "/validity/lexicon_table",
    "/validity/next/model",
    "/preference/model",
];
/// What `options::open` reads as a path in `base_arguments`.
pub const FLAGS: [&str; 6] = [
    "--dictionary",
    "--context-model",
    "--word-model",
    "--content-word-model",
    "--word-frequency",
    "--local-costs",
];

/// Puts in PROFILE the resolved path of each file that it names in FOLDER.
pub fn resolve(profile: &mut Value, folder: &Path) -> Result<(), String> {
    let folder = folder
        .canonicalize()
        .map_err(|_| "The folder of the configuration cannot be resolved")?;
    let inside = |value: &mut Value, field: &str| -> Result<(), String> {
        let refused = || format!("The configuration names a path outside its folder: {field}");
        let text = value.as_str().ok_or_else(refused)?;
        let path = Path::new(text);
        let plain = !text.is_empty()
            && !text.contains('\0')
            && path
                .components()
                .all(|part| matches!(part, Component::Normal(_)));
        if !plain {
            return Err(refused());
        }
        let real = folder
            .join(path)
            .canonicalize()
            .map_err(|_| format!("The configuration names a file that is missing: {field}"))?;
        if !real.starts_with(&folder) || real == folder {
            return Err(refused());
        }
        *value = real.to_str().ok_or_else(refused)?.into();
        Ok(())
    };
    for field in FIELDS {
        if let Some(value) = profile.pointer_mut(field).filter(|v| !v.is_null()) {
            inside(value, field)?;
        }
    }
    let arguments = profile
        .get_mut("base_arguments")
        .and_then(Value::as_array_mut);
    let arguments = arguments.ok_or("The profile has no base_arguments")?;
    for flag in FLAGS {
        // Where `options::argument` looks: the first one.
        let at = arguments.iter().position(|a| a.as_str() == Some(flag));
        if let Some(value) = at.and_then(|at| arguments.get_mut(at + 1)) {
            inside(value, flag)?;
        } else if at.is_some() {
            return Err(format!("{flag} has no value"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::Folder;
    use super::*;
    use serde_json::json;

    fn profile() -> Value {
        json!({
            "model": "model", "orthography_model": "words",
            "base_arguments": ["--dictionary", "dictionary", "--word-model", "everyday/wordlm.bin", "--rarity", "[1]"],
            "validity": {"weights": "weights.json", "morphology": "words", "lexicon_table": "lexicon.bin", "next": null},
        })
    }

    fn folder() -> Folder {
        let folder = Folder::new();
        for name in [
            "Engine/model/a",
            "Engine/words/a",
            "Engine/dictionary/a",
            "Engine/everyday/wordlm.bin",
            "Engine/weights.json",
            "Engine/lexicon.bin",
            "secret",
        ] {
            folder.write(name, b"");
        }
        folder
    }

    #[test]
    fn every_path_is_a_setting_of_the_engine() {
        for flag in FLAGS {
            assert!(crate::options::VALUED.contains(&flag), "{flag}");
        }
    }
    #[test]
    fn paths_are_taken_from_the_folder_of_the_profile() {
        let folder = folder();
        let mut resolved = profile();
        resolve(&mut resolved, &folder.path("Engine")).unwrap();
        let at = |name: &str| {
            let path = folder.path("Engine").join(name).canonicalize().unwrap();
            Value::from(path.to_str().unwrap())
        };
        assert_eq!(resolved["model"], at("model"));
        assert_eq!(resolved["validity"]["lexicon_table"], at("lexicon.bin"));
        assert_eq!(resolved["validity"]["next"], Value::Null);
        assert_eq!(
            resolved["base_arguments"],
            json!([
                "--dictionary",
                at("dictionary"),
                "--word-model",
                at("everyday/wordlm.bin"),
                "--rarity",
                "[1]"
            ])
        );
    }

    #[test]
    fn what_leads_out_of_the_folder_is_refused() {
        let folder = folder();
        let secret = folder.path("secret").to_str().unwrap().to_owned();
        std::os::unix::fs::symlink(folder.path("secret"), folder.path("Engine/link")).unwrap();
        std::os::unix::fs::symlink(folder.path(""), folder.path("Engine/up")).unwrap();
        type Change = fn(&mut Value, &str);
        let changes: [(Change, &str); 11] = [
            (|p, s| p["model"] = s.into(), "/model"),
            (|p, _| p["model"] = "../secret".into(), "/model"),
            (|p, _| p["model"] = "model/../../secret".into(), "/model"),
            (|p, _| p["model"] = "./model".into(), "/model"),
            (|p, _| p["model"] = "link".into(), "/model"),
            (|p, _| p["model"] = "up/secret".into(), "/model"),
            (|p, _| p["model"] = "".into(), "/model"),
            (|p, _| p["model"] = 3.into(), "/model"),
            (
                |p, s| p["validity"]["weights"] = s.into(),
                "/validity/weights",
            ),
            (|p, s| p["base_arguments"][1] = s.into(), "--dictionary"),
            (
                |p, _| p["base_arguments"][3] = "../secret".into(),
                "--word-model",
            ),
        ];
        for (change, field) in changes {
            let mut changed = profile();
            change(&mut changed, &secret);
            let error = resolve(&mut changed, &folder.path("Engine")).unwrap_err();
            assert_eq!(
                error,
                format!("The configuration names a path outside its folder: {field}")
            );
            assert!(!error.contains(&secret));
        }
        let mut missing = profile();
        missing["preference"] = json!({"model": "nowhere.json", "sha256": "ab"});
        let error = resolve(&mut missing, &folder.path("Engine")).unwrap_err();
        assert_eq!(
            error,
            "The configuration names a file that is missing: /preference/model"
        );
        let mut cut = profile();
        cut["base_arguments"] = json!(["--rarity", "[1]", "--dictionary"]);
        assert!(resolve(&mut cut, &folder.path("Engine")).is_err());
    }

    #[test]
    fn only_the_first_of_a_flag_is_read_and_resolved() {
        let folder = folder();
        let mut twice = profile();
        twice["base_arguments"] =
            json!(["--dictionary", "dictionary", "--dictionary", "/anywhere"]);
        resolve(&mut twice, &folder.path("Engine")).unwrap();
        let arguments: Vec<String> =
            serde_json::from_value(twice["base_arguments"].clone()).unwrap();
        let read = crate::options::argument(&arguments, "--dictionary").unwrap();
        assert!(read.starts_with('/') && read.ends_with("/Engine/dictionary"));
    }
}
