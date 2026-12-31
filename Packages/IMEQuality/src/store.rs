//! The working database, as far as measuring needs it: what the Python `ime-quality`
//! still does with it (proposals, reviews, backups, migrations) is not here. The files
//! of both are the same. Everything is checked here before it is written.
use crate::{
    candidate::{self, checked, checked_or_empty, choice, number, FINGERPRINTS, MODES, STAGES},
    error::{refused, Error, Result},
    object, paths,
    sqlite::{Access, Database},
    today,
    value::Value,
};
use std::{fs, path::Path};

/// "IMEQ": tells our files from any other database.
const APPLICATION: u32 = 0x494D_4551;
pub const VERSION: u32 = 1;
/// The first and only version; the text decides whether the tables are the same.
const SCHEMA: &str = include_str!("schema.sql");
const INPUT: [&str; 11] = [
    "id",
    "reading",
    "category",
    "family",
    "mode",
    "typed_keys",
    "seed",
    "unfinished",
    "prefix_of",
    "split",
    "roots",
];

pub struct Store {
    pub db: Database,
}

/// Where something comes from, and what may be done with it.
pub struct Source<'a> {
    pub name: &'a str,
    pub sha256: &'a str,
    pub kind: &'a str,
    pub license: &'a str,
    pub origin: &'a str,
    pub publishable: bool,
}

/// What a source says about one candidate.
pub struct Record<'a> {
    pub record: &'a str,
    pub item: usize,
    pub kind: &'a str,
    pub category: &'a str,
    pub reading: &'a str,
    pub surface: &'a str,
    pub matches: Option<&'a str>,
    pub original: String,
}

/// One request to the app: what for, and how many at most.
pub struct Place<'a> {
    pub stage: &'a str,
    pub mode: &'a str,
    pub limit: i64,
}

/// Read from the header, so that a file that is not ours is never opened.
fn file_version(place: &Path) -> Result<u32> {
    use std::io::Read;
    let mut header = [0u8; 100];
    let read = fs::File::open(place).and_then(|mut file| file.read_exact(&mut header));
    let number = |at: usize| u32::from_be_bytes([0, 1, 2, 3].map(|i| header[at + i]));
    if read.is_err() || !header.starts_with(b"SQLite format 3\0") || number(68) != APPLICATION {
        return Err(Error::Version(format!(
            "{}: not a database of ime-quality",
            place.display()
        )));
    }
    Ok(number(60))
}

impl Store {
    pub fn in_memory() -> Result<Self> {
        Self::made(Database::in_memory()?)
    }

    /// A new file. Built beside its place, so that half a database is never found there.
    #[allow(dead_code)] // For `ab`, the next part of #141.
    pub fn create(root: &Path, path: &Path) -> Result<Self> {
        let place = paths::new(root, path)?;
        let unusable = crate::error::about(&place);
        if let Some(parent) = place.parent() {
            fs::create_dir_all(parent).map_err(&unusable)?;
        }
        let beside = place.with_extension(format!("{}.new", std::process::id()));
        let made = Database::open(&beside, Access::Create)
            .and_then(Self::made)
            .and_then(|_| fs::rename(&beside, &place).map_err(&unusable));
        if made.is_err() {
            let _ = fs::remove_file(&beside);
        }
        made?;
        Self::on(Database::open(&place, Access::Write)?)
    }

    /// Only for reading: what is there is not changed.
    pub fn open(root: &Path, path: &Path) -> Result<Self> {
        let place = paths::readable(root, path)?;
        let version = file_version(&place)?;
        let name = place.display();
        if version > VERSION {
            return Err(Error::Version(format!("{name}: version {version} is newer than this tool, which knows {VERSION}; nothing was changed")));
        }
        if version < VERSION {
            return Err(Error::Version(format!(
                "{name}: version {version} is older than {VERSION}; run \"ime-quality migrate\""
            )));
        }
        Self::on(Database::open(&place, Access::Read)?)
    }

    fn on(db: Database) -> Result<Self> {
        db.script("PRAGMA foreign_keys=ON")?;
        Ok(Self { db })
    }

