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

#[cfg(test)]
mod tests {
    use super::*;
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
}
