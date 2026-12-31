//! Puts a new app in the place of the installed one so that every step can be
//! taken back. A record on disk says how far it came: whatever stops the
//! exchange, `rollback` of that record restores the app that was there.
//! Registering with the system stays with Scripts/install.sh.
use crate::failure::{Failure, Result};
use crate::options::Options;
use crate::{files, json};
use serde_json::{json, Value};
use std::fs::{self, OpenOptions, Permissions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const APP: &str = "OreoreIME.app";

pub fn run(arguments: &[String]) -> Result<()> {
    let Some((step, rest)) = arguments.split_first() else {
        return Err(Failure::usage("Expected begin, rollback, or commit"));
    };
    let count = if step == "begin" { 4 } else { 1 };
    let paths = Options::parse(rest, &[], &[], count)?.rest;
    let paths: Vec<&Path> = paths.iter().map(Path::new).collect();
    // An exchange is not left half done: it ends, or is taken back, first.
    interruptions::hold();
    match (step.as_str(), &paths[..]) {
        ("begin", [staged, destination, backup, journal]) => {
            begin(&mut Real, staged, destination, backup, journal)
        }
        ("rollback", [journal]) => rollback(&mut Real, journal),
        ("commit", [journal]) => commit(&mut Real, journal),
        _ => Err(Failure::usage("Expected begin, rollback, or commit")),
    }
}

/// What changes the disk, so that the tests can fail or stop at each step.
trait Disk {
    fn rename(&mut self, from: &Path, to: &Path) -> Result<()>;
    fn save(&mut self, journal: &Path, state: &Value) -> Result<()>;
}

struct Real;

impl Disk for Real {
    fn rename(&mut self, from: &Path, to: &Path) -> Result<()> {
        fs::rename(from, to)
            .map_err(|error| format!("{} to {}: {error}", from.display(), to.display()).into())
    }

    /// The record is replaced as a whole, and only its owner can read it.
    fn save(&mut self, journal: &Path, state: &Value) -> Result<()> {
        let temporary = journal.with_extension("tmp");
        let written = || -> std::io::Result<()> {
            match fs::remove_file(&temporary) {
                Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
                _ => {}
            }
            // New, so that nothing is written through a link.
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temporary)?;
            file.set_permissions(Permissions::from_mode(0o600))?;
            file.write_all(json::ascii(json::one_line(state)).trim_end().as_bytes())?;
            file.sync_all()?;
            fs::rename(&temporary, journal)
        };
        written().map_err(|error| format!("{}: {error}", journal.display()).into())
    }
}

fn begin(
    disk: &mut impl Disk,
    staged: &Path,
    destination: &Path,
    backup: &Path,
    journal: &Path,
) -> Result<()> {
    if [staged, destination]
        .iter()
        .any(|path| path.file_name().is_none_or(|name| name != APP))
    {
        return Err("Expected an OreoreIME application bundle".into());
    }
    let had_old = occupied(destination)?;
    if (had_old && fs::symlink_metadata(destination)?.is_symlink())
        || occupied(backup)?
        || occupied(journal)?
        || !occupied(staged)?
        || !fs::symlink_metadata(staged)?.is_dir()
    {
        return Err("Unsafe or occupied installation paths".into());
    }
    let absolute = |path: &Path| files::path_text(&std::path::absolute(path)?);
    let mut state = json!({
        "staged": absolute(staged)?,
        "destination": absolute(destination)?,
        "backup": absolute(backup)?,
        "had_old": had_old,
        "phase": "prepared",
        "new_identity": identity(staged)?,
    });
    if let Some(parent) = backup.parent() {
        files::create_directory(parent)?;
    }
    disk.save(journal, &state)?;
    let mut exchange = || {
        if had_old {
            disk.rename(destination, backup)?;
        }
        interruptions::check()?;
        state["phase"] = "old-moved".into();
        disk.save(journal, &state)?;
        disk.rename(staged, destination)?;
        interruptions::check()?;
        state["phase"] = "installed".into();
        disk.save(journal, &state)?;
        interruptions::check()
    };
    let Err(failure) = exchange() else {
        return Ok(());
    };
    match rollback(disk, journal) {
        Ok(()) => Err(failure),
        Err(second) => Err(format!(
            "{}\nThe previous installation could not be restored: {}",
            failure.message, second.message
        )
        .into()),
    }
}

