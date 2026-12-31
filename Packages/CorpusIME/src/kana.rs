//! Extra cost for words left in kana that are normally written in kanji.
//!
//! The language models count strings, so 「いき」 also collects every use as an
//! auxiliary (「していきます」) and every homophone. That made kana win even where
//! both UniDic and the web frequencies prefer kanji.
use crate::Word;
use std::collections::HashSet;

const STRENGTH: f64 = 2.0;
/// Verbs that also serve as auxiliaries after て, by the kanji of the main verb.
/// Their web counts for kana include the auxiliary uses, so kana may lead by
/// this much and kanji still be usual for the main verb.
const AUXILIARIES: &str = "行来見置";
const AUXILIARY_MARGIN: f64 = 2.5;
const LARGEST: f64 = 4.0;

/// Places where kana is ordinary: 「〜ていく」「〜てみる」「うまくいく」「わけにはいかない」.
pub fn is_usual(previous: &str, word: &str) -> bool {
    match after(previous) {
        1 => true,
        2 => word == "いか",
        _ => false,
    }
}
/// All that `is_usual` asks of the word before: an exact search merges paths
/// whose word before is different but the same here.
pub fn after(previous: &str) -> u8 {
    match previous {
        "て" | "で" | "うまく" => 1,
        "は" | "も" => 2,
        _ => 0,
    }
}

/// `content` holds the contexts of nouns, verbs, adjectives and adverbs.
/// Particles and the like are left alone.
pub fn weigh(reading: &str, words: &mut [Word], content: &HashSet<u16>) {
    let (mut lexical, mut prior, mut margin) = (f64::INFINITY, f64::INFINITY, 0.0);
    for word in words.iter().filter(|word| content.contains(&word.left)) {
        if word
            .surface
            .chars()
            .any(|c| ('\u{3400}'..='\u{9fff}').contains(&c))
        {
            lexical = lexical.min(word.lexical);
            prior = prior.min(word.prior);
            // 「してはいけない」 is not 行ける.
            if word.surface.starts_with(|c| AUXILIARIES.contains(c)) && !reading.starts_with("いけ")
            {
                margin = AUXILIARY_MARGIN;
            }
        }
    }
    if lexical.is_infinite() {
        return;
    }
    for word in words {
        if word.surface.as_ref() == reading && content.contains(&word.left) {
            let preference = (word.lexical - lexical).min(word.prior - prior + margin);
            word.kana = STRENGTH * preference.clamp(0.0, LARGEST);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    fn word(surface: &str, left: u16, lexical: f64, prior: f64) -> Word {
        Word {
            surface: Arc::from(surface),
            left,
            right: 0,
            lexical,
            prior,
            kana: 0.0,
            word_id: 1,
            structural: 0,
        }
    }
    fn costs(reading: &str, mut words: Vec<Word>) -> Vec<f64> {
        weigh(reading, &mut words, &HashSet::from([1]));
        words.iter().map(|word| word.kana).collect()
    }
    #[test]
    fn kana_costs_more_only_where_both_sources_prefer_kanji() {
        let sleep = vec![word("寝る", 1, 16.5, 0.1), word("ねる", 1, 23.7, 3.4)];
        assert!(costs("ねる", sleep)[1] > 6.0);
        // UniDic prefers 事, but the web writes こと.
        let thing = vec![word("事", 1, 7.1, 3.0), word("こと", 1, 10.1, 0.1)];
        assert_eq!(costs("こと", thing), [0.0, 0.0]);
        // UniDic itself prefers kana.
        let exist = vec![word("有る", 1, 14.1, 0.1), word("ある", 1, 12.7, 0.2)];
        assert_eq!(costs("ある", exist), [0.0, 0.0]);
    }
    #[test]
    fn particles_and_words_without_kanji_are_untouched() {
        let particle = vec![word("値", 1, 5.0, 0.1), word("ね", 2, 9.0, 3.0)];
        assert_eq!(costs("ね", particle), [0.0, 0.0]);
        assert_eq!(costs("ふわ", vec![word("ふわ", 1, 20.0, 3.0)]), [0.0]);
    }
    #[test]
    fn auxiliary_verbs_allow_for_their_kana_uses() {
        let go = vec![word("行き", 1, 13.7, 0.9), word("いき", 1, 17.8, 1.1)];
        assert!(costs("いき", go)[1] > 5.0);
        let may = vec![word("行け", 1, 13.7, 0.9), word("いけ", 1, 17.8, 0.5)];
        assert_eq!(costs("いけ", may), [0.0, 0.0]);
        assert!(is_usual("て", "いき") && is_usual("うまく", "いく") && is_usual("は", "いか"));
        assert!(!is_usual("に", "いき") && !is_usual("は", "いき"));
    }
}