    fn made(db: Database) -> Result<Self> {
        let store = Self::on(db)?;
        store.db.transaction(|| {
            store.db.script(SCHEMA)?;
            store.db.script(&format!(
                "PRAGMA application_id={APPLICATION}; PRAGMA user_version={VERSION}"
            ))
        })?;
        Ok(store)
    }

    // Sources ------------------------------------------------------------

    /// Its number, and whether it is new.
    pub fn add_source(&self, source: &Source) -> Result<(i64, bool)> {
        let kinds = ["synthetic", "repository", "licensed"];
        let fields = [
            Value::from(choice(source.kind, "kind of source", &kinds)?),
            checked(source.license, "license")?.into(),
            checked(source.origin, "origin")?.into(),
            i64::from(source.publishable).into(),
        ];
        let name = checked(source.name, "name")?;
        self.db.transaction(|| {
            let next = "SELECT coalesce(max(sequence),0)+1 AS next FROM sources";
            let next = self.db.first(next, &[])?.map_or(1, |row| row.int("next"));
            let known = self.db.first(
                "SELECT id,kind,license,origin,publishable FROM sources WHERE name=? AND sha256=?",
                &[name.into(), source.sha256.into()],
            )?;
            if let Some(known) = known {
                if known.cells[1..] != fields {
                    return refused(format!("{name}: known with other terms of use"));
                }
                let id = known["id"].clone();
                self.db
                    .execute("UPDATE sources SET sequence=? WHERE id=?", &[next.into(), id])?;
                return Ok((known.int("id"), false));
            }
            let mut row = vec![Value::from(name), source.sha256.into()];
            row.extend(fields);
            row.extend([today::now().into(), next.into()]);
            self.db.execute("INSERT INTO sources(name,sha256,kind,license,origin,publishable,imported,sequence) VALUES(?,?,?,?,?,?,?,?)", &row)?;
            Ok((self.db.last(), true))
        })
    }

    pub fn add_record(&self, source: i64, record: Record) -> Result<()> {
        let key = candidate::key(record.reading, record.surface)?;
        self.db.execute(
            "INSERT INTO source_records VALUES(?,?,?,?,?,?,?,?,?,?,?)",
            &[
                source.into(),
                checked(record.record, "id")?.into(),
                record.item.into(),
                record.kind.into(),
                checked(record.category, "category")?.into(),
                record.reading.into(),
                record.surface.into(),
                key.0.into(),
                key.1.into(),
                record.matches.into(),
                record.original.into(),
            ],
        )?;
        Ok(())
    }

    // Inputs and runs ----------------------------------------------------

    /// Adds a row once; its first field says which. The same again changes nothing;
    /// another is refused.
    fn add(&self, table: &str, row: &Value, ignoring: &[&str]) -> Result<bool> {
        let (names, values): (Vec<&str>, Vec<Value>) = row
            .pairs()
            .map(|(name, value)| (name.as_str(), value.clone()))
            .unzip();
        let known = format!("SELECT * FROM {table} WHERE {}=?", names[0]);
        if let Some(known) = self.db.first(&known, &values[..1])? {
            let different: Vec<&str> = names
                .iter()
                .zip(&values)
                .filter(|(name, value)| !ignoring.contains(name) && known[**name] != **value)
                .map(|(name, _)| *name)
                .collect();
            if different.is_empty() {
                return Ok(false);
            }
            let id = values[0].as_str().unwrap_or_default();
            return refused(format!(
                "{table} {id}: exists with another {}",
                different.join(", ")
            ));
        }
        let marks = vec!["?"; names.len()].join(",");
        let sql = format!("INSERT INTO {table}({}) VALUES({marks})", names.join(","));
        self.db.execute(&sql, &values)?;
        Ok(true)
    }

