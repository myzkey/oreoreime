//! Files, directories and the commands of the system.
use crate::failure::{Failure, Result};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

fn at(path: &Path) -> impl Fn(std::io::Error) -> Failure + '_ {
    move |error| Failure::from(format!("{}: {error}", path.display()))
}

pub fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).map_err(at(path))
}

pub fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).map_err(at(path))
}

pub fn write(path: &Path, contents: impl AsRef<[u8]>) -> Result<()> {
    fs::write(path, contents).map_err(at(path))
}

/// The contents only: what is copied may be read-only where it comes from.
pub fn copy(from: &Path, to: &Path) -> Result<()> {
    write(to, read_bytes(from)?)
}

pub fn create_directory(path: &Path) -> Result<()> {
    fs::create_dir_all(path).map_err(at(path))
}

pub fn sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path).map_err(at(path))?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let read = file.read(&mut buffer).map_err(at(path))?;
        if read == 0 {
            return Ok(crate::text::hex(&hash.finalize()));
        }
        hash.update(&buffer[..read]);
    }
}

/// Everything below a directory, sorted. Links to directories are listed, not
/// followed. A directory that does not exist holds nothing.
pub fn below(directory: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut waiting = vec![directory.to_path_buf()];
    while let Some(next) = waiting.pop() {
        if !next.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&next).map_err(at(&next))? {
            let entry = entry.map_err(at(&next))?;
            if entry.file_type().map_err(at(&next))?.is_dir() {
                waiting.push(entry.path());
            }
            found.push(entry.path());
        }
    }
    found.sort();
    Ok(found)
}

/// A path below the root, with `/` on every system.
pub fn name_in(root: &Path, path: &Path) -> Result<String> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| Failure::from(format!("{}: not in the repository", path.display())))?;
    let parts: Option<Vec<&str>> = relative.iter().map(|part| part.to_str()).collect();
    parts
        .map(|parts| parts.join("/"))
        .ok_or_else(|| Failure::from(format!("{}: not UTF-8", path.display())))
}

pub fn path_text(path: &Path) -> Result<String> {
    path.to_str()
        .map(str::to_string)
        .ok_or_else(|| Failure::from(format!("{}: not UTF-8", path.display())))
}

/// What a command prints. Its own messages go to the standard error.
pub fn output(command: &mut Command) -> Result<String> {
    let name = command.get_program().to_string_lossy().into_owned();
    String::from_utf8(output_bytes(command)?)
        .map_err(|_| format!("{name}: the output is not UTF-8").into())
}

pub fn output_bytes(command: &mut Command) -> Result<Vec<u8>> {
    let name = command.get_program().to_string_lossy().into_owned();
    let done = command
        .stderr(std::process::Stdio::inherit())
        .output()
        .map_err(|error| Failure::from(format!("{name}: {error}")))?;
    if !done.status.success() {
        return Err(format!("{name} failed: {}", done.status).into());
    }
    Ok(done.stdout)
}

pub fn succeed(command: &mut Command) -> Result<()> {
    let name = command.get_program().to_string_lossy().into_owned();
    let status = command
        .status()
        .map_err(|error| Failure::from(format!("{name}: {error}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{name} failed: {status}").into())
    }
}

/// Ends the command when it takes longer. Its output has to go elsewhere than to
/// a pipe, which nobody reads meanwhile.
pub fn within(limit: Duration, command: &mut Command) -> Result<ExitStatus> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut running = command
        .spawn()
        .map_err(|error| Failure::from(format!("{name}: {error}")))?;
    let started = Instant::now();
    loop {
        if let Some(status) = running.try_wait()? {
            return Ok(status);
        }
        if started.elapsed() > limit {
            running.kill()?;
            running.wait()?;
            return Err(format!("{name}: no end after {} seconds", limit.as_secs()).into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// What a command prints for this input.
pub fn answer(command: &mut Command, input: &str) -> Result<String> {
    let folder = Temporary::new()?;
    let file = folder.root().join("input");
    write(&file, input)?;
    output(command.stdin(Stdio::from(File::open(&file).map_err(at(&file))?)))
}

#[cfg(unix)]
fn private_directory(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(path)
}

/// Windows gives what is in the temporary directory to its user alone.
#[cfg(not(unix))]
fn private_directory(path: &Path) -> std::io::Result<()> {
    fs::create_dir(path)
}

/// A directory for this user only, which goes with everything in it.
pub struct Temporary(PathBuf);

impl Temporary {
    pub fn new() -> Result<Self> {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("xtask-{}-{number}", std::process::id()));
        // Fails where something is already, so nobody can have prepared it.
        private_directory(&path).map_err(at(&path))?;
        // Swift and the linker of Windows do not know the form that it resolves to.
        let resolved = if cfg!(windows) {
            path
        } else {
            path.canonicalize().map_err(at(&path))?
        };
        Ok(Self(resolved))
    }

    pub fn root(&self) -> &Path {
        &self.0
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The files of the repository, with new ones that Git does not know yet and
/// without those it ignores.
pub fn of_repository(root: &Path) -> Result<Vec<String>> {
    let names = output(Command::new("git").current_dir(root).args([
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ]))?;
    let mut names: Vec<String> = names
        .split('\0')
        .filter(|name| !name.is_empty() && root.join(name).symlink_metadata().is_ok())
        .map(str::to_string)
        .collect();
    names.sort();
    names.dedup();
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn hashes_are_sha256() {
        let folder = Folder::new();
        folder.write("empty", "");
        folder.write("abc", "abc");
        assert_eq!(
            sha256(&folder.path("empty")).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256(&folder.path("abc")).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(sha256(&folder.path("none")).is_err());
    }

    #[test]
    fn a_failing_command_is_an_error() {
        assert_eq!(output(Command::new("echo").arg("a")).unwrap(), "a\n");
        assert!(output(&mut Command::new("false")).is_err());
        assert!(succeed(&mut Command::new("false")).is_err());
        assert!(succeed(&mut Command::new("no-such-command")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_command_ends_in_time_or_is_ended() {
        let limit = Duration::from_millis(100);
        assert!(within(limit, Command::new("sleep").arg("60")).is_err());
        assert!(!within(Duration::from_secs(60), &mut Command::new("false"))
            .unwrap()
            .success());
        assert_eq!(answer(&mut Command::new("cat"), "a\n").unwrap(), "a\n");
    }

    #[test]
    fn temporary_directories_are_private_and_go_away() {
        let folder = Temporary::new().unwrap();
        let path = folder.root().to_path_buf();
        write(&path.join("a"), "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o700);
        }
        drop(folder);
        assert!(!path.exists());
    }
}
