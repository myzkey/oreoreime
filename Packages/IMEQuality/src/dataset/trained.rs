//! The text that the language models were trained with. A sentence that stands in it
//! word for word is not new to them, and no set may have it.
use super::{
    item::Item,
    overlap::Index,
    plan::Trained,
    text::{bare, sentences, tidy},
};
use crate::{
    error::{refused, Result},
    parquet, paths,
};
use oreoreime_core::sha256;
use std::{collections::HashSet, path::Path};

/// Gives every sentence of the text as the sets would have it, and every line that
/// has more than one. The number of articles is returned.
fn each(set: &Trained, root: &Path, data: &Path, see: &mut dyn FnMut(&str)) -> Result<usize> {
    let bytes = paths::read(&set.path(root, data))?;
    if sha256::hex(&bytes) != set.sha256 {
        return refused(format!("{}: not the file that the plan names", set.name));
    }
    parquet::column(&bytes, &set.column, &mut |article| {
        for line in article.lines() {
            let parts = sentences(line, false);
            for part in &parts {
                see(&bare(&tidy(part)));
            }
            if parts.len() > 1 {
                see(&bare(&tidy(line)));
            }
        }
    })
}

/// Which of these sentences stand in the text as they are.
pub fn known(
    sets: &[Trained],
    root: &Path,
    data: &Path,
    wanted: &HashSet<&str>,
) -> Result<HashSet<String>> {
    let mut found = HashSet::new();
    for set in sets {
        each(set, root, data, &mut |sentence| {
            if wanted.contains(sentence) && !found.contains(sentence) {
                found.insert(sentence.to_owned());
            }
        })?;
    }
    Ok(found)
}

/// What the finished sets share with the text: for each, how many inputs stand in it,
/// and how many more are nearly the same as a sentence of it.
pub fn shared(
    sets: &[Trained],
    root: &Path,
    data: &Path,
    near: f64,
    finished: &[(&str, Vec<&Item>)],
) -> Result<Vec<(String, usize, usize)>> {
    let all: Vec<&str> = finished
        .iter()
        .flat_map(|(_, items)| items.iter().map(|item| item.surface.as_str()))
        .collect();
    let index = Index::new(near, all.iter().copied());
    let wanted: HashSet<&str> = all.iter().copied().collect();
    let (mut same, mut alike) = (HashSet::new(), HashSet::new());
    for set in sets {
        each(set, root, data, &mut |sentence| {
            if let Some(&one) = wanted.get(sentence) {
                same.insert(one);
            }
            alike.extend(index.alike(sentence));
        })?;
    }
    let mut first = 0;
    Ok(finished
        .iter()
        .map(|(name, items)| {
            let place = first..first + items.len();
            first = place.end;
            let there = place.clone().filter(|&at| same.contains(all[at])).count();
            let near = place
                .filter(|at| alike.contains(at) && !same.contains(all[*at]))
                .count();
            (name.to_string(), there, near)
        })
        .collect())
}
