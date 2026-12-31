//! Stores how often each word of the dictionary is found in the NWJC web corpus.
//!
//! The result is read by Packages/CorpusIME/src/rarity.rs. Its source is the one
//! that the dictionary was built from, so no other data is needed.
use crate::failure::Result;
use crate::options::Options;
use crate::{files, json, zip};
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;
use unicode_normalization::UnicodeNormalization;

const DICTIONARY: &str = "build/data/engine/dictionary";
const OUTPUT: &str = "build/data/engine/frequency";

pub fn run(root: &Path, arguments: &[String]) -> Result<()> {
    Options::parse(arguments, &[], &[], 0)?;
    let sources = json::read(&root.join("Data/sources.lock.json"))?;
    let source = &sources["frequency"];
    let archive = root
        .join("build/data/raw")
        .join(json::text(source, "file")?);
    if !archive.exists() || files::sha256(&archive)? != json::text(source, "sha256")? {
        return Err("Run cargo xtask prepare-engine-data first".into());
    }
    let (dictionary, output) = (root.join(DICTIONARY), root.join(OUTPUT));
    if output.exists() {
        return Err(format!("{OUTPUT} already exists; move it aside before rebuilding").into());
    }
    let words = dictionary.join("vocabulary.json");
    let vocabulary: Vec<String> = serde_json::from_str(&files::read(&words)?)?;
    let mut counts = Counts::new(&vocabulary);
    zip::lines(&archive, "NWJC-surface-1gram.txt", |line| counts.add(line))?;
    let license = files::read_bytes(&dictionary.join("Licenses/NWJC.txt"))?;
    files::create_directory(&output.join("Licenses"))?;
    let file = output.join("frequency.bin");
    files::write(&file, counts.encoded())?;
    files::write(&output.join("Licenses/NWJC.txt"), license)?;
    let manifest = json!({
        "version": 1,
        "source": source,
        "vocabulary_sha256": files::sha256(&words)?,
        "frequency_sha256": files::sha256(&file)?,
        "changes": "Counts of the words of the dictionary only, as rounded logarithms",
    });
    files::write(&output.join("manifest.json"), json::indented(&manifest, 2))?;
    println!("{}", file.display());
    Ok(())
}

struct Counts<'a> {
    ids: HashMap<&'a str, usize>,
    counts: Vec<u64>,
}

impl<'a> Counts<'a> {
    fn new(vocabulary: &'a [String]) -> Self {
        let words = vocabulary.iter().enumerate();
        Self {
            ids: words.map(|(id, word)| (word.as_str(), id)).collect(),
            counts: vec![0; vocabulary.len()],
        }
    }

    /// A line is a word, a tab and its count.
    fn add(&mut self, line: &str) -> Result<()> {
        let wrong = || format!("Unexpected line: {line}");
        let (word, count) = line.rsplit_once('\t').ok_or_else(wrong)?;
        let word: String = word.nfc().collect();
        // The first is for what the dictionary does not have.
        if let Some(id) = self.ids.get(word.as_str()).filter(|id| **id != 0) {
            self.counts[*id] += count.parse::<u64>().map_err(|_| wrong())?;
        }
        Ok(())
    }

    /// A header, then ten times the logarithm of count + 1 for each word.
    fn encoded(&self) -> Vec<u8> {
        let mut bytes = b"OREFREQ1".to_vec();
        bytes.extend((self.counts.len() as u32).to_le_bytes());
        bytes.extend(0_u32.to_le_bytes());
        let logarithm = |count: &u64| (10.0 * ((count + 1) as f64).ln()).round_ties_even();
        // As a byte, what is larger than 255 is 255.
        bytes.extend(self.counts.iter().map(|count| logarithm(count) as u8));
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_are_stored_as_logarithms_by_word() {
        let words = ["", "昨日", "胡粉", "が", "無い", "多い"].map(String::from);
        let mut counts = Counts::new(&words);
        for line in [
            "昨日\t7101227",
            "胡粉\t1000",
            "胡粉\t898",
            "知らない\t5",
            "か\u{3099}\t9",
            "\t3",
            "多い\t999999999999",
        ] {
            counts.add(line).unwrap();
        }
        let found = counts.encoded();
        assert_eq!(&found[..16], b"OREFREQ1\x06\0\0\0\0\0\0\0");
        assert_eq!(found[16..], [0, 158, 75, 23, 0, 255]);
        for wrong in ["", "昨日 5", "昨日\t", "昨日\tx", "昨日\t-1"] {
            assert!(counts.add(wrong).is_err(), "{wrong}");
        }
    }
}
