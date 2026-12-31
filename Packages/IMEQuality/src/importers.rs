//! Brings in what the repository holds already, without judging it again.
use crate::{
    candidate::{checked, choice, within, MAX_RECORDS},
    error::{refused, Error, Result},
    paths,
    store::{Record, Source, Store},
    table,
    value::Value,
};
use oreoreime_core::sha256;
use std::{collections::HashSet, path::Path};

/// The exclusions, the accepted spellings and their variants.
const EXCLUSIONS: &str = "Data/default-candidate-exclusions.tsv";
const POSITIVE: &str = "Tests/Fixtures/suggestion-positive-v1.json";
const VARIANTS: &str = "Tests/Fixtures/suggestion-accepted-variants-v1.json";
const COLUMNS: [&str; 7] = [
    "id", "reading", "surface", "match", "reason", "source", "scope",
];

struct Entry {
    record: String,
    item: usize,
    kind: &'static str,
    category: String,
    reading: String,
    surface: String,
    matches: Option<String>,
    original: String,
}

fn exclusions(data: &str) -> Result<Vec<Entry>> {
    let rows =
        table::rows(data, '\t', true).map_err(|e| Error::Refused(format!("not a table: {e}")))?;
    let Some((head, rows)) = rows.split_first().filter(|(head, _)| **head == COLUMNS) else {
        return refused(format!("the columns are not {}", COLUMNS.join(", ")));
    };
    let _ = head;
    let mut found = Vec::new();
    for (row, line) in rows.iter().zip(2..) {
        if row.len() != COLUMNS.len() {
            return refused(format!("line {line}: {} columns", row.len()));
        }
        for (name, value) in COLUMNS.iter().zip(row) {
            checked(value, &format!("line {line}, {name}"))?;
        }
        choice(
            &row[3],
            &format!("line {line}, match"),
            &["exact", "contains"],
        )?;
        let scopes = ["everywhere", "suggestions"];
        // Right when asked for, so neither right nor wrong here: the review that led to
        // it says so already.
        if choice(&row[6], &format!("line {line}, scope"), &scopes)? == "suggestions" {
            continue;
        }
        found.push(Entry {
            record: row[0].clone(),
            item: 0,
            kind: "excluded",
            category: "default-exclusion".into(),
            reading: row[1].clone(),
            surface: row[2].clone(),
            matches: Some(row[3].clone()),
            original: row.join("\t"),
        });
    }
    Ok(found)
}

fn accepted(data: &[u8], variants: bool) -> Result<Vec<Entry>> {
    let items = Value::parse_unique(data).map_err(|e| Error::Refused(format!("not JSON: {e}")))?;
    let items = items
        .as_list()
        .ok_or_else(|| Error::Refused("not a list".into()))?;
    let mut found = Vec::new();
    for (item, position) in items.iter().zip(1..) {
        let field = |name: &str| item[name].as_str();
        let surfaces = item["accepted"].as_list().filter(|list| !list.is_empty());
        let (Some(id), Some(category), Some(reading), Some(surfaces), 4) = (
            field("id"),
            field("category"),
            field("reading"),
            surfaces,
            item.pairs().len(),
        ) else {
            return refused(format!(
                "entry {position}: needs id, category, reading and accepted, and nothing else"
            ));
        };
        let kind = match (variants, category) {
            (false, _) => "accepted",
            // Set aside until someone decides; neither right nor wrong.
            (true, "deferred-do-not-delete") => "held",
            (true, _) => "variant",
        };
        for (index, surface) in surfaces.iter().enumerate() {
            found.push(Entry {
                record: id.into(),
                item: index,
                kind,
                category: category.into(),
                reading: reading.into(),
                surface: crate::candidate::text(surface, "surface")?.into(),
                matches: None,
                original: item.line(),
            });
        }
    }
    Ok(found)
}

/// One file of the repository; the same file again adds nothing.
fn import(store: &Store, root: &Path, name: &str) -> Result<()> {
    let data = paths::limited(root, &root.join(name), paths::MAX_FILE)?;
    let entries = match name {
        EXCLUSIONS => {
            let text = std::str::from_utf8(&data);
            exclusions(text.map_err(|_| Error::Refused("not UTF-8".into()))?)?
        }
        _ => accepted(&data, name == VARIANTS)?,
    };
    if entries.len() > MAX_RECORDS {
        return refused(format!("more than {MAX_RECORDS} records"));
    }
    let mut seen = HashSet::new();
    if let Some(twice) = entries.iter().find(|e| !seen.insert((&e.record, e.item))) {
        return refused(format!("{}: is there twice", twice.record));
    }
    let (source, added) = store.add_source(&Source {
        name,
        sha256: &sha256::hex(&data),
        kind: "repository",
        license: "MIT",
        origin: name,
        publishable: true,
    })?;
    for entry in entries.into_iter().filter(|_| added) {
        store.add_record(
            source,
            Record {
                record: &entry.record,
                item: entry.item,
                kind: entry.kind,
                category: &entry.category,
                reading: &entry.reading,
                surface: &entry.surface,
                matches: entry.matches.as_deref(),
                original: entry.original,
            },
        )?;
    }
    Ok(())
}

pub fn repository(store: &Store, root: &Path) -> Result<()> {
    store.db.transaction(|| {
        for name in [EXCLUSIONS, POSITIVE, VARIANTS] {
            import(store, root, name).map_err(|e| within(name, e))?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_files_are_refused() {
        let head = COLUMNS.join("\t");
        let row = "x\tあ\t亜\texact\tr\ts\teverywhere";
        assert_eq!(exclusions(&format!("{head}\n{row}\n")).unwrap().len(), 1);
        let only = row.replace("everywhere", "suggestions");
        assert!(exclusions(&format!("{head}\n{only}\n")).unwrap().is_empty());
        for bad in [
            String::new(),
            row.to_owned(),
            format!("{head}\nx\tあ"),
            format!("{head}\n{}", row.replace("exact", "near")),
            format!("{head}\n{}", row.replace("亜", "")),
            format!("{head}\n{}", row.replace("亜", "\"亜")),
        ] {
            assert!(exclusions(&bad).is_err(), "{bad}");
        }
        let item = r#"{"id":"a","category":"c","reading":"あ","accepted":["亜"]}"#;
        assert_eq!(
            accepted(format!("[{item}]").as_bytes(), false)
                .unwrap()
                .len(),
            1
        );
        for bad in [
            "{}".to_owned(),
            "[1]".into(),
            format!("[{}]", item.replace("[\"亜\"]", "[]")),
            format!("[{}]", item.replace("\"id\"", "\"id\":\"b\",\"id\"")),
            format!("[{}]", item.replace("\"id\"", "\"more\":1,\"id\"")),
        ] {
            assert!(accepted(bad.as_bytes(), false).is_err(), "{bad}");
        }
    }
}
