//! `matrix.bin`: what it costs for one word to follow another. Two counts of 16
//! bits, then a signed 16-bit cost for each pair, those of one following word
//! together. The same file as the conversion's own dictionary uses (982 MiB), so
//! it is mapped once and shared, never read into memory.
use super::{check_size, u16_at, MorphologyError, Result};
use crate::mapped::MappedFile;
use std::{fs, path::Path};

pub const NAME: &str = "matrix.bin";
const HEADER: usize = 4;
const LARGEST: u64 = 2 << 30;

pub struct Matrix {
    file: MappedFile,
    /// Right context IDs of the word before, left context IDs of the word after.
    before: usize,
    after: usize,
}

impl Matrix {
    pub fn open(path: &Path) -> Result<Self> {
        let directory = path.parent().unwrap_or(Path::new(""));
        let name = path
            .file_name()
            .ok_or_else(|| MorphologyError::Missing(NAME.into()))?;
        check_size(directory, &name.to_string_lossy(), LARGEST)?;
        let file = MappedFile::open(path).map_err(|_| MorphologyError::Missing(NAME.into()))?;
        let bytes = file.bytes();
        let count = |offset| u16_at(bytes, offset).unwrap_or(0) as usize;
        let (before, after) = (count(0), count(2));
        if before == 0 || after == 0 || bytes.len() != HEADER + 2 * before * after {
            return Err(MorphologyError::Corrupt("matrix.bin: size".into()));
        }
        Ok(Self {
            file,
            before,
            after,
        })
    }

    /// The `matrix.bin` of another folder, in place of the one in `directory`,
    /// so that the system keeps its pages once. Both manifests must give the
    /// same SHA-256 for it; the file itself is not hashed here.
    pub fn open_same(directory: &Path, other: &Path) -> Result<Self> {
        let recorded = |folder: &Path| -> Result<String> {
            let bytes = super::read_small(folder, "manifest.json")?;
            serde_json::from_slice::<serde_json::Value>(&bytes)
                .ok()
                .and_then(|m| Some(m["artifacts"][NAME]["sha256"].as_str()?.to_owned()))
                .ok_or_else(|| MorphologyError::Corrupt("manifest.json: no matrix.bin".into()))
        };
        if recorded(directory)? != recorded(other)? {
            return Err(MorphologyError::Mismatch(
                "the folders have different matrix.bin files".into(),
            ));
        }
        let path = fs::canonicalize(other.join(NAME))
            .map_err(|_| MorphologyError::Missing(NAME.into()))?;
        Self::open(&path)
    }

    pub fn shape(&self) -> (usize, usize) {
        (self.before, self.after)
    }

    /// The costs of a word with this left context ID after each other word.
    pub fn after(&self, left: u16) -> Option<Costs<'_>> {
        let start = HEADER + 2 * self.before * left as usize;
        if left as usize >= self.after {
            return None;
        }
        let row = self.file.bytes().get(start..start + 2 * self.before)?;
        Some(Costs(row))
    }
}

pub struct Costs<'a>(&'a [u8]);
impl Costs<'_> {
    pub fn get(&self, right: u16) -> Option<i64> {
        Some(u16_at(self.0, 2 * right as usize)? as i16 as i64)
    }
}
