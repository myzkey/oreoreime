//! The working database. Everything is checked here before it is written.
use crate::{
    candidate::{
        self, checked, checked_or_empty, choice, number, Key, DECISIONS, FINGERPRINTS, LABELS,
        MODES, NEGATIVE, SCOPES, STAGES,
    },
    error::{refused, Error, Result},
    object, paths,
    sqlite::{Access, Database},
    today,
    value::Value,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// "IMEQ": tells our files from any other database.
const APPLICATION: u32 = 0x494D_4551;
/// The tables. A new version is one more entry; entries never change, not even in their
/// spaces, for the text decides whether the tables are the same.
pub const MIGRATIONS: [&str; 1] = [include_str!("schema.sql")];
pub const VERSION: u32 = MIGRATIONS.len() as u32;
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

/// What rules say of a candidate. It decides nothing.
pub struct Proposal<'a> {
    pub reading: &'a str,
    pub surface: &'a str,
    pub label: &'a str,
    pub proposer: &'a str,
    pub version: &'a str,
    pub reason: &'a str,
    pub evidence: &'a Value,
    pub origins: &'a str,
    /// From 0 to 1, or null.
    pub confidence: Value,
}

/// What a person decided about a candidate.
pub struct Review<'a> {
    pub id: &'a str,
    pub reading: &'a str,
    pub surface: &'a str,
    pub decision: &'a str,
    pub label: Option<&'a str>,
    pub scope: Option<&'a str>,
    pub proposal: Option<&'a str>,
    pub reviewer: &'a str,
    pub reason: &'a str,
    /// Without it, now.
    pub created: Option<&'a str>,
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

/// Moves a finished file to a name that nothing has yet.
fn place_at(from: &Path, to: &Path) -> Result<()> {
    if to.exists() {
        let name = to.display();
        return Err(Error::Unsafe(format!(
            "{name}: exists already and is not overwritten"
        )));
    }
    fs::rename(from, to).map_err(crate::error::about(to))
}

/// A database made by `fill` beside its place, so that half of one is never found there.
/// Only its owner may read it.
fn placed(place: &Path, fill: impl FnOnce(Database) -> Result<()>) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let unusable = crate::error::about(place);
    if let Some(parent) = place.parent() {
        fs::create_dir_all(parent).map_err(&unusable)?;
    }
    let mut name = place.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.new", std::process::id()));
    let beside = place.with_file_name(name);
    let mut empty = fs::OpenOptions::new();
    let empty = empty.write(true).create_new(true).mode(0o600).open(&beside);
    empty.map_err(&unusable)?;
    let made = Database::open(&beside, Access::Write)
        .and_then(fill)
        .and_then(|()| place_at(&beside, place));
    if made.is_err() {
        let _ = fs::remove_file(&beside);
    }
    made
}

/// A name for a copy in the same folder, with the time in it.
fn beside(place: &Path, purpose: &str) -> PathBuf {
    let stem = place.file_stem().unwrap_or_default().display();
    let mut name = format!("{stem}.{purpose}-{}", today::stamp());
    if let Some(ending) = place.extension() {
        name += &format!(".{}", ending.display());
    }
    place.with_file_name(name)
}

/// What a migration did.
pub struct Migrated {
    pub before: u32,
    pub after: u32,
    /// Where the old file is.
    pub kept: Option<PathBuf>,
}

fn newer(place: &Path, version: u32, known: u32) -> Error {
    let name = place.display();
    Error::Version(format!("{name}: version {version} is newer than this tool, which knows {known}; nothing was changed"))
}

impl Store {
    pub fn in_memory() -> Result<Self> {
        let store = Self::on(Database::in_memory()?)?;
        store.upgrade(&MIGRATIONS, 0)?;
        Ok(store)
    }

    pub fn create(root: &Path, path: &Path) -> Result<Self> {
        let place = paths::new(root, path)?;
        placed(&place, |db| Self::on(db)?.upgrade(&MIGRATIONS, 0))?;
        Self::on(Database::open(&place, Access::Write)?)
    }

    /// Only for reading: what is there is not changed.
    pub fn open(root: &Path, path: &Path) -> Result<Self> {
        Self::current(paths::readable(root, path)?, Access::Read)
    }

    /// Also finishes what was cut short.
    pub fn open_to_write(root: &Path, path: &Path) -> Result<Self> {
        let place = paths::writable(root, path)?;
        Self::current(paths::readable(root, &place)?, Access::Write)
    }

