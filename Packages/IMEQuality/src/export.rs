//! Approved labels as files that say what they are, and the way back.
use crate::{
    candidate::{NEGATIVE, SPLITS},
    error::{about, refused, Error, Result},
    object, paths,
    sqlite::Row,
    store::{Proposal, Review, Store, VERSION},
    value::{Map, Value},
};
use oreoreime_core::sha256;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::Path,
};

const FORMAT: usize = 1;
/// The labels of each split, and what may not be taken away.
pub const FILES: [&str; 4] = [
    "labels.train.jsonl",
    "labels.development.jsonl",
    "labels.holdout.jsonl",
    PROTECTED,
];
pub const PROTECTED: &str = "protected.jsonl";
const MANIFEST: &str = "manifest.json";
const PROPOSAL: [&str; 7] = [
    "label",
    "proposer",
    "proposer_version",
    "reason",
    "evidence",
    "origins",
    "confidence",
];

/// The lines of each file, in the order of FILES.
pub type Lines = [Vec<Value>; FILES.len()];

struct Place {
    split: String,
    /// Each with whether it may be shown.
    sources: BTreeMap<String, bool>,
}

/// For each reading its split, and where it is from.
fn places(store: &Store) -> Result<HashMap<String, Place>> {
    let mut found: HashMap<String, Place> = HashMap::new();
    let sql = "SELECT DISTINCT key_reading AS reading,split,name,publishable FROM input_readings JOIN sources ON sources.id=source ORDER BY 1,3";
    let inputs = store.db.all(sql, &[])?;
    // What the repository holds was looked at before: never held out.
    let sql = "SELECT DISTINCT key_reading AS reading,NULL AS split,current_records.name AS name,publishable FROM current_records JOIN sources ON sources.id=source ORDER BY 1,3";
    let records = store.db.all(sql, &[])?;
    for row in inputs.iter().chain(&records) {
        let (reading, split) = (row.text("reading"), row["split"].as_str());
        let place = found.entry(reading.into()).or_insert_with(|| Place {
            split: split.unwrap_or("train").into(),
            sources: BTreeMap::new(),
        });
        if let Some(other) = split.filter(|split| *split != place.split) {
            return refused(format!("{reading}: in {} and in {other}", place.split));
        }
        let open = place.sources.entry(row.text("name").into()).or_insert(true);
        *open &= row.int("publishable") == 1;
    }
    Ok(found)
}

pub struct Contents {
    pub lines: Lines,
    pub manifest: Value,
}

impl Contents {
    fn encoded(lines: &[Value]) -> String {
        lines.iter().map(|line| line.canonical() + "\n").collect()
    }
}

fn counts<'a>(names: impl Iterator<Item = &'a str>) -> Value {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for name in names {
        *counts.entry(name.into()).or_default() += 1;
    }
    counts.into_iter().collect::<Map>().into()
}

fn text<'a>(line: &'a Value, name: &str) -> &'a str {
    line[name].as_str().unwrap_or_default()
}

