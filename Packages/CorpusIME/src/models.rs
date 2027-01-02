//! Cost tables read in place: the connection matrix and the word associations.
use crate::mapped::{MappedFile, RowIndex};
use std::path::Path;

pub(crate) struct MappedMatrix(MappedFile);
impl MappedMatrix {
    pub(crate) fn open(path: &Path) -> Result<Self, String> {
        let file = MappedFile::open(path)?;
        if file.bytes().len() < 4 {
            return Err("Truncated matrix".into());
        }
        Ok(Self(file))
    }
    pub(crate) fn length(&self) -> usize {
        self.0.bytes().len()
    }
    pub(crate) fn u16(&self, offset: usize) -> u16 {
        let bytes = self.0.bytes();
        u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
    }
    pub(crate) fn cost(&self, index: usize) -> f64 {
        self.u16(4 + index * 2) as i16 as f64 / 700.0
    }
}

pub(crate) struct WordModel {
    pub(crate) file: MappedFile,
    pub(crate) words: usize,
    pub(crate) pairs: RowIndex,
    pub(crate) total: f64,
}
impl WordModel {
    pub(crate) fn open(path: &Path) -> Result<Self, String> {
        let file = MappedFile::open(path)?;
        let bytes = file.bytes();
        if bytes.len() < 16 || &bytes[..8] != b"OREWORD5" {
            return Err("Invalid word model".into());
        }
        let n = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let k = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        if n > 2_000_000 || k > 20_000_000 || bytes.len() != 16 + 4 * n + 12 * k {
            return Err("Invalid word model size".into());
        }
        let total = (0..n).map(|word| Self::stored(bytes, word)).sum::<f64>();
        if total == 0.0 {
            return Err("Empty word model".into());
        }
        let pairs = RowIndex::new(&file, 16 + 4 * n, k, |key, count| {
            key >> 32 < n as u64 && (key & 0xffffffff) < n as u64 && count != 0
        })?;
        Ok(Self {
            file,
            words: n,
            pairs,
            total,
        })
    }
    pub(crate) fn stored(bytes: &[u8], word: usize) -> f64 {
        let at = 16 + 4 * word;
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as f64
    }
    pub(crate) fn count(&self, word: u32) -> f64 {
        if (word as usize) < self.words {
            Self::stored(self.file.bytes(), word as usize)
        } else {
            0.0
        }
    }
    pub(crate) fn cost(&self, a: u32, b: u32) -> f64 {
        self.cost_without(a, b, 0.0)
    }
    /// The same as if the pair had been found LESS times fewer, but never less than
    /// none: for a sentence that the model learned from, what the others say (#137).
    pub(crate) fn cost_without(&self, a: u32, b: u32, less: f64) -> f64 {
        if a == 0 || b == 0 {
            return 0.0;
        }
        let (ca, cb) = (self.count(a), self.count(b));
        if ca == 0.0 || cb == 0.0 {
            return 0.0;
        }
        let pair = self
            .pairs
            .get(&self.file, (a as u64) << 32 | b as u64)
            .unwrap_or(0) as f64;
        let pair = (pair - less).max(0.0);
        -((pair * self.total / cb + 20.0) / (ca + 20.0))
            .ln()
            .clamp(-5.0, 8.0)
    }
}
