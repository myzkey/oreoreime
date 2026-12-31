//! The last steps of a list of candidates, for `arrange` and for callers
//! without a ranking model. `Python/worker.py` does the same: change both.
use crate::{emoji, everyday, names, symbols, Alternative};
use std::collections::{HashMap, HashSet};
use unicode_normalization::UnicodeNormalization;

/// The most candidates of an answer.
pub const LONGEST: usize = 100;

/// What a reading as a whole adds to its candidates, or says of their order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extras {
    /// The spellings of a name, in their order.
    pub names: Vec<String>,
    /// What is usually meant.
    pub everyday: Option<String>,
    pub symbols: Vec<String>,
    /// How many words stay before the symbols.
    pub word_priority: usize,
    /// Each with the number of words before it.
    pub emoji: Vec<(usize, String)>,
}
impl Extras {
    /// READING is normalized.
    pub fn of(reading: &str) -> Self {
        let owned = |list: &[&str]| list.iter().map(|s| s.to_string()).collect();
        let emoji = emoji::placed(reading).into_iter();
        Self {
            names: owned(names::spellings(reading)),
            everyday: everyday::spelling(reading).map(str::to_owned),
            symbols: owned(symbols::candidates(reading)),
            word_priority: symbols::word_priority(reading),
            emoji: emoji.map(|(before, e)| (before, e.to_owned())).collect(),
        }
    }
    /// Adds what is not there yet, and moves what is.
    pub fn add_to(&self, words: Vec<String>, reading: &str) -> Vec<String> {
        let words = everyday::first(words, self.everyday.as_deref());
        let words = with_symbols(words, reading, &self.symbols, self.word_priority, LONGEST);
        with_emoji(words, &self.emoji, LONGEST)
    }
}

