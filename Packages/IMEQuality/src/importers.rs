//! Brings in what the repository holds already, without judging it again.
use crate::{
    candidate::{checked, choice, within, MAX_RECORDS},
    error::{about, refused, Error, Result},
    generate::{self, Made},
    object, paths,
    store::{Record, Source, Store},
    table,
    value::Value,
};
use oreoreime_core::sha256;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

/// The files of the repository: exclusions, accepted spellings and their variants.
const REPOSITORY: [(&str, &str); 3] = [
    ("exclusions", "Data/default-candidate-exclusions.tsv"),
    ("positive", "Tests/Fixtures/suggestion-positive-v1.json"),
    (
        "variants",
        "Tests/Fixtures/suggestion-accepted-variants-v1.json",
    ),
];
/// What a file of its own may be; `inputs` and `labels` have more than one file.
pub const KINDS: [&str; 5] = ["exclusions", "positive", "variants", "inputs", "labels"];
pub const COLUMNS: [&str; 7] = [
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

/// What was brought in, and how much of it was new.
fn counted(name: &str, records: usize, added: usize) -> Value {
    object! {"name": name, "records": records, "added": added}
}

fn entries(kind: &str, data: &[u8]) -> Result<Vec<Entry>> {
    let entries = if kind == "exclusions" {
        let text = std::str::from_utf8(data);
        exclusions(text.map_err(|_| Error::Refused("not UTF-8".into()))?)?
    } else {
        accepted(data, kind == "variants")?
    };
    if entries.len() > MAX_RECORDS {
        return refused(format!("more than {MAX_RECORDS} records"));
    }
    let mut seen = HashSet::new();
    if let Some(twice) = entries.iter().find(|e| !seen.insert((&e.record, e.item))) {
        return refused(format!("{}: is there twice", twice.record));
    }
    Ok(entries)
}

/// Where a file from elsewhere comes from, and what may be done with it.
#[derive(Default)]
pub struct Terms<'a> {
    pub license: Option<&'a str>,
    pub origin: Option<&'a str>,
}

