//! Morphological analysis with a compiled dictionary in MeCab's format, for the
//! stages that use fugashi today: spelling keys, validity and v2's ranking (#131).
//! Not used by any conversion yet; see `docs/rust-morphology.md`.
//!
//! Only what those stages need: the single cheapest path. Its words, costs, ties
//! and unknown words are those of `fugashi.GenericTagger`. Written from the file
//! format and by comparing answers; nothing is taken from another implementation.
//!
//! What a file says is never trusted: sizes are checked when it is opened, and
//! every place that a file points to is checked when it is used.
mod characters;
pub(crate) mod cli;
mod dictionary;
mod features;
mod lattice;
mod matrix;
mod recorded;
#[cfg(test)]
mod tests;

use characters::Characters;
use dictionary::{Dictionary, Entries};
use std::{fmt, fs, io::Read, path::Path, sync::Arc};

pub use lattice::Lattice;
pub use matrix::Matrix;
pub use recorded::Recorded;

/// Why a dictionary cannot be used, or a text cannot be analysed. Messages name
/// files, never their folders and never the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MorphologyError {
    /// A file is not there or cannot be read.
    Missing(String),
    /// A file is damaged or cut short.
    Corrupt(String),
    /// Files that do not belong together.
    Mismatch(String),
    /// A setting or a version whose answers would differ from MeCab's here.
    Unsupported(String),
    /// A file or a text is larger than allowed.
    Budget(String),
}

impl fmt::Display for MorphologyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, message) = match self {
            Self::Missing(m) => ("Missing dictionary file", m),
            Self::Corrupt(m) => ("Corrupt dictionary", m),
            Self::Mismatch(m) => ("Mismatched dictionary", m),
            Self::Unsupported(m) => ("Unsupported dictionary", m),
            Self::Budget(m) => ("Over the budget", m),
        };
        write!(f, "{kind}: {m}", m = message)
    }
}

type Result<T> = std::result::Result<T, MorphologyError>;

/// The largest files that are opened. UniDic's are 271 MiB and a few KiB.
const LARGEST_SYSTEM: u64 = 1 << 30;
const LARGEST_SMALL: u64 = 1 << 20;
/// The longest text, in bytes. MeCab looks no further than this from any place.
pub const LONGEST_TEXT: usize = 65_535;

/// One word of an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    /// Where the word is in the text, in bytes, without the space before it.
    pub start: usize,
    pub end: usize,
    /// Made up from the kinds of its characters, not found in the dictionary.
    pub unknown: bool,
    /// Where its features are in the dictionary.
    feature: u32,
}

pub struct Analyser {
    system: Dictionary,
    unknown: Dictionary,
    characters: Characters,
    /// The entries of `unknown` for each kind of character.
    templates: Vec<Entries>,
    matrix: Arc<Matrix>,
}

impl Analyser {
    /// The dictionary in `directory`, with its own `matrix.bin`.
    pub fn open(directory: &Path) -> Result<Self> {
        let matrix = Matrix::open(&directory.join(matrix::NAME))?;
        Self::with_matrix(directory, Arc::new(matrix))
    }

    /// The dictionary in `directory`, with connection costs that are already
    /// mapped. The caller answers for their being the same as its own; see
    /// `Matrix::open_same`. A matrix of another shape is refused.
    pub fn with_matrix(directory: &Path, matrix: Arc<Matrix>) -> Result<Self> {
        Self::checked(directory, matrix, |_, _| Ok(()))
    }

    /// The same, refusing files that are not those in RECORDED. The words
    /// (`sys.dic`) are far larger than the rest: `check_words` is for them.
    pub fn with_recorded(
        directory: &Path,
        matrix: Arc<Matrix>,
        recorded: &Recorded,
    ) -> Result<Self> {
        Self::checked(directory, matrix, |name, bytes| recorded.check(name, bytes))
    }

    /// Whether the words are those in RECORDED. Reads all of them.
    pub fn check_words(&self, recorded: &Recorded) -> Result<()> {
        recorded.check(self.system.name(), self.system.bytes())
    }

