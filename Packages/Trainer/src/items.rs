//! Readings whose right spelling is known, from the files that they are kept in.
use crate::Result;
use oreoreime_quality::dataset::text::is_kanji;
use serde_json::Value;
use std::{collections::HashSet, path::Path};
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub family: String,
    /// What it is an example of.
    pub group: String,
    pub reading: String,
    /// Empty when nobody said what is right, as for what is still being typed.
    pub right: Vec<String>,
}

/// Sets that decide once. Nothing here opens them, whatever the reason.
fn is_closed(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let closed = ["holdout", "release", "reserve", "external", "inspected"];
    closed.iter().any(|word| name.to_lowercase().contains(word))
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(|s| s.nfc().collect())
}

/// Lists of `[reading, surface]`, lists of objects, or one object on each line.
/// Rows that say they belong to a holdout are left out.
pub fn read(path: &Path) -> Result<Vec<Item>> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if is_closed(path) {
        return Err(format!("{name} is not for development"));
    }
    let wrong = || format!("{name}: not a list of readings");
    let whole = std::fs::read_to_string(path).map_err(|e| format!("{name}: {e}"))?;
    let rows: Vec<Value> = if whole.trim_start().starts_with('[') {
        serde_json::from_str(&whole).map_err(|_| wrong())?
    } else {
        let lines = whole.lines().map(serde_json::from_str);
        lines
            .collect::<std::result::Result<_, _>>()
            .map_err(|_| wrong())?
    };
    let mut items = Vec::new();
    for (at, row) in rows.iter().enumerate() {
        if row["split"] == "holdout" {
            continue;
        }
        let (reading, right) = match row.as_array() {
            Some(pair) => (pair.first(), pair.get(1).into_iter().collect()),
            None => {
                let accepted = row["accepted"].as_array().into_iter().flatten();
                let right = row.get("surface").into_iter().chain(accepted);
                (row.get("reading"), right.collect::<Vec<_>>())
            }
        };
        let reading = reading.and_then(text).ok_or_else(wrong)?;
        let field = |field: &str, otherwise: &str| text(&row[field]).unwrap_or(otherwise.into());
        items.push(Item {
            id: field("id", &format!("{name}#{at}")),
            family: field("family", &reading),
            group: field("category", "sentence"),
            right: right.into_iter().filter_map(text).collect(),
            reading,
        });
    }
    Ok(items)
}

/// The approved rows of `Data/orthographic-variants.tsv`: spellings that are as
/// right as the one written, and whether the first may stand after a kanji.
pub struct Variants(Vec<(String, String, bool)>);

/// As many spellings of one text as `sentences.py` makes at most.
const MOST: usize = 512;

impl Variants {
    pub fn parse(table: &str) -> Result<Self> {
        let mut lines = table.lines();
        if lines.next() != Some("id\twritten\tvariant\tguard\tbasis\tstatus") {
            return Err("The variants have other columns".into());
        }
        let mut rows = Vec::new();
        for line in lines {
            let fields: Vec<&str> = line.split('\t').collect();
            let [_, written, variant, guard, _, status] = fields[..] else {
                return Err("A row of the variants is cut off".into());
            };
            if status == "approved" {
                rows.push((written.into(), variant.into(), guard == "any"));
            }
        }
        Ok(Self(rows))
    }

    /// All ways to write TEXT that are approved, itself too.
    pub fn of(&self, text: &str) -> Vec<String> {
        let (mut done, mut todo) = (vec![text.to_owned()], vec![text.to_owned()]);
        let mut seen: HashSet<String> = done.iter().cloned().collect();
        while let Some(current) = todo.pop().filter(|_| done.len() < MOST) {
            for (written, variant, anywhere) in &self.0 {
                for (old, new, free) in [(written, variant, *anywhere), (variant, written, true)] {
                    for (start, _) in current.char_indices() {
                        let before = current[..start].chars().next_back();
                        let fits = free || !before.is_some_and(is_kanji);
                        let Some(rest) = current[start..].strip_prefix(old.as_str()) else {
                            continue;
                        };
                        let made = format!("{}{new}{rest}", &current[..start]);
                        if fits && done.len() < MOST && seen.insert(made.clone()) {
                            done.push(made.clone());
                            todo.push(made);
                        }
                    }
                }
            }
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holdouts_are_not_opened() {
        for name in [
            "holdout.json",
            "fresh-holdout-2.json",
            "release-holdout.json",
            "external-holdout.json",
        ] {
            let error = read(Path::new(name)).unwrap_err();
            assert!(error.contains("not for development"), "{error}");
        }
        let path = std::env::temp_dir().join(format!("trainer-items-{}", std::process::id()));
        let row =
            |split: &str| format!(r#"{{"reading":"か","accepted":["蚊"],"split":"{split}"}}"#);
        std::fs::write(&path, row("train") + "\n" + &row("holdout")).unwrap();
        let items = read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].right, ["蚊"]);
    }

    #[test]
    fn variants_go_both_ways_and_heed_their_guard() {
        let table = "id\twritten\tvariant\tguard\tbasis\tstatus\n\
                     1\t事\tこと\tnot-after-kanji\tx\tapproved\n\
                     2\t下さい\tください\tany\tx\tapproved\n\
                     3\t時\tとき\tany\tx\tproposed\n";
        let variants = Variants::parse(table).unwrap();
        let mut found = variants.of("見る事が出来る時に来て下さい");
        found.sort();
        assert_eq!(found.len(), 4);
        assert!(found.contains(&"見ることが出来る時に来てください".to_owned()));
        assert_eq!(variants.of("仕事"), ["仕事"]);
        assert_eq!(variants.of("すること").len(), 2);
    }
}
