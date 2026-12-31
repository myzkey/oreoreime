//! Where the tools may read and write, as `paths.py` has it.
use crate::{
    error::{about, refused, Error, Result},
    hash,
    value::Value,
};
use std::{
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

/// The largest file that is read whole.
pub const LARGEST: u64 = 1 << 30;
/// The largest file of input, rules or labels.
pub const MAX_FILE: u64 = 64 << 20;
pub const DATABASE: &str = "build/quality/quality.sqlite3";
/// Which sets are held out, and which of them were opened.
pub const LEDGER: &str = "Data/quality/dataset-uses.json";
const CLOSED: [&str; 3] = ["release", "reserve", "external"];

/// The repository: the nearest folder above the current one that has the data of
/// the quality tools.
pub fn root() -> Result<PathBuf> {
    let here = env::current_dir().map_err(|e| Error::Unusable(e.to_string()))?;
    here.ancestors()
        .find(|folder| folder.join("Data/quality/v2-adoption.json").is_file())
        .map(Path::to_path_buf)
        .ok_or_else(|| Error::Unusable("not inside of the repository".into()))
}

/// The path without links, also when its last parts do not exist yet.
fn resolved(path: &Path) -> Result<PathBuf> {
    let unusable = |e: std::io::Error| Error::Unusable(format!("{}: {e}", path.display()));
    let home = path
        .strip_prefix("~")
        .ok()
        .and_then(|rest| Some(Path::new(&env::var_os("HOME")?).join(rest)));
    let whole = std::path::absolute(home.as_deref().unwrap_or(path)).map_err(unusable)?;
    let mut missing = Vec::new();
    let mut place = whole.as_path();
    loop {
        if let Ok(found) = place.canonicalize() {
            return Ok(missing
                .iter()
                .rev()
                .fold(found, |path, part| path.join(part)));
        }
        // A part that is not there and goes up again has no name either.
        let (Some(name), Some(parent)) = (place.file_name(), place.parent()) else {
            return refused(format!("{}: no such place", path.display()));
        };
        missing.push(name.to_owned());
        place = parent;
    }
}

/// The usual file systems of macOS and Windows ignore case.
fn inside(path: &Path, folder: &Path) -> bool {
    let lower = |p: &Path| -> Vec<String> {
        p.components()
            .map(|part| part.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    lower(path).starts_with(&lower(folder))
}

fn checked(path: &Path) -> Result<PathBuf> {
    let found = resolved(path)?;
    let of = |name: &str| env::var_os(name).filter(|value| !value.is_empty());
    let personal = [
        of("HOME").map(|home| Path::new(&home).join("Library")),
        of("APPDATA").map(PathBuf::from),
        of("LOCALAPPDATA").map(PathBuf::from),
    ];
    let hit = |places: Vec<PathBuf>| {
        places
            .iter()
            .filter_map(|place| place.canonicalize().ok())
            .any(|place| inside(&found, &place))
    };
    let temporary = ["TMPDIR", "TEMP", "TMP"].iter().filter_map(|n| of(n));
    if hit(personal.into_iter().flatten().collect()) && !hit(temporary.map(PathBuf::from).collect())
    {
        return Err(Error::Unsafe(format!(
            "{}: applications keep personal data here; it is neither read nor written",
            path.display()
        )));
    }
    Ok(found)
}

pub fn read(path: &Path) -> Result<Vec<u8>> {
    let place = checked(path)?;
    let file = fs::File::open(&place)
        .ok()
        .filter(|file| file.metadata().is_ok_and(|m| m.is_file()))
        .ok_or_else(|| Error::Refused(format!("{}: no such file", path.display())))?;
    let mut bytes = Vec::new();
    file.take(LARGEST + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| Error::Unusable(format!("{}: {e}", path.display())))?;
    if bytes.len() as u64 > LARGEST {
        return refused(format!("{}: larger than {LARGEST} bytes", path.display()));
    }
    Ok(bytes)
}

pub fn read_text(path: &Path) -> Result<String> {
    String::from_utf8(read(path)?)
        .map_err(|_| Error::Refused(format!("{}: not UTF-8", path.display())))
}

/// What the ledger says a file is that it keeps closed, spent or not, under whatever
/// name the file has. A change of one byte is not noticed.
fn closed(root: &Path, place: &Path) -> Result<Option<String>> {
    let ledger = root.join(LEDGER);
    let bytes = fs::read(&ledger).map_err(about(&ledger))?;
    let known = Value::parse(&bytes)
        .map_err(|e| Error::Refused(format!("{}: not JSON ({e})", ledger.display())))?;
    let role = &known["sets"][hash::file(place).map_err(about(place))?.as_str()]["role"];
    Ok(role
        .as_str()
        .filter(|role| CLOSED.contains(role))
        .map(str::to_owned))
}

/// Where a file to read is, whatever it holds: only to keep its sentences out of a
/// new set, or to open a held-out set after noting it.
pub fn compared(path: &Path) -> Result<PathBuf> {
    let place = checked(path)?;
    if place.is_file() {
        return Ok(place);
    }
    refused(format!("{}: no such file", place.display()))
}

/// Every command names its files here. A held-out set is refused: `ab` alone opens
/// one, and notes it.
pub fn readable(root: &Path, path: &Path) -> Result<PathBuf> {
    let place = compared(path)?;
    match closed(root, &place)? {
        None => Ok(place),
        Some(role) => refused(format!(
            "{}: held out ({role}) by dataset-uses.json; only \"ime-quality ab\" may open a release holdout, once",
            place.file_name().unwrap_or_default().display()
        )),
    }
}

/// All of a readable file that is not larger than `limit`.
pub fn limited(root: &Path, path: &Path, limit: u64) -> Result<Vec<u8>> {
    let place = readable(root, path)?;
    let mut bytes = Vec::new();
    fs::File::open(&place)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .map_err(about(&place))?;
    if bytes.len() as u64 > limit {
        return refused(format!("{}: larger than {limit} bytes", place.display()));
    }
    Ok(bytes)
}

/// Where working data may be written. Inside of the repository only `build/` is for
/// that, unless the file is one of `kept`, which the repository keeps.
fn allowed(root: &Path, path: &Path, kept: &[&str]) -> Result<PathBuf> {
    if path.is_symlink() {
        return Err(Error::Unsafe(format!(
            "{}: a link, which could lead anywhere",
            path.display()
        )));
    }
    let place = checked(path)?;
    let root = root.canonicalize().map_err(about(root))?;
    let own = kept.iter().any(|name| place == root.join(name));
    if inside(&place, &root) && !inside(&place, &root.join("build")) && !own {
        return Err(Error::Unsafe(format!(
            "{}: inside of the repository only build/ is for working data",
            place.display()
        )));
    }
    Ok(place)
}

#[allow(dead_code)] // For `ab`, the next part of #141.
pub fn writable(root: &Path, path: &Path) -> Result<PathBuf> {
    let place = allowed(root, path, &[])?;
    if place.exists() && !place.is_file() {
        return Err(Error::Unsafe(format!("{}: not a file", place.display())));
    }
    Ok(place)
}

/// A place where nothing is yet.
pub fn new(root: &Path, path: &Path) -> Result<PathBuf> {
    let place = allowed(root, path, &[])?;
    if place.exists() {
        return Err(Error::Unsafe(format!(
            "{}: exists already and is not overwritten",
            place.display()
        )));
    }
    Ok(place)
}

/// Written beside and then moved, so that nobody sees half of it.
pub fn put(place: &Path, bytes: &[u8]) -> Result<()> {
    let parent = place.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(about(parent))?;
    let mut name = place.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.tmp", std::process::id()));
    let beside = parent.join(name);
    let done = fs::File::create_new(&beside)
        .and_then(|mut file| file.write_all(bytes).and_then(|()| file.sync_all()))
        .and_then(|()| fs::rename(&beside, place));
    if done.is_err() {
        let _ = fs::remove_file(&beside);
    }
    done.map_err(about(place))
}

pub fn write(root: &Path, path: &Path, bytes: &[u8], kept: &[&str]) -> Result<()> {
    put(&allowed(root, path, kept)?, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn working_data_goes_to_build_and_nowhere_else() {
        let root = env::temp_dir().join(format!("ime-quality-paths-{}", std::process::id()));
        fs::create_dir_all(root.join("Data")).unwrap();
        let put = |name: &str, kept: &[&str]| write(&root, &root.join(name), b"x", kept);
        put("build/a/b.json", &[]).unwrap();
        assert_eq!(read(&root.join("build/a/b.json")).unwrap(), b"x");
        assert!(matches!(put("Data/a.json", &[]), Err(Error::Unsafe(_))));
        assert!(matches!(
            put("build/../Data/a.json", &[]),
            Err(Error::Unsafe(_))
        ));
        put("Data/a.json", &["Data/a.json"]).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("Data/a.json"), root.join("build/link")).unwrap();
            assert!(matches!(put("build/link", &[]), Err(Error::Unsafe(_))));
        }
        assert_eq!(fs::read_dir(root.join("Data")).unwrap().count(), 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_held_out_set_is_refused_under_any_name() {
        let root = env::temp_dir().join(format!("ime-quality-held-{}", std::process::id()));
        fs::create_dir_all(root.join("Data/quality")).unwrap();
        let roles = [
            "release",
            "reserve",
            "external",
            "development",
            "regression",
        ];
        let sets: Vec<String> = roles
            .iter()
            .map(|role| {
                fs::write(root.join(format!("{role}.json")), role).unwrap();
                let hash = oreoreime_core::sha256::hex(role.as_bytes());
                format!(r#""{hash}": {{"role": "{role}"}}"#)
            })
            .collect();
        let ledger = format!(r#"{{"sets": {{{}}}}}"#, sets.join(","));
        fs::write(root.join(LEDGER), ledger).unwrap();
        for role in roles {
            let other = root.join(format!("another-name-{role}.tsv"));
            fs::copy(root.join(format!("{role}.json")), &other).unwrap();
            let open = !CLOSED.contains(&role);
            for name in [root.join(format!("{role}.json")), other] {
                assert_eq!(readable(&root, &name).is_ok(), open, "{role}");
                assert_eq!(limited(&root, &name, 99).is_ok(), open, "{role}");
                assert!(compared(&name).is_ok());
            }
        }
        // Without the ledger nobody can say what is held out.
        fs::remove_file(root.join(LEDGER)).unwrap();
        assert!(readable(&root, &root.join("development.json")).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn nothing_is_written_over() {
        let root = env::temp_dir().join(format!("ime-quality-new-{}", std::process::id()));
        fs::create_dir_all(root.join("build/folder")).unwrap();
        fs::write(root.join("build/there"), "x").unwrap();
        assert!(new(&root, &root.join("build/there")).is_err());
        assert!(new(&root, &root.join("build/not-there")).is_ok());
        assert!(writable(&root, &root.join("build/there")).is_ok());
        assert!(writable(&root, &root.join("build/folder")).is_err());
        assert!(writable(&root, &root.join("there")).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn what_applications_keep_is_not_read() {
        let home = env::var_os("HOME").map(PathBuf::from);
        let Some(library) = home.map(|home| home.join("Library")).filter(|l| l.is_dir()) else {
            return;
        };
        assert!(matches!(
            read(&library.join("x.json")),
            Err(Error::Unsafe(_))
        ));
    }
}