/// Does nothing without a record, or once it says that the exchange is over, so
/// it can be repeated.
fn rollback(disk: &mut impl Disk, journal: &Path) -> Result<()> {
    if !occupied(journal)? {
        return Ok(());
    }
    let mut state = json::read(journal)?;
    match json::text(&state, "phase")? {
        "committed" | "rolled-back" => return Ok(()),
        "prepared" | "old-moved" | "installed" => {}
        other => return Err(format!("Unknown phase in the recovery record: {other}").into()),
    }
    let destination = PathBuf::from(json::text(&state, "destination")?);
    let backup = PathBuf::from(json::text(&state, "backup")?);
    let had_old = state["had_old"]
        .as_bool()
        .ok_or("The recovery record does not say whether there was an installation")?;
    let kept = occupied(&backup)?;
    if kept || !had_old {
        if occupied(&destination)? {
            if identity(&destination)? != state["new_identity"] {
                return Err(
                    "Installation changed after the transaction; refusing to overwrite it".into(),
                );
            }
            let failed = backup.with_extension("failed");
            if occupied(&failed)? {
                return Err(format!("{}: exists already", failed.display()).into());
            }
            disk.rename(&destination, &failed)?;
        }
        if kept {
            disk.rename(&backup, &destination)?;
        }
    } else if !occupied(&destination)? {
        return Err("Both the previous installation and backup are missing".into());
    }
    state["phase"] = "rolled-back".into();
    disk.save(journal, &state)
}

/// Keeps the new app. The backup stays, but `rollback` no longer uses it.
fn commit(disk: &mut impl Disk, journal: &Path) -> Result<()> {
    let mut state = json::read(journal)?;
    if json::text(&state, "phase")? != "installed" {
        return Err("Only an installed bundle can be committed".into());
    }
    let destination = PathBuf::from(json::text(&state, "destination")?);
    if !occupied(&destination)?
        || !fs::symlink_metadata(&destination)?.is_dir()
        || identity(&destination)? != state["new_identity"]
    {
        return Err(
            "Installed bundle changed before completion; preserving the recovery record".into(),
        );
    }
    state["phase"] = "committed".into();
    disk.save(journal, &state)
}

/// Whether anything is there, a broken link too. Not being able to tell is an error.
fn occupied(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("{}: {error}", path.display()).into()),
    }
}

/// Stays the same when a directory is moved, unlike its path.
fn identity(path: &Path) -> Result<Value> {
    let found = fs::symlink_metadata(path)?;
    Ok(json!([found.dev(), found.ino()]))
}

/// Ctrl-C, the end of the terminal and `kill` wait until a step is over.
mod interruptions {
    use super::*;

    static SEEN: AtomicBool = AtomicBool::new(false);
    const HANGUP: i32 = 1;
    const INTERRUPT: i32 = 2;
    const TERMINATE: i32 = 15;

    extern "C" {
        fn signal(number: i32, handler: extern "C" fn(i32)) -> usize;
    }

    extern "C" fn note(_: i32) {
        SEEN.store(true, Ordering::Relaxed);
    }

    pub fn hold() {
        for number in [HANGUP, INTERRUPT, TERMINATE] {
            // SAFETY: the handler only stores to an atomic, which signals allow.
            unsafe { signal(number, note) };
        }
    }