/// The same for the same decisions, whenever and wherever it is made.
pub fn contents(store: &Store) -> Result<Contents> {
    let places = places(store)?;
    let mut lines = Lines::default();
    let mut left_out: Vec<&str> = Vec::new();
    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut proposers: BTreeSet<[String; 2]> = BTreeSet::new();
    let approved = "SELECT * FROM approved_labels ORDER BY key_reading,key_surface";
    for row in store.db.all(approved, &[])? {
        let (key, label) = (row.key(), row.text("label"));
        let Some(place) = places.get(&key.0) else {
            left_out.push("without_source");
            continue;
        };
        if !place.sources.values().all(|open| *open) {
            left_out.push("not_publishable");
            continue;
        }
        if NEGATIVE.contains(&label) {
            if let Some(against) = store.protection(&key)? {
                return refused(format!(
                    "{} → {}: approved as {label}, but {against}",
                    key.0, key.1
                ));
            }
        }
        let known = "SELECT * FROM proposals WHERE id=?";
        let mut proposal = Value::Null;
        if let Some(row) = store.db.first(known, &[row["proposal"].clone()])? {
            for name in PROPOSAL {
                let value = match name {
                    "evidence" => Value::parse(row.text(name).as_bytes())
                        .map_err(|e| Error::Refused(format!("evidence: not JSON ({e})")))?,
                    _ => row[name].clone(),
                };
                proposal.set(name, value);
            }
            proposers.insert(["proposer", "proposer_version"].map(|name| row.text(name).into()));
        }
        let mut review = Value::map();
        for name in ["id", "reviewer", "reason", "created"] {
            review.set(name, &row[name]);
        }
        used.extend(place.sources.keys().cloned());
        let at = SPLITS.iter().position(|split| *split == place.split);
        lines[at.unwrap_or(0)].push(object! {
            "reading": key.0, "surface": key.1, "label": label, "scope": &row["scope"], "split": &place.split,
            "sources": place.sources.keys().collect::<Value>(), "review": review, "proposal": proposal,
        });
    }
    let kept = "SELECT DISTINCT current_records.kind,key_reading,key_surface,record,current_records.name,license,publishable FROM current_records JOIN sources ON sources.id=source
                                   WHERE current_records.kind<>'excluded' ORDER BY key_reading,key_surface,current_records.name,record";
    for row in store.db.all(kept, &[])? {
        if row.int("publishable") == 0 {
            left_out.push("protected_not_publishable");
            continue;
        }
        used.insert(row.text("name").into());
        let split = places.get(row.text("key_reading")).map(|p| &p.split);
        lines[3].push(object! {
            "reading": &row["key_reading"], "surface": &row["key_surface"], "kind": &row["kind"],
            "split": split, "source": &row["name"], "record": &row["record"],
        });
    }
    let mut files = Value::map();
    for (name, lines) in FILES.iter().zip(&lines) {
        let sha256 = sha256::hex(Contents::encoded(lines).as_bytes());
        files.set(name, object! {"sha256": sha256, "records": lines.len()});
    }
    let labels = || lines[..3].iter().flatten();
    let negative = labels().filter(|line| NEGATIVE.contains(&text(line, "label")));
    let sources = "SELECT name,sha256,kind,license,origin FROM sources WHERE sequence=(SELECT max(sequence) FROM sources AS other WHERE other.name=sources.name) ORDER BY name";
    let sources = store.db.all(sources, &[])?;
    let sources = sources.iter().filter(|row| used.contains(row.text("name")));
    let mut manifest = object! {
        "format": FORMAT,
        "schema": i64::from(VERSION),
        "files": files,
        "labels": counts(labels().map(|line| text(line, "label"))),
        "scopes": counts(negative.map(|line| line["scope"].as_str().unwrap_or("undecided"))),
        "splits": counts(labels().map(|line| text(line, "split"))),
        "left_out": counts(left_out.into_iter()),
        "sources": sources.map(Row::object).collect::<Value>(),
        "proposers": proposers.into_iter().map(Vec::from).collect::<Value>(),
    };
    manifest.set("id", manifest.digest());
    Ok(Contents { lines, manifest })
}

/// A new folder, complete or not there at all.
pub fn export(root: &Path, store: &Store, folder: &Path) -> Result<Value> {
    use std::os::unix::fs::DirBuilderExt;
    let Contents { lines, manifest } = contents(store)?;
    let folder = paths::new(root, folder)?;
    let parent = folder.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(about(parent))?;
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    let beside = parent.join(format!(".{name}.{}", std::process::id()));
    let mut private = fs::DirBuilder::new();
    let private = private.mode(0o700).create(&beside);
    private.map_err(about(&beside))?;
    let written = || {
        for (name, lines) in FILES.iter().zip(&lines) {
            fs::write(beside.join(name), Contents::encoded(lines))?;
        }
        fs::write(beside.join(MANIFEST), manifest.sorted(2) + "\n")
    };
    let done = written().map_err(about(&folder)).and_then(|()| {
        // Renaming would replace a folder that is empty.
        paths::new(root, &folder)?;
        fs::rename(&beside, &folder).map_err(about(&folder))
    });
    if done.is_err() {
        let _ = fs::remove_dir_all(&beside);
    }
    done.map(|()| manifest)
}

