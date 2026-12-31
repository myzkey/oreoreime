//! Division for cross validation. What belongs together (a sentence and all its
//! candidates, inputs made from one word) is never on both sides.
use crate::{calibration::Calibration, chance::Chance, table::Table};
use std::collections::BTreeMap;

/// For each row, which of COUNT folds it is measured in.
pub fn by_family(families: &[String], count: usize, seed: u64) -> Vec<usize> {
    let mut sizes: BTreeMap<&str, usize> = BTreeMap::new();
    for family in families {
        *sizes.entry(family).or_default() += 1;
    }
    let mut order: Vec<(&str, usize)> = sizes.into_iter().collect();
    Chance::new(seed).shuffle(&mut order);
    // The largest first, each to the smallest fold: folds of about one size.
    order.sort_by_key(|(_, size)| std::cmp::Reverse(*size));
    let mut held = vec![0; count.max(1)];
    let mut fold_of = BTreeMap::new();
    for (family, size) in order {
        let least = (0..held.len()).min_by_key(|fold| held[*fold]).unwrap_or(0);
        held[least] += size;
        fold_of.insert(family, least);
    }
    families.iter().map(|f| fold_of[f.as_str()]).collect()
}

/// A score for each row by a model that saw none of its family. FIT gives the
/// scorer for the rows it is trained with.
pub fn cross<S: Fn(&[f64]) -> f64>(
    table: &Table,
    folds: &[usize],
    fit: impl Fn(&Table) -> S,
) -> Vec<f64> {
    let mut scores = vec![0.0; table.len()];
    let count = folds.iter().max().map_or(0, |last| last + 1);
    for fold in 0..count {
        let inside = |wanted: bool| {
            let places = (0..table.len()).filter(move |at| (folds[*at] == fold) == wanted);
            places.collect::<Vec<_>>()
        };
        let score = fit(&table.chosen(&inside(false)));
        for at in inside(true) {
            scores[at] = score(table.row(at));
        }
    }
    scores
}

/// The calibration of a model from the scores that `cross` gave.
pub fn calibrated(table: &Table, scores: &[f64]) -> Calibration {
    Calibration::fit(scores, &table.labels, &table.weights)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_family_is_never_divided_and_folds_are_alike() {
        let mut chance = Chance::new(4);
        let families: Vec<String> = (0..1000).map(|_| chance.below(170).to_string()).collect();
        let folds = by_family(&families, 5, 137);
        let mut seen = BTreeMap::new();
        for (family, fold) in families.iter().zip(&folds) {
            assert_eq!(seen.entry(family).or_insert(fold), &fold);
        }
        for fold in 0..5 {
            let size = folds.iter().filter(|f| **f == fold).count();
            assert!((195..=205).contains(&size), "{size}");
        }
        assert_eq!(folds, by_family(&families, 5, 137));
        assert_ne!(folds, by_family(&families, 5, 138));
    }
    #[test]
    fn no_row_is_scored_by_a_model_that_saw_its_family() {
        let mut table = Table::new(1);
        for at in 0..60 {
            let family = (at / 3) as f64;
            table
                .push(&[family], at % 2 == 0, 1.0, &family.to_string())
                .unwrap();
        }
        let folds = by_family(&table.families, 4, 1);
        // "Trained", it knows what it saw.
        let scores = cross(&table, &folds, |seen| {
            let seen: Vec<f64> = seen.rows().map(|row| row[0]).collect();
            move |row: &[f64]| f64::from(seen.contains(&row[0]))
        });
        assert_eq!(scores, [0.0; 60]);
    }
}