    fn checked(
        directory: &Path,
        matrix: Arc<Matrix>,
        check: impl Fn(&str, &[u8]) -> Result<()>,
    ) -> Result<Self> {
        let small = |name: &str| {
            let bytes = read_small(directory, name)?;
            check(name, &bytes).map(|()| bytes)
        };
        check_settings(&small("dicrc")?)?;
        let characters = Characters::parse(&small("char.bin")?)?;
        let system = Dictionary::map(directory, "sys.dic", 0, LARGEST_SYSTEM)?;
        let unknown = Dictionary::map(directory, "unk.dic", 2, LARGEST_SMALL)?;
        check(unknown.name(), unknown.bytes())?;
        for dictionary in [&system, &unknown] {
            if dictionary.contexts() != matrix.shape() {
                return Err(MorphologyError::Mismatch(format!(
                    "{} and matrix.bin have other context IDs",
                    dictionary.name()
                )));
            }
        }
        let templates = characters
            .names()
            .iter()
            .map(|name| {
                unknown.exact(name.as_bytes())?.ok_or_else(|| {
                    MorphologyError::Mismatch("unk.dic lacks a kind of char.bin".into())
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            system,
            unknown,
            characters,
            templates,
            matrix,
        })
    }

    /// The words of the cheapest path. As in fugashi, spaces belong to no word
    /// and a text ends at its first NUL. `lattice` is only room to work in.
    pub fn analyse(&self, text: &str, lattice: &mut Lattice) -> Result<Vec<Token>> {
        lattice.best(self, text)
    }

    /// The features of a word as the dictionary has them: one line of CSV.
    pub fn feature_line(&self, token: &Token) -> Result<&str> {
        let dictionary = if token.unknown {
            &self.unknown
        } else {
            &self.system
        };
        dictionary.feature(token.feature)
    }

    /// The features of a word, one by one.
    pub fn features(&self, token: &Token) -> Result<Vec<String>> {
        Ok(features::split(self.feature_line(token)?))
    }
}

/// A file that is read whole.
fn read_small(directory: &Path, name: &str) -> Result<Vec<u8>> {
    let missing = |_| MorphologyError::Missing(name.into());
    check_size(directory, name, LARGEST_SMALL)?;
    let file = fs::File::open(directory.join(name)).map_err(missing)?;
    let mut bytes = Vec::new();
    // One byte past the limit, in case the file has grown since.
    file.take(LARGEST_SMALL + 1)
        .read_to_end(&mut bytes)
        .map_err(missing)?;
    if bytes.len() as u64 > LARGEST_SMALL {
        return Err(MorphologyError::Budget(format!("{name} is too large")));
    }
    Ok(bytes)
}

/// Refuses what is not a file or is too large, before it is opened.
fn check_size(directory: &Path, name: &str, largest: u64) -> Result<()> {
    match fs::metadata(directory.join(name)) {
        Ok(found) if found.is_file() && found.len() <= largest => Ok(()),
        Ok(found) if found.is_file() => {
            Err(MorphologyError::Budget(format!("{name} is too large")))
        }
        _ => Err(MorphologyError::Missing(name.into())),
    }
}

/// `dicrc`: MeCab reads it whichever `-r` it is given, so both of today's ways
/// to open the dictionary answer alike. Most of it is about printing. What would
/// change the words or their features is refused, not left out quietly.
fn check_settings(bytes: &[u8]) -> Result<()> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| MorphologyError::Corrupt("dicrc is not UTF-8".into()))?;
    let mut charset = None;
    for line in text.lines() {
        if line.starts_with([';', '#']) {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "dictionary-charset" | "config-charset" if !is_utf8(value) => {
                return Err(MorphologyError::Unsupported(format!("{key} is not UTF-8")));
            }
            "dictionary-charset" => charset = Some(()),
            "userdic" | "unk-feature" | "nbest" | "all-morphs" | "partial" | "marginal"
            | "lattice-level" | "allocate-sentence" => {
                return Err(MorphologyError::Unsupported(format!("dicrc sets {key}")));
            }
            _ => {}
        }
    }
    charset.ok_or_else(|| MorphologyError::Corrupt("dicrc gives no charset".into()))
}

fn is_utf8(name: &str) -> bool {
    name.eq_ignore_ascii_case("utf8") || name.eq_ignore_ascii_case("utf-8")
}

/// The number at `offset`, if the file is that long.
fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    let four = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes(four.try_into().ok()?))
}

fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    let two = bytes.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_le_bytes(two.try_into().ok()?))
}
