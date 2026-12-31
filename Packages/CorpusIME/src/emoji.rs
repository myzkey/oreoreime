//! Emoji for exact readings, from the table that `cargo xtask generate-emoji` writes.
use std::{collections::HashMap, sync::OnceLock};

const TABLE: &str = include_str!("../../../Data/emoji.tsv");
/// Ordinary words stay ahead: a few emoji follow the first words, and the
/// rest wait behind the words people are more likely to be looking for.
const WORDS_BEFORE: usize = 5;
const LEADING: usize = 3;
const REST_BEFORE: usize = 20;

pub fn candidates(reading: &str) -> &'static [&'static str] {
    static INDEX: OnceLock<HashMap<&str, Vec<&str>>> = OnceLock::new();
    INDEX
        .get_or_init(|| {
            TABLE
                .lines()
                .filter(|line| !line.starts_with('#'))
                .filter_map(|line| {
                    let mut fields = line.split('\t');
                    Some((fields.next()?, fields.collect()))
                })
                .collect()
        })
        .get(reading)
        .map_or(&[], Vec::as_slice)
}

/// Where each group of emoji goes: (words before it, how many emoji).
/// The neural worker receives the same plan, so both orders agree.
pub fn plan(reading: &str) -> [(usize, usize); 2] {
    if matches!(reading, "えもじ" | "かおもじ") {
        [(1, usize::MAX), (0, 0)]
    } else {
        [(WORDS_BEFORE, LEADING), (REST_BEFORE, usize::MAX)]
    }
}

pub fn placed(reading: &str) -> Vec<(usize, &'static str)> {
    let mut rest = candidates(reading).iter();
    let mut output = Vec::new();
    for (before, count) in plan(reading) {
        output.extend(rest.by_ref().take(count).map(|emoji| (before, *emoji)));
    }
    output
}

pub fn merge(reading: &str, ordinary: Vec<String>, limit: usize) -> Vec<String> {
    let emoji = placed(reading);
    if emoji.is_empty() {
        return ordinary;
    }
    // An emoji the dictionary also knows moves to its place in the plan.
    let words: Vec<String> = ordinary
        .into_iter()
        .filter(|word| !emoji.iter().any(|(_, e)| e == word))
        .collect();
    let mut output = Vec::with_capacity(words.len() + emoji.len());
    let mut next = 0;
    for (before, emoji) in emoji {
        let end = before.clamp(next, words.len().max(next));
        output.extend_from_slice(&words[next..end]);
        next = end;
        output.push(emoji.to_owned());
    }
    output.extend_from_slice(&words[next..]);
    output.truncate(limit);
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    fn words(count: usize) -> Vec<String> {
        (0..count).map(|n| format!("word-{n}")).collect()
    }
    #[test]
    fn everyday_readings_have_emoji() {
        for (reading, emoji) in [
            ("ねこ", "🐱"),
            ("わらい", "😂"),
            ("ありがとう", "🙏"),
            ("たんじょうび", "🎂"),
            ("みかづき", "🌙"),
            ("はーと", "❤\u{fe0f}"),
            ("えもじ", "😀"),
        ] {
            assert!(candidates(reading).contains(&emoji), "{reading}");
        }
        assert!(candidates("このねこ").is_empty());
    }
    #[test]
    fn words_stay_ahead_and_limits_hold() {
        let result = merge("ねこ", words(100), 100);
        assert_eq!(&result[..5], &words(5)[..]);
        assert_eq!(result[5], "🐱");
        assert_eq!(&result[8..23], &words(20)[5..]);
        assert_eq!(result.len(), 100);
        assert_eq!(merge("ねこ", vec!["猫".into()], 100)[..2], ["猫", "🐱"]);
        assert_eq!(merge("えもじ", words(9), 100)[1], "😀");
        assert_eq!(merge("てすと", words(9), 100), words(9));
        for limit in 1..=100 {
            assert!(merge("ねこ", words(100), limit).len() <= limit);
        }
    }
    #[test]
    fn emoji_from_the_dictionary_appear_once() {
        let mut ordinary = words(30);
        ordinary.insert(8, "🍣".into());
        let result = merge("すし", ordinary, 100);
        assert_eq!(result.iter().filter(|s| *s == "🍣").count(), 1);
        assert_eq!(result[5], "🍣");
    }
}
