//! Product, service and company names the dictionary lacks or ranks too low.
//! They join the ordinary search, so they also work inside a sentence.
use crate::Word;
use std::{collections::BTreeMap, ops::Bound, sync::Arc, sync::OnceLock};

const TABLE: &str = include_str!("../../../Data/names.tsv");
/// A well-known name already in the dictionary supplies the grammar of a
/// proper noun; every other name is treated like it.
pub const TEMPLATE: (&str, &str) = ("ぐーぐる", "グーグル");
/// UniDic cost of a familiar foreign name, and the step between spellings.
const COST: f64 = 5.0;
const STEP: f64 = 1.5;

fn index() -> &'static BTreeMap<&'static str, Vec<&'static str>> {
    static INDEX: OnceLock<BTreeMap<&str, Vec<&str>>> = OnceLock::new();
    INDEX.get_or_init(|| {
        TABLE
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| {
                let mut fields = line.split('\t');
                Some((fields.next()?, fields.collect()))
            })
            .collect()
    })
}

/// Spellings of a reading that is a name as a whole, in display order.
pub fn spellings(reading: &str) -> &'static [&'static str] {
    index().get(reading).map_or(&[], |names| names.as_slice())
}

/// Whether a longer name starts with `key`, so the search keeps going.
pub fn continues(key: &str) -> bool {
    index()
        .range::<str, _>((Bound::Excluded(key), Bound::Unbounded))
        .next()
        .is_some_and(|(reading, _)| reading.starts_with(key))
}

pub fn add(key: &str, words: &mut Vec<Word>, template: &Word) {
    let Some(names) = index().get(key) else {
        return;
    };
    // A spelling the dictionary knows lends its grammar and word statistics.
    let total = |word: &Word| word.lexical + word.prior;
    let known = words
        .iter()
        .filter(|word| names.contains(&word.surface.as_ref()))
        .min_by(|a, b| total(a).total_cmp(&total(b)))
        .cloned();
    let cost = known.as_ref().map_or(COST, |word| total(word).min(COST));
    let base = known.unwrap_or_else(|| template.clone());
    for (position, name) in names.iter().enumerate() {
        // The leading spelling stays as it is when nothing beats it already.
        if position == 0
            && words
                .iter()
                .any(|word| word.surface.as_ref() == *name && total(word) <= cost)
        {
            continue;
        }
        words.retain(|word| word.surface.as_ref() != *name);
        words.push(Word {
            surface: Arc::from(*name),
            lexical: cost + STEP * position as f64,
            prior: 0.0,
            kana: 0.0,
            ..base.clone()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn word(surface: &str, lexical: f64, left: u16) -> Word {
        Word {
            surface: Arc::from(surface),
            left,
            right: left,
            lexical,
            prior: 0.4,
            kana: 0.0,
            word_id: 7,
            structural: 0,
        }
    }
    #[test]
    fn missing_spellings_follow_the_known_one() {
        let mut words = vec![word("スラック", 4.0, 3)];
        add("すらっく", &mut words, &word("グーグル", 4.0, 9));
        assert_eq!(words.len(), 2);
        assert_eq!(words[1].surface.as_ref(), "Slack");
        assert_eq!((words[1].left, words[1].lexical), (3, 5.9));
    }
    #[test]
    fn unknown_names_use_the_template_and_others_are_untouched() {
        let mut words = Vec::new();
        add("のーしょん", &mut words, &word("グーグル", 4.0, 9));
        let surfaces: Vec<&str> = words.iter().map(|w| w.surface.as_ref()).collect();
        assert_eq!(surfaces, ["ノーション", "Notion"]);
        assert_eq!(spellings("のーしょん"), surfaces);
        assert!(spellings("ねこ").is_empty());
        assert!(words.iter().all(|w| w.left == 9));
        let mut plain = vec![word("猫", 4.0, 3)];
        add("ねこ", &mut plain, &word("グーグル", 4.0, 9));
        assert_eq!(plain.len(), 1);
    }
    #[test]
    fn listed_order_wins_over_dictionary_costs() {
        let mut words = vec![word("クロード", 9.0, 3), word("Claude", 11.0, 3)];
        add("くろーど", &mut words, &word("グーグル", 4.0, 9));
        let cost = |name| {
            let found: Vec<_> = words
                .iter()
                .filter(|w| w.surface.as_ref() == name)
                .collect();
            assert_eq!(found.len(), 1);
            found[0].lexical
        };
        assert_eq!((cost("クロード"), cost("Claude")), (5.0, 6.5));
    }
    #[test]
    fn prefixes_continue_only_toward_longer_names() {
        assert!(continues("のーし") && continues("のーしょ"));
        assert!(!continues("のーしょん") && !continues("ねこ"));
    }
    #[test]
    fn table_is_well_formed() {
        for (reading, names) in index() {
            assert!(!names.is_empty() && names.iter().all(|name| !name.is_empty()));
            assert!(reading
                .chars()
                .all(|c| ('ぁ'..='ゖ').contains(&c) || c == 'ー'));
        }
    }
}