    /// Accepted answers are records of the source, not part of the input: only the
    /// fields that an input has are taken. How many were new.
    pub fn add_inputs(&self, source: i64, inputs: &[Value]) -> Result<usize> {
        if inputs.len() > candidate::MAX_RECORDS {
            return refused(format!("more than {} inputs", candidate::MAX_RECORDS));
        }
        self.db.transaction(|| {
            let mut added = 0;
            for item in inputs {
                added += usize::from(self.add_input(source, item)?);
            }
            Ok(added)
        })
    }

    fn add_input(&self, source: i64, item: &Value) -> Result<bool> {
        let mut row = Value::map();
        for name in INPUT {
            let value = &item[name];
            let needed = !["mode", "typed_keys", "seed", "prefix_of"].contains(&name);
            row.set(
                name,
                match value {
                    Value::Null if !needed => Value::Null,
                    Value::Int(seed) if name == "seed" => {
                        number(*seed, "seed", 0, i64::MAX)?.into()
                    }
                    Value::List(roots) if name == "roots" => {
                        for root in roots {
                            candidate::text(root, "root")?;
                        }
                        value.canonical().into()
                    }
                    Value::Text(text) if name != "roots" && name != "seed" => match name {
                        "mode" => choice(text, name, &MODES[1..])?.into(),
                        "split" => choice(text, name, &candidate::SPLITS)?.into(),
                        "unfinished" => checked_or_empty(text, name)?.into(),
                        _ => checked(text, name)?.into(),
                    },
                    _ => return refused(format!("{name}: not as expected")),
                },
            );
        }
        row.set("source", source);
        self.add("inputs", &row, &["seed", "source"])
    }

    pub fn add_manifest(&self, kind: &str, content: &Value) -> Result<String> {
        let key = [Value::from(kind), content.clone()];
        let key = key.into_iter().collect::<Value>().digest();
        let row = object! {"hash": &key, "kind": checked(kind, "kind")?, "content": content.canonical(), "created": today::now()};
        self.db
            .transaction(|| self.add("manifests", &row, &["created"]))?;
        Ok(key)
    }

    /// False for a run that exists; it can only go on with the same things.
    pub fn start_run(
        &self,
        run: &str,
        fingerprints: &Value,
        seed: Option<i64>,
        manifest: &str,
    ) -> Result<bool> {
        let mut row = object! {"id": checked(run, "run")?, "created": today::now(), "status": "running", "seed": seed, "manifest": manifest};
        for name in FINGERPRINTS {
            let column = if name == "commit" {
                "commit_hash"
            } else {
                name
            };
            row.set(column, candidate::text(&fingerprints[name], name)?);
        }
        let ignoring = ["created", "status"];
        self.db.transaction(|| self.add("runs", &row, &ignoring))
    }

    pub fn finish_run(&self, run: &str, status: &str) -> Result<()> {
        let status = choice(status, "status", &["finished", "failed", "cancelled"])?;
        let sql = "UPDATE runs SET status=? WHERE id=?";
        if self.db.execute(sql, &[status.into(), run.into()])? == 1 {
            return Ok(());
        }
        refused(format!("run {run}: unknown"))
    }

    /// Everything that was seen for one input, or nothing of it. True when there is
    /// nothing left to ask again.
    pub fn add_answer(
        &self,
        run: &str,
        input: &str,
        answer: &Value,
        error: Option<&str>,
    ) -> Result<bool> {
        let seen = answer["observations"].items();
        let failed = error
            .filter(|error| !error.is_empty())
            .or_else(|| seen.clone().find_map(fault))
            .map(shortened);
        let part = |name: &str| -> Result<Value> {
            Ok(checked_or_empty(answer[name].as_str().unwrap_or_default(), name)?.into())
        };
        self.db.transaction(|| {
            let known = self.db.first(
                "SELECT status,attempts FROM collected WHERE run=? AND input=?",
                &[run.into(), input.into()],
            )?;
            if known
                .as_ref()
                .is_some_and(|known| known.text("status") == "done")
            {
                return refused(format!("{run}, {input}: collected before"));
            }
            for item in seen {
                let place = Place {
                    stage: item["stage"].as_str().unwrap_or_default(),
                    mode: item["mode"].as_str().unwrap_or_default(),
                    limit: item["limit"].as_int().unwrap_or_default(),
                };
                match fault(item) {
                    Some(error) => {
                        self.add_retrieval(run, input, &place, Err(&shortened(error)))?
                    }
                    None => self.add_retrieval(run, input, &place, Ok(item))?,
                };
            }
            let status = if failed.is_some() { "failed" } else { "done" };
            let attempts = known.map_or(0, |known| known.int("attempts")) + 1;
            self.db.execute(
                "INSERT OR REPLACE INTO collected VALUES(?,?,?,?,?,?,?)",
                &[
                    run.into(),
                    input.into(),
                    status.into(),
                    attempts.into(),
                    part("reading")?,
                    part("unfinished")?,
                    failed.clone().into(),
                ],
            )
        })?;
        Ok(failed.is_none())
    }