/// An export whose files are all there and unchanged.
pub fn read(root: &Path, folder: &Path) -> Result<Contents> {
    let name = folder.display();
    let other = || Error::Refused(format!("{name}: not an export of this tool"));
    let bytes = paths::limited(root, &folder.join(MANIFEST), 1 << 20)?;
    let manifest = Value::parse_unique(&bytes).map_err(|_| other())?;
    match manifest.get("format") {
        None => return Err(other()),
        Some(format) if format.as_int() != Some(FORMAT as i64) => {
            return refused(format!("{name}: of another version"));
        }
        _ => {}
    }
    let files = &manifest["files"];
    let known =
        files.pairs().len() == FILES.len() && FILES.iter().all(|name| files.get(name).is_some());
    if !known || manifest.without(&["id"]).digest() != text(&manifest, "id") {
        return refused(format!("{name}: its manifest was changed"));
    }
    let mut lines = Lines::default();
    for (file, lines) in FILES.iter().zip(&mut lines) {
        let place = folder.join(file);
        let data = paths::limited(root, &place, paths::MAX_FILE)?;
        for line in String::from_utf8_lossy(&data).lines() {
            lines.push(Value::parse_unique(line.as_bytes()).map_err(|_| other())?);
        }
        let found = object! {"sha256": sha256::hex(&data), "records": lines.len()};
        if files[file] != found {
            return refused(format!("{}: was changed", place.display()));
        }
    }
    Ok(Contents { lines, manifest })
}

/// One decision made elsewhere. False when it is known here.
fn import(store: &Store, line: &Value) -> Result<Option<bool>> {
    let (review, proposal) = (&line["review"], &line["proposal"]);
    let names = ["reading", "surface", "label"].map(|name| line[name].as_str());
    let about = ["id", "reviewer", "reason", "created"].map(|name| review[name].as_str());
    let (
        [Some(reading), Some(surface), Some(label)],
        [Some(id), Some(reviewer), Some(reason), Some(created)],
    ) = (names, about)
    else {
        return Ok(None);
    };
    let scope = match &line["scope"] {
        Value::Null => None,
        Value::Text(scope) => Some(scope.as_str()),
        _ => return Ok(None),
    };
    let known = "SELECT * FROM reviews WHERE id=?";
    if let Some(row) = store.db.first(known, &[id.into()])? {
        let same = row.key() == (reading.into(), surface.into())
            && row.text("decision") == "approved"
            && row["label"].as_str() == Some(label)
            && row["scope"].as_str() == scope;
        if !same {
            return refused(format!("review {id}: known as something else"));
        }
        return Ok(Some(false));
    }
    let key = (reading.to_owned(), surface.to_owned());
    if let Some((here, its)) = store.approved(&key)? {
        if here != label || its.as_deref() != scope {
            return refused(format!(
                "{reading} → {surface}: decided otherwise here, as {here}"
            ));
        }
    }
    let mut proposed = None;
    if !proposal.is_null() {
        let part = PROPOSAL.map(|name| proposal[name].as_str());
        let [Some(label), Some(proposer), Some(version), Some(reason), _, Some(origins), _] = part
        else {
            return Ok(None);
        };
        proposed = Some(store.add_proposal(&Proposal {
            reading,
            surface,
            label,
            proposer,
            version,
            reason,
            evidence: &proposal["evidence"],
            origins,
            confidence: proposal["confidence"].clone(),
        })?);
    }
    let added = store.add_review(&Review {
        id,
        reading,
        surface,
        decision: "approved",
        label: Some(label),
        scope,
        proposal: proposed.as_deref(),
        reviewer,
        reason,
        created: Some(created),
    })?;
    Ok(Some(added))
}