/// One file in one transaction; the same file again adds nothing.
pub fn file(store: &Store, root: &Path, kind: &str, path: &Path, terms: &Terms) -> Result<Value> {
    let place = paths::readable(root, path)?;
    let top = root.canonicalize().map_err(about(root))?;
    let own = place
        .strip_prefix(&top)
        .ok()
        .filter(|name| !name.starts_with("build"))
        .map(|name| name.to_string_lossy().into_owned());
    let license = terms.license.filter(|text| !text.is_empty());
    let origin = terms.origin.filter(|text| !text.is_empty());
    if own.is_none() && (license.is_none() || origin.is_none()) {
        let name = place.display();
        return refused(format!(
            "{name}: files from elsewhere need --license and --origin"
        ));
    }
    let ours = own.is_some();
    let last = || place.file_name().unwrap_or_default().to_string_lossy();
    let name = own.unwrap_or_else(|| last().into_owned());
    let data = paths::limited(root, &place, paths::MAX_FILE)?;
    let work = || {
        let entries = entries(kind, &data)?;
        let count = entries.len();
        let (source, added) = store.add_source(&Source {
            name: &name,
            sha256: &sha256::hex(&data),
            kind: if ours { "repository" } else { "licensed" },
            license: license.unwrap_or("MIT"),
            origin: origin.unwrap_or(&name),
            publishable: ours,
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
        Ok(counted(&name, count, if added { count } else { 0 }))
    };
    store.db.transaction(work).map_err(|e| within(&name, e))
}

pub fn repository(store: &Store, root: &Path) -> Result<Vec<Value>> {
    store.db.transaction(|| {
        let one = |(kind, name)| file(store, root, kind, &root.join(name), &Terms::default());
        REPOSITORY.into_iter().map(one).collect()
    })
}

// Inputs that were made --------------------------------------------------------

/// What describes a file of inputs stands beside it.
pub fn manifest_of(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".manifest.json");
    name.into()
}

pub fn write_inputs(root: &Path, path: &Path, made: &Made) -> Result<()> {
    let place = paths::new(root, path)?;
    let beside = paths::new(root, &manifest_of(&place))?;
    paths::put(&place, generate::encode(&made.records).as_bytes())?;
    paths::put(&beside, (made.manifest.sorted(2) + "\n").as_bytes())
}

pub struct Inputs {
    pub records: Vec<Value>,
    pub manifest: Value,
    /// What was brought in.
    pub counts: Value,
}

/// Only what this version of the generator makes: it is made again and compared, so that
/// nothing else, such as what somebody typed, gets in by mistake.
pub fn inputs(store: &Store, root: &Path, path: &Path) -> Result<Inputs> {
    let name = path.display();
    let data = paths::limited(root, path, paths::MAX_FILE)?;
    let manifest = paths::limited(root, &manifest_of(path), 1 << 20)?;
    let damaged = || Error::Refused(format!("{name}: its manifest is damaged"));
    let manifest = Value::parse_unique(&manifest).map_err(|_| damaged())?;
    let number = |name: &str| manifest[name].as_int().ok_or_else(damaged);
    let prefixes = manifest["include_prefixes"].as_bool().ok_or_else(damaged)?;
    let (count, seed) = (number("count")?, number("seed")?);
    let made = generate::generate(root, count, seed, prefixes)?;
    if made.manifest != manifest || generate::encode(&made.records).as_bytes() != data {
        return refused(format!(
            "{name}: not what the generator makes now; generate it again"
        ));
    }
    let more = if prefixes { "/prefixes" } else { "" };
    let name = format!("inputs/{}/{seed}/{count}{more}", generate::VERSION);
    let text = |name: &str| manifest[name].as_str().unwrap_or_default();
    let new = store.db.transaction(|| {
        store.add_manifest("inputs", &manifest)?;
        let (source, added) = store.add_source(&Source {
            name: &name,
            sha256: &sha256::hex(&data),
            kind: "synthetic",
            license: text("license"),
            origin: text("origin"),
            publishable: true,
        })?;
        let new = store.add_inputs(source, &made.records)?;
        for record in made.records.iter().filter(|_| added) {
            let text = |name: &str| record[name].as_str().unwrap_or_default();
            for (item, surface) in record["accepted"].items().enumerate() {
                store.add_record(
                    source,
                    Record {
                        record: text("id"),
                        item,
                        kind: "accepted",
                        category: text("category"),
                        reading: text("reading"),
                        surface: surface.as_str().unwrap_or_default(),
                        matches: None,
                        original: record.line(),
                    },
                )?;
            }
        }
        Ok(new)
    })?;
    Ok(Inputs {
        counts: counted(&name, made.records.len(), new),
        records: made.records,
        manifest,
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

    fn count(store: &Store, table: &str) -> i64 {
        store.counts().unwrap()[table].as_int().unwrap()
    }

    #[test]
    fn the_repository_is_taken_over_word_for_word_and_once() {
        let (root, store) = (paths::root().unwrap(), Store::in_memory().unwrap());
        let first = repository(&store, &root).unwrap();
        let added = |found: &[Value]| {
            found
                .iter()
                .map(|one| one["added"].as_int().unwrap())
                .sum::<i64>()
        };
        assert!(added(&first) > 600);
        assert_eq!(added(&repository(&store, &root).unwrap()), 0);
        assert_eq!(added(&first), count(&store, "source_records"));
        let sql = "SELECT original FROM source_records WHERE kind='excluded' ORDER BY rowid";
        let rows = store.db.all(sql, &[]).unwrap();
        let table = std::fs::read_to_string(root.join(REPOSITORY[0].1)).unwrap();
        let everywhere = table
            .lines()
            .skip(1)
            .filter(|line| line.ends_with("everywhere"));
        assert!(rows.iter().map(|row| row.text("original")).eq(everywhere));
        // Bringing something in labels nothing.
        assert_eq!(
            (count(&store, "proposals"), count(&store, "reviews")),
            (0, 0)
        );
        assert!(crate::validate::problems(&store)
            .unwrap()
            .iter()
            .all(|one| !one.error));
    }

    #[test]
    fn files_from_elsewhere_need_their_terms_and_the_last_one_counts() {
        let folder = crate::store::tests::Folder::new("import");
        let (root, store) = (paths::root().unwrap(), Store::in_memory().unwrap());
        let path = folder.0.join("x.tsv");
        let write = |surface: &str| {
            let text = format!(
                "{}\na\tあ\t{surface}\texact\tr\ts\teverywhere\n",
                COLUMNS.join("\t")
            );
            std::fs::write(&path, text).unwrap();
        };
        write("一");
        let none = file(&store, &root, "exclusions", &path, &Terms::default());
        assert!(matches!(none, Err(Error::Refused(_))));
        let terms = Terms {
            license: Some("MIT"),
            origin: Some("test"),
        };
        for surface in ["一", "二", "一"] {
            write(surface);
            file(&store, &root, "exclusions", &path, &terms).unwrap();
            let rows = store
                .db
                .all("SELECT surface FROM current_records", &[])
                .unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].text("surface"), surface);
        }
        assert_eq!(count(&store, "source_records"), 2);
        // One bad row, and nothing of the file is taken.
        write("三\texact\tr\ts\teverywhere\nb\tい\t\"亜\n\"");
        assert!(file(&store, &root, "exclusions", &path, &terms).is_err());
        assert_eq!(count(&store, "sources"), 2);
    }

    #[test]
    fn input_is_brought_in_once_and_nothing_else_is() {
        let folder = crate::store::tests::Folder::new("inputs");
        let (root, store) = (paths::root().unwrap(), Store::in_memory().unwrap());
        let path = folder.0.join("i.jsonl");
        let made = generate::generate(&root, 200, 5, true).unwrap();
        write_inputs(&root, &path, &made).unwrap();
        assert!(matches!(
            write_inputs(&root, &path, &made),
            Err(Error::Unsafe(_))
        ));
        let data = std::fs::read(&path).unwrap();
        let first = data.split_inclusive(|byte| *byte == b'\n').next().unwrap();
        let more = String::from_utf8_lossy(first).replace("synthetic-", "typed-");
        std::fs::write(&path, [&data[..], more.as_bytes()].concat()).unwrap();
        let error = inputs(&store, &root, &path).err().unwrap().to_string();
        assert!(error.contains("generate it again"), "{error}");
        std::fs::write(&path, &data).unwrap();
        let place = manifest_of(&path);
        for (name, value) in [
            ("license", Value::from("other")),
            ("count", 199i64.into()),
            ("seed", "x".into()),
            ("generator", 9i64.into()),
        ] {
            let mut other = made.manifest.clone();
            other.set(name, value);
            std::fs::write(&place, other.sorted(2)).unwrap();
            assert!(
                matches!(inputs(&store, &root, &path), Err(Error::Refused(_))),
                "{name}"
            );
        }
        std::fs::remove_file(&place).unwrap();
        assert!(inputs(&store, &root, &path).is_err());
        assert_eq!(count(&store, "inputs"), 0);
        std::fs::write(&place, made.manifest.sorted(2)).unwrap();
        for added in [200, 0] {
            let found = inputs(&store, &root, &path).unwrap();
            assert_eq!(found.counts["added"].as_int(), Some(added));
        }
        repository(&store, &root).unwrap();
        assert!(crate::validate::problems(&store)
            .unwrap()
            .iter()
            .all(|one| !one.error));
        // Another set may share some of it.
        let other = folder.0.join("other.jsonl");
        write_inputs(
            &root,
            &other,
            &generate::generate(&root, 400, 5, true).unwrap(),
        )
        .unwrap();
        let found = inputs(&store, &root, &other).unwrap();
        assert!(found.counts["added"].as_int().unwrap() < 400);
        assert_eq!(count(&store, "sources"), 5);
    }
}