    /// The answer to one request, in order: `candidates` and `milliseconds`, or an
    /// error. An answer may replace an earlier error; anything else that is there
    /// already has to be the same.
    pub fn add_retrieval(
        &self,
        run: &str,
        input: &str,
        place: &Place,
        found: std::result::Result<&Value, &str>,
    ) -> Result<bool> {
        choice(place.stage, "stage", &STAGES)?;
        choice(place.mode, "mode", &MODES)?;
        let limit = number(place.limit, "limit", 1, 1000)?;
        let (mut rows, mut milliseconds) = (Vec::new(), Value::Null);
        if let Ok(found) = found {
            milliseconds = found["milliseconds"].clone();
            let time = milliseconds.as_f64();
            if !milliseconds.is_null() && !time.is_some_and(|time| time.is_finite() && time >= 0.0)
            {
                return refused("milliseconds: not a duration");
            }
            for item in found["candidates"].items() {
                let part = |name: &str| candidate::text(&item[name], name);
                let (reading, surface) = (part("reading")?, part("surface")?);
                let key = candidate::key(reading, surface)?;
                rows.push([
                    Value::from(rows.len() + 1),
                    reading.into(),
                    surface.into(),
                    key.0.into(),
                    key.1.into(),
                    part("origin")?.into(),
                ]);
            }
        }
        // It is what the engine was asked for. The app adds dates, corrections and more.
        let most = if STAGES[..2].contains(&place.stage) {
            limit
        } else {
            limit + 100
        };
        if rows.len() as i64 > most {
            return refused(format!("{} candidates for a limit of {limit}", rows.len()));
        }
        let status = match found {
            Err(_) => "error",
            Ok(_) if rows.is_empty() => "empty",
            Ok(_) => "ok",
        };
        let error = found
            .err()
            .map(|error| checked(error, "error"))
            .transpose()?;
        let request = [
            Value::from(run),
            input.into(),
            place.stage.into(),
            place.mode.into(),
            limit.into(),
        ];
        self.db.transaction(|| {
            let known = self.db.first("SELECT id,status FROM retrievals WHERE run=? AND input=? AND stage=? AND mode=? AND retrieval_limit=?", &request)?;
            if let Some(known) = known {
                let id = [known["id"].clone()];
                let stored = self.db.all("SELECT rank,reading,surface,key_reading,key_surface,origin FROM observations WHERE retrieval=? ORDER BY rank", &id)?;
                if known.text("status") == status
                    && stored.iter().map(|row| &row.cells[..]).eq(rows.iter().map(|row| &row[..]))
                {
                    return Ok(false);
                }
                if known.text("status") != "error" {
                    return refused(format!("{run}, {input}, {}, {}, {limit}: observed before with another result", place.stage, place.mode));
                }
                self.db.execute("DELETE FROM retrievals WHERE id=?", &id)?;
            }
            let mut row = request.to_vec();
            row.extend([status.into(), rows.len().into(), milliseconds, error.into()]);
            self.db.execute("INSERT INTO retrievals(run,input,stage,mode,retrieval_limit,status,returned,milliseconds,error) VALUES(?,?,?,?,?,?,?,?,?)", &row)?;
            let retrieval = self.db.last();
            for row in rows {
                let mut values = vec![Value::from(retrieval)];
                values.extend(row);
                self.db.execute("INSERT INTO observations VALUES(?,?,?,?,?,?,?)", &values)?;
            }
            Ok(true)
        })
    }
}

