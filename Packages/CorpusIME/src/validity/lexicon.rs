//! What the features need of the everyday sentences: the words by a hash of
//! each, how often each is found, and which pairs are found. What
//! `make_lexicon` of `validity.py` puts in `lexicon.npz`, in a file of our own.
//!
//! All numbers are little-endian, and every table starts at a multiple of its
//! numbers' size, so that the file can be mapped:
//!
//! | bytes | |
//! | --- | --- |
//! | 8 | `OREVALID` |
//! | 4 + 4 | the version (1), and zero |
//! | 8 + 8 | how many words N, and how many pairs M |
//! | 8 N | the BLAKE2b hashes of the words, ascending |
//! | 8 M | the pairs that are found, ascending: `first ID << 32 | second ID` |
//! | 4 N | the ID of the word of each hash |
//! | 4 N | how often the word of each ID is found |
//! | 32 | the SHA-256 of everything before it |
use super::{blake2b, read, Result, ValidityError};
use crate::{inference::sha256, mapped::MappedFile};
use std::{fs, io::Write, path::Path};

const MAGIC: &[u8; 8] = b"OREVALID";
const VERSION: u32 = 1;
const HEADER: usize = 32;
const DIGEST: usize = 32;
/// The present one has 22 MB.
const LARGEST: u64 = 256 << 20;
/// As in the search, which reads the same word model.
const MOST_WORDS: usize = 2_000_000;
const MOST_PAIRS: usize = 20_000_000;
const LARGEST_SOURCE: u64 = 512 << 20;

pub struct Lexicon {
    file: MappedFile,
    words: usize,
    pairs: usize,
}

impl Lexicon {
    /// Checks the whole file: its sizes, its SHA-256, and that it is in order.
    pub fn open(path: &Path) -> Result<Self> {
        let corrupt = |what: &str| ValidityError::Corrupt(format!("lexicon: {what}"));
        let missing = || ValidityError::Missing("lexicon".into());
        let found = fs::metadata(path).map_err(|_| missing())?;
        if !found.is_file() {
            return Err(missing());
        }
        if found.len() > LARGEST {
            return Err(ValidityError::Budget("the lexicon is too large".into()));
        }
        if found.len() < (HEADER + DIGEST) as u64 {
            return Err(corrupt("cut short"));
        }
        let file = MappedFile::open(path).map_err(|_| missing())?;
        let bytes = file.bytes();
        if bytes.len() < HEADER + DIGEST {
            return Err(corrupt("cut short"));
        }
        if &bytes[..8] != MAGIC {
            return Err(corrupt("not a lexicon"));
        }
        if number(bytes, 8) != VERSION {
            return Err(ValidityError::Unsupported("version of the lexicon".into()));
        }
        let count = |at, most: usize| usize::try_from(wide(bytes, at)).ok().filter(|n| *n <= most);
        let (Some(words), Some(pairs)) = (count(16, MOST_WORDS), count(24, MOST_PAIRS)) else {
            return Err(corrupt("sizes"));
        };
        let body = bytes.len() - DIGEST;
        if number(bytes, 12) != 0 || body != HEADER + 16 * words + 8 * pairs {
            return Err(corrupt("sizes"));
        }
        if sha256::hex(&bytes[..body]) != digits(&bytes[body..]) {
            return Err(corrupt("SHA-256"));
        }
        let lexicon = Self { file, words, pairs };
        // Words may share a hash; the first of them is the one that is found.
        if (1..words).any(|i| lexicon.hash(i - 1) > lexicon.hash(i))
            || (1..pairs).any(|i| lexicon.found(i - 1) >= lexicon.found(i))
            || (0..words).any(|i| lexicon.id(i) as usize >= words)
        {
            return Err(corrupt("order"));
        }
        Ok(lexicon)
    }

    fn hash(&self, place: usize) -> u64 {
        wide(self.file.bytes(), HEADER + 8 * place)
    }
    fn found(&self, place: usize) -> u64 {
        wide(self.file.bytes(), HEADER + 8 * (self.words + place))
    }
    fn id(&self, place: usize) -> u32 {
        let start = HEADER + 8 * (self.words + self.pairs);
        number(self.file.bytes(), start + 4 * place)
    }

    /// The ID of a word, or 0 for one that is not known.
    pub fn known(&self, surface: &str) -> u32 {
        let hash = blake2b::short(surface.as_bytes());
        let place = first(self.words, |place| self.hash(place) >= hash);
        if place < self.words && self.hash(place) == hash {
            self.id(place)
        } else {
            0
        }
    }

    /// The logarithm of how often a word is found.
    pub fn log(&self, id: u32) -> f64 {
        if id == 0 || id as usize >= self.words {
            return 0.0;
        }
        let start = HEADER + 12 * self.words + 8 * self.pairs;
        f64::from(number(self.file.bytes(), start + 4 * id as usize)).ln_1p()
    }