/// Decisions made elsewhere, under the same checks as here; all or none.
pub fn import_labels(root: &Path, store: &Store, folder: &Path) -> Result<Value> {
    let Contents { lines, manifest } = read(root, folder)?;
    let added = store.db.transaction(|| {
        let mut added = 0usize;
        for (name, lines) in FILES.iter().zip(&lines[..3]) {
            for line in lines {
                match import(store, line)? {
                    Some(new) => added += usize::from(new),
                    None => return refused(format!("{name}: not a label")),
                }
            }
        }
        Ok(added)
    })?;
    let records: usize = lines[..3].iter().map(Vec::len).sum();
    let name = format!("labels {}", &text(&manifest, "id")[..12]);
    Ok(object! {"name": name, "records": records, "added": added})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        review::tests::{answer, prepared, say},
        store::tests::{add_record, add_source, Folder},
    };

    fn decided(publishable: bool) -> Store {
        let store = prepared(publishable);
        say(&store, "デー多", answer("approve", "", "everywhere", "")).unwrap();
        say(&store, "サー馬ー", answer("approve", "", "", "")).unwrap();
        say(&store, "エンジン", answer("approve", "", "", "")).unwrap();
        say(&store, "猿人", answer("reject", "", "", "a real word")).unwrap();
        say(&store, "デー田", answer("abstain", "", "", "hm")).unwrap();
        store
    }

    fn surfaces(lines: &[Value]) -> Vec<&str> {
        lines.iter().map(|line| text(line, "surface")).collect()
    }

    #[test]
    fn only_what_people_approved_there_and_back() {
        let (root, folder, store) = (paths::root().unwrap(), Folder::new("export"), decided(true));
        let out = folder.0.join("out");
        let manifest = export(&root, &store, &out).unwrap();
        let again = read(&root, &out).unwrap();
        assert_eq!(again.manifest, manifest);
        assert_eq!(surfaces(&again.lines[0]), ["エンジン", "デー多"]);
        assert_eq!(surfaces(&again.lines[1]), ["サー馬ー"]);
        assert_eq!(surfaces(&again.lines[3]), ["サー場ー", "データ"]);
        assert_eq!(
            manifest["scopes"],
            object! {"everywhere": 1usize, "undecided": 1usize}
        );
        assert_eq!(manifest["left_out"], Value::map());
        // Never over something, and never into the repository.
        assert!(matches!(export(&root, &store, &out), Err(Error::Unsafe(_))));
        let inside = root.join("docs/out");
        assert!(matches!(
            export(&root, &store, &inside),
            Err(Error::Unsafe(_))
        ));
        assert_eq!(folder.names(), ["out"]);
        // Into another database, once; and into this one, where all is known.
        let other = prepared(true);
        for (store, added) in [(&other, 3i64), (&other, 0), (&store, 0)] {
            assert_eq!(
                import_labels(&root, store, &out).unwrap()["added"].as_int(),
                Some(added)
            );
        }
        assert_eq!(contents(&other).unwrap().manifest, manifest);
        // What was decided otherwise there is not overruled.
        let other = prepared(true);
        say(
            &other,
            "サー馬ー",
            answer("relabel", "context_dependent", "", "a horse"),
        )
        .unwrap();
        let error = import_labels(&root, &other, &out).unwrap_err().to_string();
        assert!(error.contains("decided otherwise"), "{error}");
        assert_eq!(other.counts().unwrap()["reviews"].as_int(), Some(1));
    }

    #[test]
    fn changed_files_are_refused() {
        let (root, folder, store) = (
            paths::root().unwrap(),
            Folder::new("export-wrong"),
            decided(true),
        );
        for (name, from, to) in [
            (FILES[0], "デー多", "データ"),
            (MANIFEST, "\"train\": 2", "\"train\": 3"),
            (MANIFEST, "\"format\": 1", "\"format\": 2"),
            (PROTECTED, "", ""),
        ] {
            let out = folder.0.join("out");
            let _ = fs::remove_dir_all(&out);
            export(&root, &store, &out).unwrap();
            let place = out.join(name);
            let before = fs::read_to_string(&place).unwrap();
            let after = before.replace(from, to);
            if from.is_empty() {
                fs::remove_file(&place).unwrap();
            } else {
                assert_ne!(before, after);
                fs::write(&place, after).unwrap();
            }
            let other = prepared(true);
            let refused = import_labels(&root, &other, &out);
            assert!(matches!(refused, Err(Error::Refused(_))), "{name}");
            assert_eq!(other.counts().unwrap()["reviews"].as_int(), Some(0));
        }
    }

    #[test]
    fn what_may_not_be_shown_is_left_out() {
        let found = contents(&decided(false)).unwrap();
        assert!(found.lines.iter().all(Vec::is_empty));
        let left = object! {"not_publishable": 3usize, "protected_not_publishable": 2usize};
        assert_eq!(found.manifest["left_out"], left);
        assert_eq!(found.manifest["sources"].items().count(), 0);
    }

    #[test]
    fn something_accepted_later_stops_the_export() {
        let store = decided(true);
        let source = add_source(&store, "later", true);
        add_record(&store, source, "x", ["accepted", "でーた", "デー多"]);
        let error = contents(&store).err().unwrap().to_string();
        assert!(
            error.contains("approved as invalid, but accepted"),
            "{error}"
        );
    }
}
