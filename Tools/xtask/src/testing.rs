//! What several tests need: a temporary directory and the repository itself.
use crate::files::Temporary;
use std::fs;
use std::path::{Path, PathBuf};

pub struct Folder(Temporary);

impl Folder {
    pub fn new() -> Self {
        Self(Temporary::new().unwrap())
    }

    pub fn root(&self) -> &Path {
        self.0.root()
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.root().join(name)
    }

    pub fn write(&self, name: &str, contents: impl AsRef<[u8]>) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    pub fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap()
    }

    /// Copies files of the repository to the same places.
    pub fn take(&self, names: &[&str]) {
        for name in names {
            self.write(name, fs::read(repository().join(name)).unwrap());
        }
    }

    /// Changes the first occurrence, which has to be there.
    pub fn replace(&self, name: &str, old: &str, new: &str) {
        let text = self.read(name);
        assert!(text.contains(old), "{name}: {old}");
        self.write(name, text.replacen(old, new, 1));
    }
}

pub fn repository() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .canonicalize()
        .unwrap()
}

pub fn arguments(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|text| text.to_string()).collect()
}
