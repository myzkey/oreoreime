//! Everyday words that the statistics rank below something rare: 「きのせい」 is
//! 「気のせい」. Only for a reading that is nothing else, so sentences stay as
//! they are.
use std::{collections::HashMap, sync::OnceLock};

const TABLE: &str = include_str!("../../../Data/everyday.tsv");

/// What is meant by a reading, if the table has it.
pub fn spelling(reading: &str) -> Option<&'static str> {
    static INDEX: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    INDEX
        .get_or_init(|| {
            let lines = TABLE.lines().filter(|line| !line.starts_with('#'));
            lines.filter_map(|line| line.split_once('\t')).collect()
        })
        .get(reading)
        .copied()
}
/// Puts it first. What the search did not find is added.
pub fn first(mut words: Vec<String>, spelling: Option<&str>) -> Vec<String> {
    if let Some(spelling) = spelling {
        words.retain(|w| w != spelling);
        words.insert(0, spelling.to_owned());
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn everyday_words_come_first_for_their_own_reading_only() {
        assert_eq!(spelling("きのせい"), Some("気のせい"));
        assert_eq!(spelling("きのせいで"), None);
        let words = |list: &[&str]| list.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let found = first(words(&["キノ生", "気のせい"]), Some("気のせい"));
        assert_eq!(found, ["気のせい", "キノ生"]);
        assert_eq!(first(words(&["猫"]), None), ["猫"]);
    }
    #[test]
    fn table_is_well_formed() {
        let mut seen = std::collections::HashSet::new();
        for line in TABLE.lines().filter(|line| !line.starts_with('#')) {
            let (reading, spelling) = line.split_once('\t').expect(line);
            assert!(seen.insert(reading) && !spelling.is_empty(), "{line}");
            assert!(
                reading
                    .chars()
                    .all(|c| ('ぁ'..='ゖ').contains(&c) || c == 'ー'),
                "{line}"
            );
        }
    }
}
