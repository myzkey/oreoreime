//! The Python that is left (#130). What is added fails here, and what is gone
//! has to leave the list, so that the list only gets shorter.
use crate::failure::Result;
use crate::files;
use crate::options::Options;
use std::collections::BTreeSet;
use std::path::Path;

const LIST: &str = "Tools/xtask/python-files.txt";

pub fn run(root: &Path, arguments: &[String]) -> Result<()> {
    Options::parse(arguments, &[], &[], 0)?;
    let list = files::read(&root.join(LIST))?;
    let mut python = BTreeSet::new();
    for name in files::of_repository(root)? {
        if name.ends_with(".py") || is_script(&root.join(&name)) {
            python.insert(name);
        }
    }
    let problems = problems(&list, &python);
    if !problems.is_empty() {
        return Err(problems.join("\n").into());
    }
    println!("Python files left: {}, none new", python.len());
    Ok(())
}

/// Python under another name, by its first line.
fn is_script(path: &Path) -> bool {
    use std::io::Read;
    let mut start = Vec::new();
    let read = std::fs::File::open(path).and_then(|file| file.take(128).read_to_end(&mut start));
    let first = start
        .split(|byte| *byte == b'\n')
        .next()
        .unwrap_or_default();
    read.is_ok() && first.starts_with(b"#!") && String::from_utf8_lossy(first).contains("python")
}

fn problems(list: &str, python: &BTreeSet<String>) -> Vec<String> {
    let listed: BTreeSet<&str> = list
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    let new = python
        .iter()
        .filter(|name| !listed.contains(name.as_str()))
        .map(|name| format!("{name}: new Python. Write it in Rust, see #130"));
    let gone = listed
        .iter()
        .filter(|name| !python.contains(**name))
        .map(|name| format!("{name}: gone. Remove it from {LIST}"));
    new.chain(gone).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{repository, Folder};

    #[test]
    fn the_list_is_what_is_left() {
        run(&repository(), &[]).unwrap();
    }

    #[test]
    fn new_and_gone_files_are_found() {
        let python = ["a.py", "b/c.py"].map(String::from).into();
        assert!(problems("# why\n\nb/c.py\na.py\n", &python).is_empty());
        assert_eq!(problems("a.py\n", &python).len(), 1);
        assert_eq!(problems("a.py\nb/c.py\nd.py\n", &python).len(), 1);
        assert_eq!(problems("", &python).len(), 2);
    }

    #[test]
    fn python_under_another_name_is_found() {
        let folder = Folder::new();
        folder.write("a", "#!/usr/bin/env python3\nprint()\n");
        folder.write("b", "#!/bin/zsh\npython3 a\n");
        assert!(is_script(&folder.path("a")));
        assert!(!is_script(&folder.path("b")));
        assert!(!is_script(&folder.path("none")));
    }

    #[test]
    fn new_files_count_before_they_are_committed() {
        let folder = Folder::new();
        let git = |arguments: &[&str]| {
            files::output(
                std::process::Command::new("git")
                    .current_dir(folder.root())
                    .args(arguments),
            )
            .unwrap()
        };
        git(&["init", "--quiet"]);
        folder.write(LIST, "");
        folder.write(".gitignore", "build/\n");
        folder.write("build/a.py", "");
        run(folder.root(), &[]).unwrap();
        folder.write("Scripts/new.py", "");
        assert!(run(folder.root(), &[]).is_err());
        folder.write(LIST, "Scripts/new.py\n");
        run(folder.root(), &[]).unwrap();
        git(&["add", "."]);
        std::fs::remove_file(folder.path("Scripts/new.py")).unwrap();
        assert!(run(folder.root(), &[]).is_err());
    }
}
