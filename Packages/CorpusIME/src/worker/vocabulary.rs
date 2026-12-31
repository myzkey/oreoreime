//! Whether the word models number the words as the dictionary does, as
//! `contracts.py` checks it: a model made with other words would score wrongly
//! without any sign of it.
use crate::{inference::sha256::Sha256, options::argument};
use serde_json::Value;
use std::{collections::HashMap, fs, io::Read, path::Path};

const MODELS: [(&str, &[u8; 8]); 4] = [
    ("--word-model", b"OREWORD5"),
    ("--content-word-model", b"OREWORD5"),
    ("--semantic-model", b"ORESEM7\0"),
    ("--word-frequency", b"OREFREQ1"),
];

/// How many words a model has, and the hash of them that its manifest records.
fn model(path: &Path, magic: &[u8; 8]) -> Result<(usize, String), String> {
    let mut header = [0; 12];
    fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .map_err(|_| "Word model missing or cut short")?;
    let (start, size) = header.split_at(8);
    if start != magic {
        return Err("Word model header mismatch".into());
    }
    let size = u32::from_le_bytes(size.try_into().map_err(|_| "Word model header mismatch")?);
    let manifest = path.parent().unwrap_or(Path::new("")).join("manifest.json");
    let manifest = fs::read(manifest).map_err(|_| "Word model manifest missing")?;
    let manifest: Value =
        serde_json::from_slice(&manifest).map_err(|_| "Word model manifest is not JSON")?;
    let hash = manifest["vocabulary_sha256"].as_str();
    let hash = hash.ok_or("Word model manifest has no vocabulary")?;
    Ok((size as usize, hash.to_owned()))
}

/// The hashes of the first words, for each of SIZES in ascending order, as if
/// they were in a file of their own. The words are only counted, not read. It
/// stops at what is written in another way than Python's `json` does.
fn written_hashes(written: &[u8], sizes: &[usize]) -> HashMap<usize, String> {
    let mut hashes = HashMap::new();
    let Some(b'[') = written.first() else {
        return hashes;
    };
    let (mut digest, mut hashed, mut at, mut count) = (Sha256::default(), 0, 1, 0);
    for size in sizes {
        while count < *size {
            if count > 0 {
                if !written[at..].starts_with(b", ") {
                    return hashes;
                }
                at += 2;
            }
            match string(&written[at..]) {
                Some(length) => at += length,
                None => return hashes,
            }
            count += 1;
        }
        digest.update(&written[hashed..at]);
        hashed = at;
        let mut whole = digest.clone();
        whole.update(b"]\n");
        hashes.insert(*size, whole.hex());
    }
    hashes
}

/// The length of the JSON string that `bytes` start with.
fn string(bytes: &[u8]) -> Option<usize> {
    if bytes.first() != Some(&b'"') {
        return None;
    }
    let mut at = 1;
    loop {
        match bytes.get(at)? {
            b'"' => return Some(at + 1),
            b'\\' => at += 2,
            _ => at += 1,
        }
    }
}

/// ARGUMENTS are the search's.
pub fn check(arguments: &[String]) -> Result<(), String> {
    let dictionary = argument(arguments, "--dictionary").ok_or("Dictionary argument required")?;
    let mut models = Vec::new();
    for (flag, magic) in MODELS {
        if let Some(path) = argument(arguments, flag) {
            let (size, hash) = model(Path::new(&path), magic)?;
            models.push((flag, size, hash));
        }
    }
    if models.is_empty() {
        return Ok(());
    }
    let written = fs::read(Path::new(&dictionary).join("vocabulary.json"))
        .map_err(|_| "Dictionary vocabulary missing")?;
    let mut sizes: Vec<usize> = models.iter().map(|(_, size, _)| *size).collect();
    sizes.sort_unstable();
    sizes.dedup();
    let known = written_hashes(&written, &sizes);
    models.retain(|(_, size, hash)| known.get(size) != Some(hash));
    if models.is_empty() {
        return Ok(());
    }
    // The same words may be written in another way.
    let words: Vec<String> =
        serde_json::from_slice(&written).map_err(|_| "Dictionary vocabulary is not a list")?;
    for (flag, size, hash) in models {
        let words = words
            .get(..size)
            .ok_or("Word model vocabulary exceeds dictionary")?;
        let words: Result<Vec<String>, _> = words.iter().map(serde_json::to_string).collect();
        let words = words.map_err(|e| e.to_string())?.join(", ");
        let mut digest = Sha256::default();
        digest.update(format!("[{words}]\n").as_bytes());
        if digest.hex() != hash {
            return Err(format!(
                "Word IDs do not match dictionary vocabulary: {flag}"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{inference::sha256, worker::tests::Folder};

    #[test]
    fn the_words_of_a_model_are_the_first_of_the_dictionary() {
        let folder = Folder::new();
        let words = ["", "a\"b", "\\", "c, \"d", "甲", "\n\u{1}"];
        let style = |words: &[&str]| {
            let words: Vec<String> = words
                .iter()
                .map(|w| serde_json::to_string(w).unwrap())
                .collect();
            format!("[{}]\n", words.join(", "))
        };
        let model = |count: u32, words: &[&str]| {
            let header = [&b"OREWORD5"[..], &count.to_le_bytes(), &[0; 4]].concat();
            folder.write("model/wordlm.bin", &header);
            let hash = sha256::hex(style(words).as_bytes());
            let manifest = format!(r#"{{"vocabulary_sha256":"{hash}"}}"#);
            folder.write("model/manifest.json", manifest.as_bytes());
        };
        let arguments = ["--dictionary", "", "--word-model", "model/wordlm.bin"].map(|a| {
            match a.starts_with("--") {
                true => a.to_string(),
                false => folder.path(a).to_string_lossy().into_owned(),
            }
        });
        for count in 0..=words.len() {
            model(count as u32, &words[..count]);
            for written in [
                style(&words),
                serde_json::to_string(&words).unwrap(),
                serde_json::to_string_pretty(&words).unwrap(),
            ] {
                folder.write("vocabulary.json", written.as_bytes());
                assert_eq!(check(&arguments), Ok(()), "{count}");
            }
        }
        model(3, &words[..3]);
        for (written, wanted) in [
            (style(&words[..2]), "exceeds"),
            (style(&["", "\\", "a\"b", "甲"]), "do not match"),
            ("{}".into(), "not a list"),
            ("".into(), "not a list"),
            ("[\"a".into(), "not a list"),
        ] {
            folder.write("vocabulary.json", written.as_bytes());
            assert!(check(&arguments).unwrap_err().contains(wanted), "{wanted}");
        }
        folder.write("model/wordlm.bin", b"OREWORD4aaaabbbb");
        assert!(check(&arguments).unwrap_err().contains("header"));
        assert_eq!(check(&arguments[..2]), Ok(()));
        assert!(check(&[]).is_err());
    }
}
