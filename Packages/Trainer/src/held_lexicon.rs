//! `lexicon`: the lexicon of a word model without the pairs that were found less
//! than `--least` times. Of a sentence that the model learned from, the pairs that
//! no other sentence has are gone then, as if it had not been learned.
//!
//!   lexicon --vocabulary FILE.json --model wordlm.bin --least 2 --output NEW.bin
use crate::{arguments::Arguments, Result};
use oreoreime_core::development::make_lexicon;
use std::fs;

const HEADER: usize = 16;
const PAIR: usize = 12;

fn number(bytes: &[u8], at: usize) -> Option<u32> {
    let four = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes(four.try_into().ok()?))
}

fn held(model: &[u8], least: u32) -> Option<Vec<u8>> {
    let (words, pairs) = (number(model, 8)? as usize, number(model, 12)? as usize);
    let start = HEADER + 4 * words;
    if !model.starts_with(b"OREWORD5") || model.len() != start + PAIR * pairs {
        return None;
    }
    let mut out = model[..start].to_vec();
    for pair in model[start..].chunks_exact(PAIR) {
        if number(pair, 8)? >= least {
            out.extend_from_slice(pair);
        }
    }
    let left = u32::try_from((out.len() - start) / PAIR).ok()?;
    out[12..16].copy_from_slice(&left.to_le_bytes());
    Some(out)
}

pub fn run(words: &[String]) -> Result<()> {
    let given = Arguments::parse(words, &["vocabulary", "model", "least", "output"])?;
    let model = fs::read(given.path("model")?).map_err(|e| format!("model: {e}"))?;
    let model = held(&model, given.number("least", 2)?).ok_or("Not a word model")?;
    let output = given.path("output")?;
    // The maker of lexicons reads files.
    let part = output.with_extension("part");
    fs::write(&part, model).map_err(|e| e.to_string())?;
    let made = make_lexicon(&given.path("vocabulary")?, &part, &output);
    fs::remove_file(&part).map_err(|e| e.to_string())?;
    made
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pairs_found_once_are_gone() {
        let model = |pairs: &[(u64, u32)]| {
            let mut bytes = b"OREWORD5".to_vec();
            for number in [1, pairs.len() as u32, 9] {
                bytes.extend(number.to_le_bytes());
            }
            for (pair, count) in pairs {
                bytes.extend(pair.to_le_bytes());
                bytes.extend(count.to_le_bytes());
            }
            bytes
        };
        let all = model(&[(1, 1), (2, 2), (5, 3)]);
        assert_eq!(held(&all, 2).unwrap(), model(&[(2, 2), (5, 3)]));
        assert_eq!(held(&all, 1).unwrap(), all);
        assert!(held(&all[1..], 2).is_none() && held(&all[..20], 2).is_none());
    }
}
