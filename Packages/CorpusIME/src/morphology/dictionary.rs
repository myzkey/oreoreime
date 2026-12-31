//! `sys.dic` and `unk.dic`: words, their costs and their features.
//!
//! A header of 72 bytes (ten numbers and the charset), a double array from the
//! bytes of a word to its entries, the entries (16 bytes each), and the features
//! (texts that end with NUL).
use super::{check_size, is_utf8, u16_at, u32_at, MorphologyError, Result};
use crate::mapped::MappedFile;
use std::path::Path;

const HEADER: usize = 72;
const MAGIC: u32 = 0xef71_8f77;
const VERSION: u32 = 102;
const UNIT: usize = 8;
const ENTRY: usize = 16;

/// The entries of one spelling: the first, and how many.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entries {
    first: u32,
    count: u32,
}
impl Entries {
    pub fn numbers(self) -> std::ops::Range<u32> {
        self.first..self.first + self.count
    }
}

pub struct Entry {
    pub left: u16,
    pub right: u16,
    pub cost: i16,
    pub feature: u32,
}

pub struct Dictionary {
    file: MappedFile,
    name: &'static str,
    units: usize,
    entries: usize,
    /// Where the features start.
    features: usize,
    contexts: (usize, usize),
}

impl Dictionary {
    /// `kind` is 0 for the words of the language and 2 for unknown words.
    pub fn map(directory: &Path, name: &'static str, kind: u32, largest: u64) -> Result<Self> {
        check_size(directory, name, largest)?;
        let file = MappedFile::open(&directory.join(name))
            .map_err(|_| MorphologyError::Missing(name.into()))?;
        let corrupt = |what: &str| MorphologyError::Corrupt(format!("{name}: {what}"));
        let bytes = file.bytes();
        if bytes.len() < HEADER {
            return Err(corrupt("cut short"));
        }
        let number = |place: usize| u32_at(bytes, 4 * place).unwrap_or(0);
        if number(0) ^ MAGIC != bytes.len() as u32 || bytes.len() > u32::MAX as usize {
            return Err(corrupt("not a dictionary, or cut short"));
        }
        if number(1) != VERSION || number(2) != kind {
            return Err(MorphologyError::Unsupported(format!(
                "{name}: version or kind"
            )));
        }
        let charset = bytes[40..HEADER].split(|b| *b == 0).next().unwrap_or(&[]);
        if !std::str::from_utf8(charset).is_ok_and(is_utf8) {
            return Err(MorphologyError::Unsupported(format!(
                "{name}: not in UTF-8"
            )));
        }
        let entries = number(3) as usize;
        let contexts = (number(4) as usize, number(5) as usize);
        let [array, table, features] = [6, 7, 8].map(|place| number(place) as usize);
        let whole = [array, table, features]
            .iter()
            .try_fold(HEADER, |sum, size| sum.checked_add(*size));
        if whole != Some(bytes.len())
            || array == 0
            || !array.is_multiple_of(UNIT)
            || entries.checked_mul(ENTRY) != Some(table)
            // Every feature then ends before the file does.
            || features == 0
            || bytes.last() != Some(&0)
        {
            return Err(corrupt("sizes"));
        }
        Ok(Self {
            name,
            units: array / UNIT,
            entries,
            features: HEADER + array + table,
            contexts,
            file,
        })
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn bytes(&self) -> &[u8] {
        self.file.bytes()
    }

    /// How many right and left context IDs its entries were made for.
    pub fn contexts(&self) -> (usize, usize) {
        self.contexts
    }

    fn corrupt(&self, what: &str) -> MorphologyError {
        MorphologyError::Corrupt(format!("{}: {what}", self.name))
    }

    /// A unit of the double array: its base and its check. None past the end,
    /// where nothing is found.
    fn unit(&self, place: usize) -> Option<(i32, u32)> {
        if place >= self.units {
            return None;
        }
        let bytes = self.file.bytes();
        let start = HEADER + place * UNIT;
        Some((u32_at(bytes, start)? as i32, u32_at(bytes, start + 4)?))
    }

    /// The entries of every spelling that `text` starts with, shortest first,
    /// each with its length in bytes.
    pub fn prefixes(&self, text: &[u8], mut found: impl FnMut(usize, Entries)) -> Result<()> {
        let inner = |base: i32| u32::try_from(base).map_err(|_| self.corrupt("word index"));
        let mut base = inner(self.unit(0).ok_or_else(|| self.corrupt("word index"))?.0)?;
        for length in 0..=text.len() {
            // A spelling that ends here keeps its value where a NUL would lead.
            if let Some((value, check)) = self.unit(base as usize) {
                if check == base && value < 0 {
                    found(length, self.entries_of(value)?);
                }
            }
            let Some(byte) = text.get(length) else { break };
            match self.unit(base as usize + *byte as usize + 1) {
                Some((next, check)) if check == base => base = inner(next)?,
                _ => break,
            }
        }
        Ok(())
    }

    pub fn exact(&self, word: &[u8]) -> Result<Option<Entries>> {
        let mut whole = None;
        self.prefixes(word, |length, entries| {
            if length == word.len() {
                whole = Some(entries);
            }
        })?;
        Ok(whole)
    }

    fn entries_of(&self, value: i32) -> Result<Entries> {
        // -value - 1, without overflow: the first entry and, in 8 bits, how many.
        let packed = !value as u32;
        let (first, count) = (packed >> 8, packed & 0xff);
        if count == 0 || (first + count) as usize > self.entries {
            return Err(self.corrupt("word index"));
        }
        Ok(Entries { first, count })
    }

    pub fn entry(&self, number: u32) -> Result<Entry> {
        if number as usize >= self.entries {
            return Err(self.corrupt("entry"));
        }
        let bytes = self.file.bytes();
        let start = HEADER + self.units * UNIT + number as usize * ENTRY;
        let short = |offset| u16_at(bytes, start + offset);
        let (Some(left), Some(right), Some(cost), Some(feature)) =
            (short(0), short(2), short(6), u32_at(bytes, start + 8))
        else {
            return Err(self.corrupt("entry"));
        };
        Ok(Entry {
            left,
            right,
            cost: cost as i16,
            feature,
        })
    }

    pub fn feature(&self, offset: u32) -> Result<&str> {
        self.file.bytes()[self.features..]
            .get(offset as usize..)
            .and_then(|rest| rest.split(|b| *b == 0).next())
            .and_then(|line| std::str::from_utf8(line).ok())
            .ok_or_else(|| self.corrupt("features"))
    }
}
