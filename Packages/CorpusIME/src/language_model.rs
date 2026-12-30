//! Reader/scorer for this project's attributed ORELM3 character-count model.
use crate::mapped::{MappedFile, RowIndex};
use std::path::Path;
#[cfg(test)]
use unicode_normalization::UnicodeNormalization;

pub struct LanguageModel {
    file: MappedFile,
    tables: Vec<RowIndex>,
    unknown: f64,
}
impl LanguageModel {
    pub fn advance(&self, mut history: [u32; 2], text: &str) -> ([u32; 2], f64) {
        let mut cost = 0.0;
        for c in text.chars() {
            cost += self.next(history, c as u32);
            history = [history[1], c as u32];
        }
        (history, cost)
    }
    pub fn next(&self, h: [u32; 2], c: u32) -> f64 {
        let backoff = -(0.4f64).ln();
        let unigram = self.stored(0, c as u64).unwrap_or(self.unknown);
        let pair = ((h[1] as u64) << 21) | c as u64;
        let bigram = self.stored(1, pair).unwrap_or(unigram + backoff);
        self.stored(2, ((h[0] as u64) << 42) | pair)
            .unwrap_or(bigram + backoff)
    }
    fn stored(&self, table: usize, key: u64) -> Option<f64> {
        let value = self.tables[table].get(&self.file, key)?;
        Some(f32::from_bits(value) as f64)
    }
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = MappedFile::open(path)?;
        let bytes = file.bytes();
        if bytes.len() < 28 || &bytes[..8] != b"ORELM3\0\0" {
            return Err("Invalid language model header".into());
        }
        let sizes: Vec<usize> = (0..3)
            .map(|i| u32::from_le_bytes(bytes[8 + 4 * i..12 + 4 * i].try_into().unwrap()) as usize)
            .collect();
        let unknown = f64::from_le_bytes(bytes[20..28].try_into().unwrap());
        let count: usize = sizes.iter().sum();
        if count > 6_000_000
            || bytes.len() != 28 + 12 * count
            || !unknown.is_finite()
            || unknown <= 0.0
        {
            return Err("Invalid language model size".into());
        }
        let mut offset = 28;
        let mut tables = Vec::new();
        for size in sizes {
            let mut previous = None;
            tables.push(RowIndex::new(&file, offset, size, |key, score| {
                let score = f32::from_bits(score);
                let rising = previous.is_none_or(|p| p < key);
                previous = Some(key);
                rising && score.is_finite() && score >= 0.0
            })?);
            offset += 12 * size;
        }
        Ok(Self {
            file,
            tables,
            unknown,
        })
    }
    #[cfg(test)]
    pub fn costs(&self, text: &str) -> [f64; 2] {
        let chars: Vec<u64> = [0, 0]
            .into_iter()
            .chain(text.nfc().map(|c| c as u64))
            .chain([0])
            .collect();
        let mut totals = [0.0; 2];
        let backoff = -(0.4f64).ln();
        for i in 2..chars.len() {
            let c = chars[i];
            let unigram = self.stored(0, c).unwrap_or(self.unknown);
            let pair = (chars[i - 1] << 21) | c;
            let bigram = self.stored(1, pair).unwrap_or(unigram + backoff);
            let triple = (chars[i - 2] << 42) | pair;
            let trigram = self.stored(2, triple).unwrap_or(bigram + backoff);
            totals[0] += bigram;
            totals[1] += trigram;
        }
        totals
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backoff_and_bos_eos_are_counted() {
        let mut bytes = b"ORELM3\0\0".to_vec();
        for size in [2u32, 0, 0] {
            bytes.extend(size.to_le_bytes());
        }
        bytes.extend(10f64.to_le_bytes());
        for (key, cost) in [(0u64, 1f32), ('あ' as u64, 2.0)] {
            bytes.extend(key.to_le_bytes());
            bytes.extend(cost.to_le_bytes());
        }
        let path = std::env::temp_dir().join(format!("oreoreime-lm-{}", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        let model = LanguageModel::open(&path).unwrap();
        // Keys have to rise.
        let rows = bytes.len() - 24;
        bytes[rows..].rotate_left(12);
        // Beside the first file: Windows lets nobody change one that is mapped.
        let broken = path.with_extension("broken");
        std::fs::write(&broken, &bytes[..rows + 24]).unwrap();
        assert!(LanguageModel::open(&broken).is_err());
        std::fs::remove_file(&broken).unwrap();
        let costs = model.costs("あ");
        let b = -(0.4f64).ln();
        assert!((costs[0] - (3.0 + 2.0 * b)).abs() < 1e-8);
        assert!((costs[1] - (3.0 + 4.0 * b)).abs() < 1e-8);
        assert!(model.costs("😀")[0] > costs[0]);
        let (h, a) = model.advance([0, 0], "あ");
        assert!((a + model.next(h, 0) - costs[1]).abs() < 1e-8);
        let (h, b) = model.advance(h, "😀");
        assert!((a + b + model.next(h, 0) - model.costs("あ😀")[1]).abs() < 1e-8);
        drop(model);
        std::fs::remove_file(&path).unwrap();
    }
}
