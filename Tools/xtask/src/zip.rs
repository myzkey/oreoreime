//! Archives, read with the unzip of the system. It checks what it unpacks.
use crate::failure::{Failure, Result};
use crate::files;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};

fn unzip(archive: &Path, entry: &str) -> Command {
    let mut command = Command::new("unzip");
    command.arg("-p").arg(archive).arg(entry);
    command
}

pub fn read(archive: &Path, entry: &str) -> Result<Vec<u8>> {
    files::output_bytes(&mut unzip(archive, entry))
}

/// The names of the entries, as the archive has them.
pub fn names(archive: &Path) -> Result<Vec<String>> {
    let mut command = Command::new("unzip");
    let listed = files::output(command.arg("-Z1").arg(archive))?;
    Ok(listed.lines().map(str::to_string).collect())
}

/// A file that is too large to keep, written to a new file.
pub fn unpack(archive: &Path, entry: &str, to: &Path) -> Result<()> {
    let file = std::fs::File::create_new(to)
        .map_err(|error| Failure::from(format!("{}: {error}", to.display())))?;
    files::succeed(unzip(archive, entry).stdout(file))
}

/// The lines of a file that is too large to keep, without their ends.
pub fn lines(archive: &Path, entry: &str, mut each: impl FnMut(&str) -> Result<()>) -> Result<()> {
    let mut running = unzip(archive, entry).stdout(Stdio::piped()).spawn()?;
    let mut read = || {
        let mut output = BufReader::new(running.stdout.take().ok_or("unzip has no output")?);
        let mut line = String::new();
        while output.read_line(&mut line)? > 0 {
            each(line.trim_end_matches(['\r', '\n']))?;
            line.clear();
        }
        Ok(())
    };
    // The pipe is closed by now, so unzip ends even after an error.
    let found: Result<()> = read();
    let status = running.wait()?;
    found?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{}: unzip failed: {status}", archive.display()).into())
    }
}

/// The day an entry was last changed, as the list at the end of an archive says it.
pub fn day(archive: &[u8], entry: &str) -> Result<String> {
    let number = |at: usize, size: usize| -> Option<usize> {
        let bytes = archive.get(at..at.checked_add(size)?)?;
        Some(
            bytes
                .iter()
                .rev()
                .fold(0, |sum, byte| sum << 8 | usize::from(*byte)),
        )
    };
    let find = || {
        let end = archive
            .windows(4)
            .rposition(|bytes| bytes == b"PK\x05\x06")?;
        let mut at = number(end + 16, 4)?;
        for _ in 0..number(end + 10, 2)? {
            if archive.get(at..at + 4)? != b"PK\x01\x02" {
                return None;
            }
            let length = number(at + 28, 2)?;
            if archive.get(at + 46..at + 46 + length)? == entry.as_bytes() {
                return number(at + 14, 2);
            }
            at += 46 + length + number(at + 30, 2)? + number(at + 32, 2)?;
        }
        None
    };
    let day = find().ok_or_else(|| Failure::from(format!("No {entry} in the archive")))?;
    let (year, month) = (1980 + (day >> 9), day >> 5 & 15);
    Ok(format!("{year:04}-{month:02}-{:02}", day & 31))
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn files_of_an_archive_are_read() {
        let folder = Folder::new();
        folder.write("a.txt", "か\r\nb\n\nc");
        folder.write("dir/b.txt", "b");
        let zip = |arguments: &[&str]| {
            let mut command = Command::new("zip");
            files::succeed(command.current_dir(folder.root()).arg("-q").args(arguments)).unwrap();
        };
        let touch = |name: &str, time: &str| {
            let mut command = Command::new("touch");
            files::succeed(command.args(["-t", time]).arg(folder.path(name))).unwrap();
        };
        touch("a.txt", "202612220900");
        touch("dir/b.txt", "199901310900");
        zip(&["a.zip", "dir/b.txt", "a.txt"]);
        let archive = folder.path("a.zip");
        assert_eq!(read(&archive, "dir/b.txt").unwrap(), b"b");
        assert!(read(&archive, "none").is_err());
        let mut found = Vec::new();
        lines(&archive, "a.txt", |line| {
            found.push(line.to_string());
            Ok(())
        })
        .unwrap();
        assert_eq!(found, ["か", "b", "", "c"]);
        assert!(lines(&archive, "none", |_| Ok(())).is_err());
        assert!(lines(&archive, "a.txt", |_| Err("stop".into())).is_err());
        assert_eq!(names(&archive).unwrap(), ["dir/b.txt", "a.txt"]);
        let unpacked = folder.path("b");
        unpack(&archive, "dir/b.txt", &unpacked).unwrap();
        assert_eq!(files::read(&unpacked).unwrap(), "b");
        assert!(unpack(&archive, "dir/b.txt", &unpacked).is_err());
        assert!(unpack(&archive, "none", &folder.path("c")).is_err());
        let bytes = files::read_bytes(&archive).unwrap();
        assert_eq!(day(&bytes, "a.txt").unwrap(), "2026-12-22");
        assert_eq!(day(&bytes, "dir/b.txt").unwrap(), "1999-01-31");
        assert!(day(&bytes, "none").is_err());
        assert!(day(&bytes[..bytes.len() - 30], "a.txt").is_err());
        assert!(day(b"", "a.txt").is_err());
    }
}