/// The error that an observation tells of, if any.
pub fn fault(item: &Value) -> Option<&str> {
    item["error"].as_str().filter(|error| !error.is_empty())
}

fn shortened(error: &str) -> String {
    error.chars().take(1000).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn with_input(id: &str) -> Store {
        let store = Store::in_memory().unwrap();
        let source = Source {
            name: "test",
            sha256: "0",
            kind: "synthetic",
            license: "MIT",
            origin: "test",
            publishable: true,
        };
        let (number, added) = store.add_source(&source).unwrap();
        assert!(added && !store.add_source(&source).unwrap().1);
        let input = object! {"id": id, "reading": "あ", "category": "general", "family": "f", "unfinished": "", "split": "train", "roots": Vec::<String>::new()};
        assert_eq!(
            store
                .add_inputs(number, std::slice::from_ref(&input))
                .unwrap(),
            1
        );
        assert_eq!(
            store
                .add_inputs(number, std::slice::from_ref(&input))
                .unwrap(),
            0
        );
        let mut other = input;
        other.set("reading", "い");
        assert!(store.add_inputs(number, &[other]).is_err());
        store
    }

    pub fn prints() -> Value {
        let pairs = FINGERPRINTS.iter().map(|name| ((*name).to_owned(), "x"));
        pairs.collect::<crate::value::Map>().into()
    }

    #[test]
    fn the_tables_are_those_of_the_python_tool() {
        let python = include_str!("../../../Tools/IMEQuality/ime_quality/schema.py");
        assert!(python.contains(&format!("_V1 = '''{SCHEMA}'''")));
        assert!(python.contains("MIGRATIONS: list[str] = [_V1]"));
        assert!(python.contains("APPLICATION_ID = 0x494D4551"));
    }

    #[test]
    fn an_answer_is_kept_once_and_may_replace_an_error() {
        let store = with_input("1");
        store
            .start_run(
                "run",
                &prints(),
                None,
                &store.add_manifest("run", &Value::map()).unwrap(),
            )
            .unwrap();
        let place = Place {
            stage: "ranked",
            mode: "diagnostic",
            limit: 2,
        };
        let add = |found| store.add_retrieval("run", "1", &place, found);
        let one = |surface: &str| object! {"candidates": vec![object! {"reading": "ア", "surface": surface, "origin": "search"}], "milliseconds": 1.5};
        let (first, second) = (one("亜"), one("阿"));
        assert!(add(Err("late")).unwrap());
        assert!(add(Ok(&first)).unwrap());
        assert!(!add(Ok(&first)).unwrap());
        assert!(add(Ok(&second)).is_err());
        let row = store
            .db
            .first("SELECT key_reading FROM observations", &[])
            .unwrap()
            .unwrap();
        assert_eq!(row.text("key_reading"), "あ");
        assert!(store.finish_run("other", "finished").is_err());
    }

    #[test]
    fn only_our_files_of_this_version_are_opened() {
        let root = std::env::temp_dir().join(format!("ime-quality-store-{}", std::process::id()));
        fs::create_dir_all(root.join("Data/quality")).unwrap();
        fs::write(root.join(paths::LEDGER), r#"{"sets": {}}"#).unwrap();
        let place = root.join("build/quality/test.sqlite3");
        drop(Store::create(&root, &place).unwrap());
        assert!(Store::create(&root, &place).is_err());
        assert!(Store::open(&root, &place).is_ok());
        let mut bytes = fs::read(&place).unwrap();
        for (at, value) in [(63, 2), (63, 0), (68, 0)] {
            bytes[at] = value;
            fs::write(&place, &bytes).unwrap();
            assert!(matches!(Store::open(&root, &place), Err(Error::Version(_))));
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