    fn current(place: PathBuf, access: Access) -> Result<Self> {
        let (name, version) = (place.display(), file_version(&place)?);
        if version > VERSION {
            return Err(newer(&place, version, VERSION));
        }
        if version < VERSION {
            return Err(Error::Version(format!(
                "{name}: version {version} is older than {VERSION}; run \"ime-quality-rs migrate\""
            )));
        }
        Self::on(Database::open(&place, access)?)
    }

    fn on(db: Database) -> Result<Self> {
        db.script("PRAGMA foreign_keys=ON")?;
        Ok(Self { db })
    }

    /// Brings an older file up to date and keeps the old one.
    pub fn migrate(root: &Path, path: &Path) -> Result<Migrated> {
        Self::migrate_to(root, path, &MIGRATIONS)
    }

    fn migrate_to(root: &Path, path: &Path, migrations: &[&str]) -> Result<Migrated> {
        let place = paths::readable(root, &paths::writable(root, path)?)?;
        let (before, after) = (file_version(&place)?, migrations.len() as u32);
        if before > after {
            return Err(newer(&place, before, after));
        }
        let mut kept = None;
        if before < after {
            let copy = beside(&place, &format!("before-version-{after}"));
            let store = Self::on(Database::open(&place, Access::Write)?)?;
            kept = Some(store.backup(root, &copy)?);
            store.upgrade(migrations, before as usize)?;
        }
        Ok(Migrated {
            before,
            after,
            kept,
        })
    }

    fn upgrade(&self, migrations: &[&str], version: usize) -> Result<()> {
        self.db.transaction(|| {
            for migration in &migrations[version..] {
                self.db.script(migration)?;
            }
            if self.db.first("PRAGMA foreign_key_check", &[])?.is_some() {
                return refused("the migration would break references");
            }
            self.db.script(&format!(
                "PRAGMA application_id={APPLICATION}; PRAGMA user_version={}",
                migrations.len()
            ))
        })
    }

    // Copies -------------------------------------------------------------

    pub fn backup(&self, root: &Path, target: &Path) -> Result<PathBuf> {
        let target = paths::new(root, target)?;
        placed(&target, |copy| {
            self.db.copy_to(&copy)?;
            let found = copy.first("PRAGMA integrity_check", &[])?;
            if found.is_some_and(|row| row.cells[0].as_str() == Some("ok")) {
                return Ok(());
            }
            refused("the copy is damaged; nothing was kept")
        })?;
        Ok(target)
    }

    /// Puts a backup in place, and says where the present database went.
    pub fn restore(root: &Path, source: &Path, path: &Path) -> Result<Option<PathBuf>> {
        let (source, place) = (paths::readable(root, source)?, paths::writable(root, path)?);
        let name = place.display();
        if source == place {
            return Err(Error::Unsafe(format!("{name}: is the database itself")));
        }
        if place.exists() {
            file_version(&place)?;
        }
        let used = ["-journal", "-wal"].iter().any(|end| {
            let mut other = place.clone().into_os_string();
            other.push(end);
            Path::new(&other).exists()
        });
        if used {
            return Err(Error::Unsafe(format!(
                "{name}: is in use or was cut short; open it once with \"ime-quality-rs status\""
            )));
        }
        let backup = Self::open(root, &source)?;
        let problems = crate::validate::problems(&backup)?;
        if let Some(wrong) = problems.iter().find(|problem| problem.error) {
            return refused(format!(
                "{}: {}; nothing was changed",
                source.display(),
                wrong.message
            ));
        }
        let incoming = backup.backup(root, &beside(&place, "incoming"))?;
        let mut kept = None;
        if place.exists() {
            let old = beside(&place, "before-restore");
            place_at(&place, &old)?;
            kept = Some(old);
        }
        if let Err(error) = place_at(&incoming, &place) {
            if let Some(old) = &kept {
                place_at(old, &place)?;
            }
            return Err(error);
        }
        Ok(kept)
    }