/// Puts names in their listed order, and symbols and emoji in their places.
pub fn ordered(words: Vec<String>, reading: &str) -> Vec<String> {
    let extras = Extras::of(reading);
    let order = name_order(&words, &extras.names);
    let words = order.into_iter().map(|i| words[i].clone()).collect();
    extras.add_to(words, reading)
}
/// Only the symbols and emoji, for what the search itself answers.
pub fn with_added(mut words: Vec<String>, reading: &str, limit: usize) -> Vec<String> {
    let symbols = symbols::candidates(reading);
    if symbols.is_empty() {
        words.truncate(limit);
    }
    let priority = symbols::word_priority(reading);
    let words = with_symbols(words, reading, symbols, priority, limit);
    with_emoji(words, &emoji::placed(reading), limit)
}
/// The places that the words come from when the spellings of one name are put in
/// their listed order, in the places they hold.
pub fn name_order<S: AsRef<str>>(words: &[S], names: &[String]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..words.len()).collect();
    if names.is_empty() {
        return order;
    }
    let listed = |place: &usize| names.iter().position(|n| n == words[*place].as_ref());
    let held: Vec<usize> = (0..words.len()).filter(|i| listed(i).is_some()).collect();
    let mut sorted = held.clone();
    sorted.sort_by_key(listed);
    for (place, from) in held.into_iter().zip(sorted) {
        order[place] = from;
    }
    order
}
fn with_symbols<S: AsRef<str>>(
    words: Vec<String>,
    reading: &str,
    symbols: &[S],
    priority: usize,
    limit: usize,
) -> Vec<String> {
    if symbols.is_empty() {
        return words;
    }
    let (first, rest) = words.split_at(priority.min(words.len()));
    let symbols = || symbols.iter().map(AsRef::as_ref);
    let literal = symbols().any(|s| s == reading).then_some(reading);
    let all = (first.iter().map(String::as_str))
        .chain(literal)
        .chain(symbols())
        .chain(rest.iter().map(String::as_str));
    let mut seen = HashSet::new();
    all.filter(|s| seen.insert(*s))
        .take(limit)
        .map(str::to_owned)
        .collect()
}
fn with_emoji<S: AsRef<str>>(
    mut words: Vec<String>,
    emoji: &[(usize, S)],
    limit: usize,
) -> Vec<String> {
    if emoji.is_empty() {
        return words;
    }
    // One that is also a word moves to its place.
    words.retain(|w| emoji.iter().all(|(_, e)| e.as_ref() != w));
    let mut words = words.into_iter();
    let (mut result, mut following) = (Vec::new(), 0);
    for (before, value) in emoji {
        result.extend(words.by_ref().take(before.saturating_sub(following)));
        following = following.max(*before);
        result.push(value.as_ref().to_owned());
    }
    result.extend(words);
    result.truncate(limit);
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
    fn many(count: usize) -> Vec<String> {
        (0..count).map(|n| format!("word-{n}")).collect()
    }
    #[test]
    fn names_keep_their_places_but_take_their_order() {
        let given = words(&["a", "x", "b", "c"]);
        let order = name_order(&given, &words(&["c", "z", "a"]));
        assert_eq!(order, [3, 1, 2, 0]);
        assert_eq!(name_order(&given, &[]), [0, 1, 2, 3]);
        assert_eq!(
            ordered(words(&["Slack", "x", "スラック"]), "すらっく")[1],
            "x"
        );
    }
    #[test]
    fn symbols_follow_the_words_that_come_first() {
        let many = many(100);
        assert_eq!(
            with_symbols::<&str>(many.clone(), "ほし", &[], 0, 100),
            many
        );
        let found = with_symbols(many.clone(), "ほし", &["☆", "★"], 10, 100);
        assert_eq!(found[..10], many[..10]);
        assert_eq!(found[10..12], ["☆", "★"]);
        assert_eq!(found.len(), 100);
        let given = words(&["「", "【", "other"]);
        let brackets = with_symbols(given, "「", &["「", "『", "【"], 0, 100);
        assert_eq!(brackets, ["「", "『", "【", "other"]);
    }
    #[test]
    fn emoji_appear_once_and_after_the_words_before_them() {
        let given = words(&["a", "😀", "b", "c"]);
        let found = with_emoji(given, &[(1, "😀"), (3, "😃")], 100);
        assert_eq!(found, ["a", "😀", "b", "c", "😃"]);
        let few = with_emoji(words(&["a"]), &[(4, "😀")], 100);
        assert_eq!(few, ["a", "😀"]);
    }
    #[test]
    fn the_search_adds_symbols_for_exact_readings_only() {
        for reading in ["すみかっこ", "すみつきかっこ", "[", "「", "かっこ"] {
            let found = with_added(words(&[reading]), reading, 100);
            assert!(found.iter().any(|s| s == "【" || s == "【】"));
        }
        assert!(with_added(vec![], "]", 100).contains(&"】".into()));
        let found = with_added(many(100), "ほし", 100);
        // Emoji of the same reading go between them.
        let at = |wanted: &str| found.iter().position(|s| s == wanted);
        assert!(at("word-9") < at("☆") && at("☆") < at("word-10"));
        let found = with_added(words(&["[", "【"]), "[", 100);
        assert_eq!(found.iter().filter(|s| *s == "【").count(), 1);
        assert_eq!(with_added(many(100), "この[もじ]", 100), many(100));
    }
    #[test]
    fn the_search_adds_emoji_after_the_first_words() {
        let found = with_added(many(100), "ねこ", 100);
        assert_eq!(found[..5], many(5));
        assert_eq!(found[5], "🐱");
        assert_eq!(found[8..23], many(20)[5..]);
        assert_eq!(found.len(), 100);
        assert_eq!(with_added(words(&["猫"]), "ねこ", 100)[..2], ["猫", "🐱"]);
        assert_eq!(with_added(many(9), "えもじ", 100)[1], "😀");
        assert_eq!(with_added(many(9), "てすと", 100), many(9));
        let mut known = many(30);
        known.insert(8, "🍣".into());
        let found = with_added(known, "すし", 100);
        assert_eq!(found.iter().filter(|s| *s == "🍣").count(), 1);
        assert_eq!(found[5], "🍣");
    }
    #[test]
    fn the_search_keeps_its_limit() {
        for limit in 1..=100 {
            for reading in ["ねこ", "きごう", "やじるし", "てすと"] {
                assert!(with_added(many(100), reading, limit).len() <= limit);
            }
        }
    }
}