    pub fn pair(&self, before: u32, after: u32) -> bool {
        let key = u64::from(before) << 32 | u64::from(after);
        let place = first(self.pairs, |place| self.found(place) >= key);
        place < self.pairs && self.found(place) == key
    }
}

/// The first of `count` places that `fits`, or `count`: every one after it does too.
fn first(count: usize, fits: impl Fn(usize) -> bool) -> usize {
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = low + (high - low) / 2;
        if fits(middle) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    low
}

/// Both are only used within sizes that were checked when the file was opened.
fn number(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}
fn wide(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}
fn digits(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The lexicon of a dictionary's `vocabulary.json` and a word model made with it.
pub fn build(vocabulary: &[u8], model: &[u8]) -> Result<Vec<u8>> {
    let surfaces: Vec<String> = serde_json::from_slice(vocabulary)
        .map_err(|_| ValidityError::Corrupt("the vocabulary is not a list of words".into()))?;
    let corrupt = |what: &str| ValidityError::Corrupt(format!("word model: {what}"));
    if model.len() < 16 || &model[..8] != b"OREWORD5" {
        return Err(corrupt("not a word model"));
    }
    let (words, pairs) = (number(model, 8) as usize, number(model, 12) as usize);
    if words > MOST_WORDS || pairs > MOST_PAIRS || model.len() != 16 + 4 * words + 12 * pairs {
        return Err(corrupt("sizes"));
    }
    // The vocabulary may have grown since the model was made, never the other way.
    if surfaces.len() < words {
        return Err(ValidityError::Mismatch(
            "the word model has more words than the vocabulary".into(),
        ));
    }
    let mut hashes: Vec<(u64, u32)> = surfaces[..words]
        .iter()
        .zip(0..)
        .map(|(surface, id)| (blake2b::short(surface.as_bytes()), id))
        .collect();
    hashes.sort_unstable();
    let found: Vec<u64> = (0..pairs)
        .map(|place| wide(model, 16 + 4 * words + 12 * place))
        .collect();
    if found.windows(2).any(|two| two[0] >= two[1]) {
        return Err(corrupt("pairs out of order"));
    }
    let mut out = Vec::with_capacity(HEADER + 16 * words + 8 * pairs + DIGEST);
    out.extend(MAGIC);
    out.extend(VERSION.to_le_bytes());
    out.extend(0u32.to_le_bytes());
    out.extend((words as u64).to_le_bytes());
    out.extend((pairs as u64).to_le_bytes());
    out.extend(hashes.iter().flat_map(|(hash, _)| hash.to_le_bytes()));
    out.extend(found.iter().flat_map(|pair| pair.to_le_bytes()));
    out.extend(hashes.iter().flat_map(|(_, id)| id.to_le_bytes()));
    out.extend(&model[16..16 + 4 * words]);
    let digest = sha256::hex(&out);
    out.extend((0..DIGEST).map(|i| u8::from_str_radix(&digest[2 * i..2 * i + 2], 16).unwrap()));
    Ok(out)
}

/// Writes the lexicon and, beside it, a manifest with its hash and those of its
/// two sources. Nothing that is there already is replaced.
pub fn make(vocabulary: &Path, model: &Path, output: &Path) -> std::result::Result<(), String> {
    let source = |path: &Path, name: &str| read(path, name, LARGEST_SOURCE);
    let vocabulary = source(vocabulary, "vocabulary").map_err(|e| e.to_string())?;
    let model = source(model, "word model").map_err(|e| e.to_string())?;
    let lexicon = build(&vocabulary, &model).map_err(|e| e.to_string())?;
    let name = output.file_name().and_then(|name| name.to_str());
    let name = name.ok_or("The output must be a file")?;
    let record =
        |bytes: &[u8]| serde_json::json!({"bytes": bytes.len(), "sha256": sha256::hex(bytes)});
    let manifest = serde_json::json!({
        "version": VERSION,
        "status": "complete",
        "role": "Words and pairs of words of everyday sentences, by hash, for the validity judge",
        "license": "As the word model and the dictionary it is made from; see their Licenses",
        "external_engine_assets_used": false,
        "sources": {"vocabulary.json": record(&vocabulary), "wordlm.bin": record(&model)},
        "counts": {"words": wide(&lexicon, 16), "pairs": wide(&lexicon, 24)},
        "artifacts": {name: record(&lexicon)},
    });
    let manifest = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())? + "\n";
    let folder = output.parent().unwrap_or(Path::new(""));
    let beside = folder.join("manifest.json");
    if output.exists() || beside.exists() {
        return Err("Refusing overwrite".into());
    }
    if !folder.as_os_str().is_empty() {
        fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    for (path, bytes) in [(output, &lexicon[..]), (&beside, manifest.as_bytes())] {
        fs::File::create_new(path)
            .and_then(|mut file| file.write_all(bytes))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
