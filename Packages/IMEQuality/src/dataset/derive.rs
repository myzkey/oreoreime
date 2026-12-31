//! Inputs made by a rule from others of the same set: slips of the finger, sentences
//! with their marks, and the beginnings of what is typed.
use super::{item::Item, text};
use crate::order::Order;
use serde::Serialize;
use std::collections::HashSet;

const SHORTEST: usize = 6;
const LONGEST: usize = 40;

fn made(base: &Item, rule: &str, category: &str, reading: String, surface: String) -> Item {
    Item {
        id: format!("{}!{rule}", base.id),
        reading,
        surface,
        category: Some(category.into()),
        from: Some(base.id.clone()),
        rule: Some(rule.into()),
        ..base.clone()
    }
}

/// One slip: a kana left out, typed twice, or changed with the next, as in
/// generate.py. What was meant stays the answer; it may not be the only sensible
/// one. None if the slip gives something that is a right input itself.
pub fn slip(base: &Item, order: &Order, right: &HashSet<String>) -> Option<Item> {
    let moras = text::moras(&base.reading);
    if !(SHORTEST..=LONGEST).contains(&moras.len()) || !base.reading.chars().all(text::is_hiragana)
    {
        return None;
    }
    let rule = ["dropped", "doubled", "swapped"][order.pick("slip", &base.id, 3)];
    // Not the first: nobody goes on after that.
    let at = 1 + order.pick("slip at", &base.id, moras.len() - 2);
    let mut typed = moras.clone();
    match rule {
        "dropped" => drop(typed.remove(at)),
        "doubled" => typed.insert(at, moras[at].clone()),
        _ => typed.swap(at, at + 1),
    }
    let reading = typed.concat();
    (reading != base.reading && !right.contains(&reading))
        .then(|| made(base, rule, "typo", reading, base.surface.clone()))
}

pub fn marked(base: &Item, (surface, reading): &(String, String)) -> Item {
    made(base, "marks", "mixed", reading.clone(), surface.clone())
}

/// What is typed so far of an input. There is no right answer for it: it is for
/// the stability of the candidates while typing, and in a file of its own.
#[derive(Serialize)]
pub struct Beginning {
    pub from: String,
    pub family: Option<String>,
    pub category: Option<String>,
    pub readings: Vec<String>,
}

pub fn beginnings(base: &Item) -> Beginning {
    let moras = text::moras(&base.reading);
    let readings = (1..moras.len()).map(|end| moras[..end].concat()).collect();
    Beginning {
        from: base.id.clone(),
        family: base.family.clone(),
        category: base.category.clone(),
        readings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(id: &str) -> Item {
        Item {
            id: id.into(),
            reading: "きょうはあめがふる".into(),
            surface: "今日は雨が降る".into(),
            family: Some("f".into()),
            category: Some("general".into()),
            ..Item::default()
        }
    }

    #[test]
    fn a_slip_is_one_mora_and_keeps_its_family() {
        let order = Order::new(1, 1);
        let mut rules = HashSet::new();
        for n in 0..40 {
            let base = base(&format!("x/{n}"));
            let slip = slip(&base, &order, &HashSet::new()).unwrap();
            let (before, after) = (
                text::moras(&base.reading).len(),
                text::moras(&slip.reading).len(),
            );
            assert!(before.abs_diff(after) <= 1 && slip.reading.starts_with("きょ"));
            assert_eq!(
                (slip.surface.as_str(), slip.family.as_deref()),
                ("今日は雨が降る", Some("f"))
            );
            assert_eq!(
                (slip.from.as_deref(), slip.category.as_deref()),
                (Some(base.id.as_str()), Some("typo"))
            );
            assert!(super::slip(&base, &order, &HashSet::from([slip.reading.clone()])).is_none());
            rules.insert(slip.rule);
        }
        assert_eq!(rules.len(), 3);
    }

    #[test]
    fn beginnings_do_not_cut_a_sound() {
        let found = beginnings(&base("x"));
        assert_eq!(found.readings[..2], ["きょ", "きょう"]);
        assert_eq!(found.readings.len(), 7);
    }
}