    /// How much each table holds.
    pub fn counts(&self) -> Result<Value> {
        let mut counts = Value::map();
        for table in [
            "sources",
            "source_records",
            "inputs",
            "runs",
            "collected",
            "retrievals",
            "observations",
            "proposals",
            "reviews",
            "approved_labels",
            "manifests",
        ] {
            let row = self
                .db
                .first(&format!("SELECT count(*) AS n FROM {table}"), &[])?;
            counts.set(table, row.map_or(0, |row| row.int("n")));
        }
        Ok(counts)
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

    pub fn continue_run(&self, run: &str) -> Result<()> {
        let sql = "UPDATE runs SET status='running' WHERE id=?";
        if self.db.execute(sql, &[run.into()])? == 1 {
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

    // Labels -------------------------------------------------------------

    /// Its id. The same again adds nothing.
    pub fn add_proposal(&self, given: &Proposal) -> Result<String> {
        let key = candidate::key(given.reading, given.surface)?;
        let share = given.confidence.as_f64();
        if !given.confidence.is_null() && !share.is_some_and(|share| (0.0..=1.0).contains(&share)) {
            return refused("confidence: not from 0 to 1");
        }
        let row = object! {
            "key_reading": key.0,
            "key_surface": key.1,
            "label": choice(given.label, "label", &LABELS)?,
            "proposer": checked(given.proposer, "proposer")?,
            "proposer_version": checked(given.version, "version")?,
            "reason": checked(given.reason, "reason")?,
            "evidence": given.evidence.canonical(),
            "origins": checked_or_empty(given.origins, "origins")?,
            "confidence": &given.confidence,
        };
        let id = row.digest();
        let mut whole = object! {"id": &id};
        whole.merge(&row);
        whole.set("created", today::now());
        self.db
            .transaction(|| self.add("proposals", &whole, &["created"]))?;
        Ok(id)
    }

    /// The id is chosen by the caller, so that sending it twice adds it once.
    pub fn add_review(&self, given: &Review) -> Result<bool> {
        let key = candidate::key(given.reading, given.surface)?;
        let decision = choice(given.decision, "decision", &DECISIONS)?;
        if ["withdrawn", "abstained"].contains(&decision) != given.label.is_none() {
            return refused("a label is needed, except to withdraw or to abstain");
        }
        let negative = given.label.is_some_and(|label| NEGATIVE.contains(&label));
        let approved = decision == "approved";
        if let Some(scope) = given.scope {
            choice(scope, "scope", &SCOPES)?;
            if !approved || !negative {
                return refused("a scope is only for a negative label that is approved");
            }
        }
        if let Some(label) = given.label {
            choice(label, "label", &LABELS)?;
        }
        if checked(given.reviewer, "reviewer")?.contains('@') {
            return refused("reviewer: a short name, not an address");
        }
        let named = format!("{} → {}", key.0, key.1);
        self.db.transaction(|| {
            if let Some(proposal) = given.proposal {
                let sql = "SELECT key_reading,key_surface FROM proposals WHERE id=?";
                let known = self.db.first(sql, &[proposal.into()])?;
                if known.map(|row| row.key()).as_ref() != Some(&key) {
                    return refused("the proposal is unknown or about another candidate");
                }
            }
            if approved && negative {
                if let Some(against) = self.protection(&key)? {
                    return refused(format!("{named}: {against}"));
                }
            }
            if approved && given.label.is_some_and(|label| label.starts_with("valid")) {
                let rules = "SELECT key_reading,key_surface,match,record FROM current_records WHERE kind='excluded'";
                for rule in self.db.all(rules, &[])? {
                    let hit = match rule.text("match") {
                        "exact" => rule.key() == key,
                        _ => candidate::excluded(&rule.key(), &key.0, &key.1),
                    };
                    if hit {
                        let by = rule.text("record");
                        return refused(format!("{named}: excluded by {by}; change that first"));
                    }
                }
            }
            if decision == "abstained" && self.approved(&key)?.is_some() {
                return refused(format!("{named}: approved already; withdraw that first"));
            }
            let created = given.created.map(|created| checked(created, "created"));
            let row = object! {
                "id": checked(given.id, "id")?,
                "key_reading": &key.0,
                "key_surface": &key.1,
                "decision": decision,
                "label": given.label,
                "scope": given.scope,
                "proposal": given.proposal,
                "reviewer": given.reviewer,
                "reason": checked(given.reason, "reason")?,
                "created": created.transpose()?.map_or_else(today::now, str::to_owned),
            };
            self.add("reviews", &row, &["created"])
        })
    }

    /// Why a candidate may not be taken away.
    pub fn protection(&self, key: &Key) -> Result<Option<String>> {
        let sql = "SELECT kind,name,record FROM current_records WHERE key_reading=? AND key_surface=? AND kind<>'excluded' ORDER BY kind LIMIT 1";
        let row = self.db.first(sql, &[(&key.0).into(), (&key.1).into()])?;
        Ok(row.map(|row| {
            let how = match row.text("kind") {
                "held" => "set aside",
                _ => "accepted",
            };
            format!("{how} by {}, {}", row.text("name"), row.text("record"))
        }))
    }

    /// The label that people agreed on, and its scope.
    pub fn approved(&self, key: &Key) -> Result<Option<(String, Option<String>)>> {
        let sql = "SELECT label,scope FROM approved_labels WHERE key_reading=? AND key_surface=?";
        let row = self.db.first(sql, &[(&key.0).into(), (&key.1).into()])?;
        Ok(row.map(|row| {
            let scope = row["scope"].as_str().map(str::to_owned);
            (row.text("label").to_owned(), scope)
        }))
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

    /// A source, and inputs as `[id, reading, split]`.
    pub fn with_inputs(name: &str, publishable: bool, inputs: &[[&str; 3]]) -> (Store, i64) {
        let store = Store::in_memory().unwrap();
        let source = add_source(&store, name, publishable);
        for [id, reading, split] in inputs {
            let input = object! {"id": *id, "reading": *reading, "category": "loanword", "family": *id, "unfinished": "", "split": *split, "roots": Vec::<String>::new()};
            store.add_inputs(source, &[input]).unwrap();
        }
        (store, source)
    }

    pub fn add_source(store: &Store, name: &str, publishable: bool) -> i64 {
        let source = Source {
            name,
            sha256: "0",
            kind: "synthetic",
            license: "MIT",
            origin: "test",
            publishable,
        };
        store.add_source(&source).unwrap().0
    }

    /// `[kind, reading, surface]`; a rule is one for this candidate only.
    pub fn add_record(store: &Store, source: i64, name: &str, [kind, reading, surface]: [&str; 3]) {
        let record = Record {
            record: name,
            item: 0,
            kind,
            category: "c",
            reading,
            surface,
            matches: (kind == "excluded").then_some("exact"),
            original: "{}".into(),
        };
        store.add_record(source, record).unwrap();
    }

    /// What the app showed for one input.
    pub fn show(store: &Store, run: &str, input: &str, reading: &str, surfaces: &[&str]) {
        let one =
            |surface: &&str| object! {"reading": reading, "surface": *surface, "origin": "search"};
        let found = object! {"candidates": surfaces.iter().map(one).collect::<Value>()};
        let place = Place {
            stage: "presented",
            mode: "conversion",
            limit: 30,
        };
        store.add_retrieval(run, input, &place, Ok(&found)).unwrap();
    }

    pub fn start(store: &Store, run: &str) {
        let manifest = store.add_manifest("run", &Value::map()).unwrap();
        store.start_run(run, &prints(), None, &manifest).unwrap();
    }

    pub fn propose(store: &Store, [reading, surface, label]: [&str; 3], version: &str) -> String {
        let proposal = Proposal {
            reading,
            surface,
            label,
            proposer: "rules",
            version,
            reason: "split-loanword",
            evidence: &object! {"word": "クラウド"},
            origins: "search",
            confidence: Value::Null,
        };
        store.add_proposal(&proposal).unwrap()
    }

    /// A folder of its own that is gone in the end.
    pub struct Folder(pub PathBuf);

    impl Folder {
        pub fn new(name: &str) -> Self {
            let name = format!("ime-quality-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().canonicalize().unwrap().join(name);
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        pub fn names(&self) -> Vec<String> {
            let names = fs::read_dir(&self.0).unwrap();
            let mut names: Vec<String> = names
                .map(|one| one.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn filled(root: &Path, path: &Path) -> Store {
        let store = Store::create(root, path).unwrap();
        let input = object! {"id": "i", "reading": "あ", "category": "c", "family": "f", "unfinished": "", "split": "train", "roots": Vec::<String>::new()};
        let source = add_source(&store, "test", true);
        store.add_inputs(source, &[input]).unwrap();
        store
    }

    fn count(store: &Store, table: &str) -> i64 {
        store.counts().unwrap()[table].as_int().unwrap()
    }

    #[test]
    fn an_older_file_is_brought_up_to_date_and_kept() {
        let (root, folder) = (paths::root().unwrap(), Folder::new("migrate"));
        let path = folder.0.join("q.sqlite3");
        drop(filled(&root, &path));
        // One that fails in the middle changes nothing.
        let broken = [
            MIGRATIONS[0],
            "CREATE TABLE more(id INTEGER) STRICT; CREATE TABLE inputs(id INTEGER) STRICT;",
        ];
        assert!(Store::migrate_to(&root, &path, &broken).is_err());
        assert_eq!(count(&Store::open(&root, &path).unwrap(), "inputs"), 1);
        let more = [
            MIGRATIONS[0],
            "ALTER TABLE inputs ADD COLUMN extra TEXT; CREATE TABLE more(id INTEGER) STRICT;",
        ];
        let done = Store::migrate_to(&root, &path, &more).unwrap();
        assert_eq!((done.before, done.after), (1, 2));
        assert_eq!(
            count(&Store::open(&root, &done.kept.unwrap()).unwrap(), "inputs"),
            1
        );
        // Now it is newer than what this program knows, and left alone.
        let before = fs::read(&path).unwrap();
        let other = folder.0.join("other.sqlite3");
        assert!(matches!(Store::open(&root, &path), Err(Error::Version(_))));
        assert!(matches!(
            Store::migrate(&root, &path),
            Err(Error::Version(_))
        ));
        assert!(matches!(
            Store::restore(&root, &path, &other),
            Err(Error::Version(_))
        ));
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[test]
    fn a_backup_is_put_in_place_and_what_was_there_is_kept() {
        let (root, folder) = (paths::root().unwrap(), Folder::new("restore"));
        let [path, copy] = ["q.sqlite3", "b.sqlite3"].map(|name| folder.0.join(name));
        let store = filled(&root, &path);
        store.backup(&root, &copy).unwrap();
        assert!(matches!(store.backup(&root, &copy), Err(Error::Unsafe(_))));
        propose(&store, ["あ", "亜", "unknown"], "1");
        drop(store);
        let kept = Store::restore(&root, &copy, &path).unwrap().unwrap();
        assert_eq!(count(&Store::open(&root, &path).unwrap(), "proposals"), 0);
        assert_eq!(count(&Store::open(&root, &kept).unwrap(), "proposals"), 1);
        assert_eq!(folder.names().len(), 3, "{:?}", folder.names());
        // A damaged one, and something that is no database of this tool.
        let before = fs::read(&path).unwrap();
        let damage = Database::open(&copy, Access::Write).unwrap();
        damage
            .script("UPDATE inputs SET reading='a'||char(10)")
            .unwrap();
        drop(damage);
        assert!(matches!(
            Store::restore(&root, &copy, &path),
            Err(Error::Refused(_))
        ));
        fs::write(&copy, "text").unwrap();
        assert!(matches!(
            Store::restore(&root, &copy, &path),
            Err(Error::Version(_))
        ));
        assert!(matches!(
            Store::restore(&root, &path, &copy),
            Err(Error::Version(_))
        ));
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[test]
    fn a_proposal_is_no_decision_and_decisions_are_kept() {
        let (store, _) = with_inputs("test", true, &[]);
        let proposal = propose(&store, ["でーた", "デー太", "invalid"], "1");
        assert_eq!(
            propose(&store, ["データ", "デー太", "invalid"], "1"),
            proposal
        );
        let key = ("でーた".to_owned(), "デー太".to_owned());
        assert_eq!(store.approved(&key).unwrap(), None);
        let review = |id, decision, label, surface, reviewer| {
            store.add_review(&Review {
                id,
                reading: "でーた",
                surface,
                decision,
                label,
                scope: None,
                proposal: (id != "5").then_some(&proposal),
                reviewer,
                reason: "looked",
                created: None,
            })
        };
        let one = || review("1", "approved", Some("invalid"), "デー太", "me");
        assert_eq!((one().unwrap(), one().unwrap()), (true, false));
        review("2", "rejected", Some("valid"), "デー太", "me").unwrap();
        assert_eq!(store.approved(&key).unwrap().unwrap().0, "invalid");
        review("3", "withdrawn", None, "デー太", "me").unwrap();
        assert_eq!(store.approved(&key).unwrap(), None);
        assert!(review("4", "approved", Some("valid"), "別", "me").is_err());
        assert!(review("5", "approved", Some("valid"), "別", "me@example.com").is_err());
        for change in ["UPDATE reviews SET label='valid'", "DELETE FROM reviews"] {
            assert!(store.db.script(change).is_err(), "{change}");
        }
        assert_eq!(count(&store, "reviews"), 3);
    }

    pub fn prints() -> Value {
        let pairs = FINGERPRINTS.iter().map(|name| ((*name).to_owned(), "x"));
        pairs.collect::<crate::value::Map>().into()
    }

    /// Databases are compared by this text, the older ones too.
    #[test]
    fn the_tables_of_a_version_never_change() {
        let hash = oreoreime_core::sha256::hex(MIGRATIONS[0].as_bytes());
        assert_eq!(
            hash,
            "76970dfa057d8fae2b0636a7ffbc73ed164f62aaa858cc54f5a8a0422f16b3fb"
        );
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