    pub fn check() -> Result<()> {
        if SEEN.load(Ordering::Relaxed) {
            return Err("Interrupted".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    use std::panic::{catch_unwind, AssertUnwindSafe};

    /// The first operation that this accepts fails, or stops the program there.
    struct Broken<F: FnMut(&Operation) -> bool> {
        at: F,
        how: How,
    }

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum How {
        Fails,
        StopsBefore,
        StopsAfter,
    }

    enum Operation {
        Rename(PathBuf),
        Save(String),
    }

    impl<F: FnMut(&Operation) -> bool> Broken<F> {
        fn act(&mut self, operation: Operation, real: impl FnOnce() -> Result<()>) -> Result<()> {
            if !(self.at)(&operation) {
                return real();
            }
            match self.how {
                How::Fails => Err("fixture failure".into()),
                How::StopsBefore => panic!("fixture stop"),
                How::StopsAfter => {
                    real()?;
                    panic!("fixture stop")
                }
            }
        }
    }

    impl<F: FnMut(&Operation) -> bool> Disk for Broken<F> {
        fn rename(&mut self, from: &Path, to: &Path) -> Result<()> {
            self.act(Operation::Rename(from.into()), || Real.rename(from, to))
        }

        fn save(&mut self, journal: &Path, state: &Value) -> Result<()> {
            let phase = state["phase"].as_str().unwrap().to_string();
            self.act(Operation::Save(phase), || Real.save(journal, state))
        }
    }

    fn failing_save(phase: &'static str) -> impl Disk {
        Broken {
            at: move |operation: &Operation| matches!(operation, Operation::Save(p) if p == phase),
            how: How::Fails,
        }
    }

    fn failing_move(path: PathBuf) -> impl Disk {
        Broken {
            at: move |operation: &Operation| matches!(operation, Operation::Rename(p) if *p == path),
            how: How::Fails,
        }
    }

    struct Fixture {
        folder: Folder,
        staged: PathBuf,
        destination: PathBuf,
        backup: PathBuf,
        failed: PathBuf,
        journal: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let folder = Folder::new();
            folder.write("stage/OreoreIME.app/version", "new");
            folder.write("Input Methods/OreoreIME.app/version", "old");
            Self {
                staged: folder.path("stage/OreoreIME.app"),
                destination: folder.path("Input Methods/OreoreIME.app"),
                backup: folder.path("backups/previous.backup"),
                failed: folder.path("backups/previous.failed"),
                journal: folder.path("journal.json"),
                folder,
            }
        }

        fn first_install() -> Self {
            let fixture = Self::new();
            fs::remove_dir_all(&fixture.destination).unwrap();
            fixture
        }

        fn begin_on(&self, disk: &mut impl Disk) -> Result<()> {
            begin(
                disk,
                &self.staged,
                &self.destination,
                &self.backup,
                &self.journal,
            )
        }

        fn begin(&self) {
            self.begin_on(&mut Real).unwrap();
        }

        fn rollback(&self) -> Result<()> {
            rollback(&mut Real, &self.journal)
        }

        fn commit(&self) -> Result<()> {
            commit(&mut Real, &self.journal)
        }

        fn phase(&self) -> String {
            let state = json::read(&self.journal).unwrap();
            state["phase"].as_str().unwrap().into()
        }

        /// Moves what is at a path aside, as something else would.
        fn away(&self, path: &Path, extension: &str) -> PathBuf {
            let to = path.with_extension(extension);
            fs::rename(path, &to).unwrap();
            to
        }
    }

    fn version(app: &Path) -> String {
        fs::read_to_string(app.join("version")).unwrap_or_else(|_| "none".into())
    }

    fn put(app: &Path, version: &str) {
        fs::create_dir(app).unwrap();
        fs::write(app.join("version"), version).unwrap();
    }

    fn link(to: &Path, at: &Path) {
        std::os::unix::fs::symlink(to, at).unwrap();
    }

    #[test]
    fn a_registration_failure_restores_the_old_app() {
        let f = Fixture::new();
        f.begin();
        assert_eq!(version(&f.destination), "new");
        assert_eq!(version(&f.backup), "old");
        for _ in 0..2 {
            f.rollback().unwrap();
            assert_eq!(version(&f.destination), "old");
            assert_eq!(version(&f.failed), "new");
            assert_eq!(f.phase(), "rolled-back");
        }
    }

    #[test]
    fn a_commit_keeps_the_backup_and_ends_the_transaction() {
        let f = Fixture::new();
        f.begin();
        f.commit().unwrap();
        f.rollback().unwrap();
        assert_eq!(version(&f.destination), "new");
        assert_eq!(version(&f.backup), "old");
        assert!(f.commit().is_err());
        assert_eq!(f.phase(), "committed");
    }

    #[test]
    fn each_failing_move_leaves_the_old_app_in_place() {
        for name in ["Input Methods/OreoreIME.app", "stage/OreoreIME.app"] {
            let f = Fixture::new();
            assert!(f.begin_on(&mut failing_move(f.folder.path(name))).is_err());
            assert_eq!(version(&f.destination), "old", "{name}");
            assert_eq!(version(&f.staged), "new", "{name}");
            assert!(!f.backup.exists());
            assert_eq!(f.phase(), "rolled-back");
        }
    }

    #[test]
    fn each_failing_record_leaves_the_old_app_in_place() {
        for phase in ["prepared", "old-moved", "installed"] {
            let f = Fixture::new();
            assert!(f.begin_on(&mut failing_save(phase)).is_err());
            assert_eq!(version(&f.destination), "old", "{phase}");
            assert!(!f.backup.exists());
            let new = if phase == "installed" {
                &f.failed
            } else {
                &f.staged
            };
            assert_eq!(version(new), "new", "{phase}");
        }
    }

    #[test]
    fn a_failed_first_install_leaves_no_app() {
        let f = Fixture::first_install();
        f.begin();
        f.rollback().unwrap();
        assert!(!f.destination.exists());
        assert_eq!(version(&f.failed), "new");
    }

    /// As with `kill -9` or a power failure, where nothing is tidied up.
    #[test]
    fn whatever_step_is_the_last_the_old_app_can_be_restored() {
        let stopped = |fixture: &Fixture, count: usize, how: How, back: bool| {
            let mut left = count;
            let mut disk = Broken {
                at: |_: &Operation| {
                    left = left.wrapping_sub(1);
                    left == usize::MAX
                },
                how,
            };
            catch_unwind(AssertUnwindSafe(|| {
                if back {
                    rollback(&mut disk, &fixture.journal).unwrap()
                } else {
                    fixture.begin_on(&mut disk).unwrap()
                }
            }))
            .is_err()
        };
        for old in [true, false] {
            let expected = if old { "old" } else { "none" };
            let fixture = || {
                if old {
                    Fixture::new()
                } else {
                    Fixture::first_install()
                }
            };
            // Three records, and one move or two.
            let steps = if old { 5 } else { 4 };
            for how in [How::StopsBefore, How::StopsAfter] {
                for step in 0..=steps {
                    let f = fixture();
                    assert_eq!(stopped(&f, step, how, false), step < steps);
                    for _ in 0..2 {
                        f.rollback().unwrap();
                        assert_eq!(version(&f.destination), expected, "{how:?} {step}");
                    }
                    assert!(!f.backup.exists());
                    let new = [&f.staged, &f.failed].map(|path| version(path) == "new");
                    assert!(new[0] != new[1], "{how:?} {step}");
                }
                // The recovery may be stopped as well.
                let steps = if old { 3 } else { 2 };
                for step in 0..=steps {
                    let f = fixture();
                    f.begin();
                    assert_eq!(stopped(&f, step, how, true), step < steps);
                    f.rollback().unwrap();
                    assert_eq!(version(&f.destination), expected, "{how:?} {step}");
                    assert_eq!(version(&f.failed), "new");
                    assert_eq!(f.phase(), "rolled-back");
                }
            }
        }
    }

    #[test]
    fn a_record_of_an_earlier_version_is_understood() {
        let f = Fixture::new();
        fs::create_dir(f.backup.parent().unwrap()).unwrap();
        fs::rename(&f.destination, &f.backup).unwrap();
        let record = json!({"staged": f.staged, "destination": f.destination, "backup": f.backup, "had_old": true, "phase": "prepared"});
        fs::write(&f.journal, record.to_string()).unwrap();
        f.rollback().unwrap();
        assert_eq!(version(&f.destination), "old");
    }

    #[test]
    fn nothing_that_is_there_is_overwritten() {
        let f = Fixture::new();
        fs::create_dir_all(&f.backup).unwrap();
        assert!(f.begin_on(&mut Real).is_err());
        fs::remove_dir(&f.backup).unwrap();
        link(&f.folder.path("nowhere"), &f.backup);
        assert!(f.begin_on(&mut Real).is_err());
        fs::remove_file(&f.backup).unwrap();
        fs::write(&f.journal, "{}").unwrap();
        assert!(f.begin_on(&mut Real).is_err());
        assert_eq!(f.folder.read("journal.json"), "{}");
        assert_eq!(version(&f.destination), "old");
        assert_eq!(version(&f.staged), "new");
    }

    #[test]
    fn only_the_app_itself_is_exchanged() {
        let f = Fixture::new();
        let other = f.folder.path("Other.app");
        put(&other, "other");
        let start = |staged: &Path, destination: &Path| {
            begin(&mut Real, staged, destination, &f.backup, &f.journal)
        };
        assert!(start(&other, &f.destination).is_err());
        assert!(start(&f.staged, &other).is_err());
        assert!(start(&f.folder.path("none/OreoreIME.app"), &f.destination).is_err());
        f.folder.write("file/OreoreIME.app", "");
        assert!(start(&f.folder.path("file/OreoreIME.app"), &f.destination).is_err());
        fs::create_dir(f.folder.path("link")).unwrap();
        link(&f.staged, &f.folder.path("link/OreoreIME.app"));
        assert!(start(&f.folder.path("link/OreoreIME.app"), &f.destination).is_err());
        assert_eq!(version(&f.destination), "old");
        assert!(!f.journal.exists());
    }

    #[test]
    fn a_link_in_place_of_the_app_is_refused_and_its_target_kept() {
        let f = Fixture::new();
        let old = f.away(&f.destination, "other");
        for target in [&old, &f.folder.path("nowhere")] {
            link(target, &f.destination);
            assert!(f.begin_on(&mut Real).is_err());
            fs::remove_file(&f.destination).unwrap();
        }
        assert_eq!(version(&old), "old");
        assert!(f.staged.exists());
    }

    #[test]
    fn a_rollback_does_not_overwrite_another_installation() {
        let f = Fixture::new();
        f.begin();
        let new = f.away(&f.destination, "other");
        put(&f.destination, "someone-else");
        assert!(f.rollback().is_err());
        assert_eq!(version(&f.destination), "someone-else");
        // Not even through a link to the app of this transaction.
        fs::remove_dir_all(&f.destination).unwrap();
        link(&new, &f.destination);
        assert!(f.rollback().is_err());
        assert_eq!(version(&f.backup), "old");
        assert_eq!(f.phase(), "installed");
    }

    #[test]
    fn a_failed_commit_can_still_be_taken_back() {
        let f = Fixture::new();
        f.begin();
        assert!(commit(&mut failing_save("committed"), &f.journal).is_err());
        f.rollback().unwrap();
        assert_eq!(version(&f.destination), "old");
    }

    #[test]
    fn a_missing_or_replaced_app_is_not_committed() {
        let f = Fixture::new();
        f.begin();
        let new = f.away(&f.destination, "other");
        assert!(f.commit().is_err());
        put(&f.destination, "another-installation");
        assert!(f.commit().is_err());
        f.away(&f.destination, "replaced");
        link(&new, &f.destination);
        assert!(f.commit().is_err());
        assert_eq!(f.phase(), "installed");
        assert_eq!(version(&f.backup), "old");
    }

    #[test]
    fn a_failing_recovery_keeps_the_backup_and_can_be_repeated() {
        let f = Fixture::new();
        f.begin();
        assert!(rollback(&mut failing_move(f.backup.clone()), &f.journal).is_err());
        assert_eq!(version(&f.backup), "old");
        assert_eq!(version(&f.failed), "new");
        f.rollback().unwrap();
        assert_eq!(version(&f.destination), "old");
    }

    #[test]
    fn an_app_that_failed_before_is_never_overwritten() {
        let f = Fixture::new();
        f.begin();
        put(&f.failed, "previous-failure");
        assert!(f.rollback().is_err());
        assert_eq!(version(&f.failed), "previous-failure");
        assert_eq!(version(&f.destination), "new");
        assert_eq!(version(&f.backup), "old");
    }

    #[test]
    fn a_damaged_record_moves_nothing() {
        let f = Fixture::new();
        f.begin();
        let good = f.folder.read("journal.json");
        let without = |field: &str| {
            let mut state: Value = serde_json::from_str(&good).unwrap();
            state.as_object_mut().unwrap().remove(field);
            state.to_string()
        };
        let damaged = [
            String::new(),
            "{broken".into(),
            "[]".into(),
            good[..good.len() - 1].into(),
            good.replace("\"installed\"", "\"other\""),
            good.replace("\"had_old\": true", "\"had_old\": 1"),
            without("phase"),
            without("destination"),
            without("backup"),
            without("had_old"),
            without("new_identity"),
        ];
        for record in damaged {
            assert_ne!(record, good);
            fs::write(&f.journal, &record).unwrap();
            assert!(f.rollback().is_err(), "{record}");
            assert_eq!(version(&f.destination), "new");
            assert_eq!(version(&f.backup), "old");
        }
    }

    #[test]
    fn success_is_not_claimed_when_both_apps_are_missing() {
        let f = Fixture::new();
        f.begin();
        f.away(&f.destination, "other");
        f.away(&f.backup, "elsewhere");
        assert!(f.rollback().is_err());
        assert_eq!(f.phase(), "installed");
    }

    #[test]
    fn the_record_is_private_and_never_written_through_a_link() {
        let f = Fixture::new();
        let temporary = f.journal.with_extension("tmp");
        f.folder.write("precious", "kept");
        link(&f.folder.path("precious"), &temporary);
        f.begin();
        let mode = fs::symlink_metadata(&f.journal).unwrap().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(f.folder.read("precious"), "kept");
        assert!(!occupied(&temporary).unwrap());
    }

    #[test]
    fn the_steps_need_exactly_their_paths() {
        for wrong in [
            &[][..],
            &["other"],
            &["begin", "a", "b", "c"],
            &["rollback"],
            &["commit", "a", "b"],
        ] {
            let found = run(&crate::testing::arguments(wrong)).err().unwrap();
            assert_eq!(found.code, 2, "{wrong:?}");
        }
    }
}
