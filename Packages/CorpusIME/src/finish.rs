//! The last steps of a list of candidates, for callers without a ranking model.
//! `Python/worker.py` does the same after ranking: change both.
use crate::{emoji, everyday, names, symbols, Alternative};
use std::collections::{HashMap, HashSet};
use unicode_normalization::UnicodeNormalization;

/// Puts names in their listed order, and symbols and emoji in their places.
pub fn ordered(words: Vec<String>, reading: &str) -> Vec<String> {
    let words = with_names(words, names::spellings(reading));
    let words = everyday::first(words, everyday::spelling(reading));
    let symbols = symbols::candidates(reading);
    let words = with_symbols(words, reading, symbols, symbols::word_priority(reading));
    with_emoji(words, &emoji::placed(reading))
}
fn with_names(words: Vec<String>, names: &[&str]) -> Vec<String> {
    let mut listed = names.iter().filter(|n| words.iter().any(|w| w == *n));
    let mut result = Vec::with_capacity(words.len());
    for word in &words {
        let name = names.contains(&word.as_str()).then(|| listed.next());
        result.push(name.flatten().map_or(word.clone(), |n| n.to_string()));
    }
    result
}
fn with_symbols(
    words: Vec<String>,
    reading: &str,
    symbols: &[&str],
    priority: usize,
) -> Vec<String> {
    if symbols.is_empty() {
        return words;
    }
    let (first, rest) = words.split_at(priority.min(words.len()));
    let literal = symbols.contains(&reading).then_some(reading);
    let all = (first.iter().map(String::as_str))
        .chain(literal)
        .chain(symbols.iter().copied())
        .chain(rest.iter().map(String::as_str));
    let mut seen = HashSet::new();
    all.filter(|s| seen.insert(*s))
        .take(100)
        .map(str::to_owned)
        .collect()
}
fn with_emoji(mut words: Vec<String>, emoji: &[(usize, &str)]) -> Vec<String> {
    if emoji.is_empty() {
        return words;
    }
    words.retain(|w| emoji.iter().all(|(_, e)| e != w));
    let mut words = words.into_iter();
    let (mut result, mut following) = (Vec::new(), 0);
    for (before, value) in emoji {
        result.extend(words.by_ref().take(before.saturating_sub(following)));
        following = following.max(*before);
        result.push(value.to_string());
    }
    result.extend(words);
    result.truncate(100);
    result
}
/// The phrases of each candidate, from its best path; none for added ones.
pub fn phrases(
    candidates: &[String],
    alternatives: &[Alternative],
) -> Vec<Option<Vec<(usize, String)>>> {
    let mut table = HashMap::new();
    for value in alternatives.iter().filter(|a| !a.phrases.is_empty()) {
        let surface: String = value.surface.nfc().collect();
        table.entry(surface).or_insert(&value.phrases);
    }
    let normal = |p: &(usize, String)| (p.0, p.1.nfc().collect());
    candidates
        .iter()
        .map(|c| table.get(c).map(|found| found.iter().map(normal).collect()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn words(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| v.to_string()).collect()
    }
    #[test]
    fn names_keep_their_places_but_take_their_order() {
        let found = with_names(words(&["a", "x", "b", "c"]), &["c", "z", "a"]);
        assert_eq!(found, ["c", "x", "b", "a"]);
    }
    #[test]
    fn symbols_follow_the_words_that_come_first() {
        let many: Vec<String> = (0..100).map(|i| format!("word-{i}")).collect();
        assert_eq!(with_symbols(many.clone(), "ほし", &[], 0), many);
        let found = with_symbols(many.clone(), "ほし", &["☆", "★"], 10);
        assert_eq!(found[..10], many[..10]);
        assert_eq!(found[10..12], ["☆", "★"]);
        assert_eq!(found.len(), 100);
        let brackets = with_symbols(words(&["「", "【", "other"]), "「", &["「", "『", "【"], 0);
        assert_eq!(brackets, ["「", "『", "【", "other"]);
    }
    #[test]
    fn emoji_appear_once_and_after_the_words_before_them() {
        let found = with_emoji(words(&["a", "😀", "b", "c"]), &[(1, "😀"), (3, "😃")]);
        assert_eq!(found, ["a", "😀", "b", "c", "😃"]);
        assert_eq!(with_emoji(words(&["a"]), &[(4, "😀")]), ["a", "😀"]);
    }
}
