//! What a rare word costs. The dictionary only says how often each spelling of
//! one reading is used, so 「胡粉」, the only word read 「ごふん」, was as good as any.
use crate::mapped::MappedFile;
use crate::Word;
use std::{collections::HashSet, path::Path};

/// How often each word of the dictionary is found on the web: for each word ID
/// ten times the logarithm of one more than the count, rounded, in a byte.
pub struct Rarity {
    file: MappedFile,
    /// Cost for each unit of the logarithm below `common`, up to `largest` units.
    strength: f64,
    common: f64,
    largest: f64,
}
const HEADER: usize = 16;
const STEPS: f64 = 10.0;

impl Rarity {
    /// `settings` holds the strength, the count of a common word and the largest
    /// distance from it that counts.
    pub fn open(path: &Path, settings: [f64; 3]) -> Result<Self, String> {
        let [strength, common, largest] = settings;
        if !(0.0..=10.0).contains(&strength)
            || !(1.0..=1e10).contains(&common)
            || !(0.0..=25.0).contains(&largest)
        {
            return Err("Invalid rarity".into());
        }
        let file = MappedFile::open(path)?;
        let bytes = file.bytes();
        if bytes.len() < HEADER
            || &bytes[..8] != b"OREFREQ1"
            || u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize != bytes.len() - HEADER
        {
            return Err("Invalid word frequencies".into());
        }
        Ok(Self {
            file,
            strength,
            common: common.ln(),
            largest,
        })
    }
    /// All words of one reading cost what the most frequent of them does: which
    /// of them is meant is what the dictionary knows already. `content` holds the
    /// contexts of nouns, verbs, adjectives and adverbs.
    pub fn weigh(&self, words: &mut [Word], content: &HashSet<u16>) {
        let counts = |word: &Word| content.contains(&word.left);
        let costs = words.iter().filter(|w| counts(w));
        let cost = costs
            .map(|w| self.cost(w.word_id))
            .fold(f64::INFINITY, f64::min);
        for word in words.iter_mut().filter(|w| counts(w)) {
            word.lexical += cost;
        }
    }
    fn cost(&self, word: u32) -> f64 {
        let stored = self.file.bytes()[HEADER..].get(word as usize);
        let frequency = stored.map_or(0.0, |v| *v as f64 / STEPS);
        self.strength * (self.common - frequency).clamp(0.0, self.largest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rare_words_cost_more_up_to_a_limit() {
        let path = std::env::temp_dir().join(format!("oreoreime-rarity-{}", std::process::id()));
        let mut bytes = b"OREFREQ1".to_vec();
        bytes.extend(3u32.to_le_bytes());
        bytes.extend([0; 4]);
        bytes.extend([0, 92, 184]);
        std::fs::write(&path, &bytes).unwrap();
        let rarity = Rarity::open(&path, [2.0, 1e4, 5.0]).unwrap();
        assert_eq!(rarity.cost(2), 0.0);
        assert!(rarity.cost(1) < 0.1);
        assert_eq!((rarity.cost(0), rarity.cost(9)), (10.0, 10.0));
        let word = |left, word_id| Word {
            surface: "語".into(),
            left,
            right: 0,
            lexical: 1.0,
            prior: 0.0,
            kana: 0.0,
            word_id,
            structural: 0,
        };
        let mut words = [word(1, 0), word(1, 2), word(2, 0)];
        rarity.weigh(&mut words, &HashSet::from([1]));
        assert!(words.iter().all(|w| w.lexical == 1.0));
        rarity.weigh(&mut words[..1], &HashSet::from([1]));
        assert_eq!(words[0].lexical, 11.0);
        assert!(Rarity::open(&path, [f64::NAN, 1e4, 5.0]).is_err());
        // Windows does not let a file change while it is mapped.
        drop(rarity);
        bytes.pop();
        std::fs::write(&path, &bytes).unwrap();
        assert!(Rarity::open(&path, [2.0, 1e4, 5.0]).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
