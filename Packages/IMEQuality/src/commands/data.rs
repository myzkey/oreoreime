//! The commands that make inputs, collect candidates, and keep what is said of them.
use super::{newest, say, text, Call, Done};
use crate::{
    candidate::{LABELS, MODES, SCOPES, SPLITS, STAGES},
    classify::{self, Wanted},
    collect::{self, Begin, Options},
    error::{refused, Error, Result},
    evaluate, export,
    filter::{self, Files},
    fingerprints, generate, hash,
    importers::{self, Terms},
    lexicon::{self, Lexicon},
    object,
    probe::{Probe, Setting, ENGINE},
    review::{self, Person},
    store::{Migrated, Store, MIGRATIONS, VERSION},
    value::Value,
};
use std::{
    io::{IsTerminal, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

const INPUTS: &str = "build/quality/inputs.jsonl";
const EXPORT: &str = "build/quality/export";

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::Relaxed)
}

/// Ctrl-C, or somebody who asks the program to end, ends a run in order, so that it is
/// noted as given up and can go on later.
fn end_in_order() {
    extern "C" fn note(_: i32) {
        INTERRUPTED.store(true, Ordering::Relaxed);
    }
    extern "C" {
        fn signal(number: i32, handler: extern "C" fn(i32)) -> usize;
    }
    for number in [2, 15] {
        // SAFETY: SIGINT and SIGTERM; the handler only sets a flag.
        unsafe { signal(number, note) };
    }
}

fn done(result: Value, message: impl Into<String>) -> Result<Done> {
    Ok(Done {
        result,
        message: message.into(),
        good: true,
    })
}

fn usage<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::Usage(message.into()))
}

/// The words, and nothing but these.
fn among<'a>(name: &str, given: &[&str], choices: &[&'a str]) -> Result<Vec<&'a str>> {
    let one = |word: &&str| {
        let found = choices.iter().find(|choice| *choice == word).copied();
        found.ok_or_else(|| Error::Usage(format!("--{name}: one of {}", choices.join(", "))))
    };
    given.iter().map(one).collect()
}

fn name_of(path: &Path) -> String {
    path.display().to_string()
}

fn count(value: &Value) -> i64 {
    value.as_int().unwrap_or_default()
}

/// A row as wide as its columns.
fn columns(row: &Value, wide: &[(&str, usize)]) -> String {
    let column = |(name, width): &(&str, usize)| format!("{:width$}", text(&row[*name]));
    wide.iter().map(column).collect()
}

fn summary(result: &Value) -> String {
    let [inputs, failed, nothing, different, open] = [
        "inputs",
        "failed",
        "nothing_to_ask",
        "different_candidates",
        "unclassified",
    ]
    .map(|name| count(&result[name]));
    let mut lines = vec![
        format!(
            "{}: {}, {inputs} inputs, {failed} failed, {nothing} with nothing to ask for",
            text(&result["run"]),
            text(&result["status"])
        ),
        format!("{different} different candidates, {open} of them unclassified"),
    ];
    for row in result["requests"].items() {
        let time = row["milliseconds"].as_f64();
        let time = time.map_or(String::new(), |time| format!("  {time:.1} ms"));
        let of = |name: &str| count(&row[name]);
        lines.push(format!(
            "  {}{:>4}{:>7} requests{:>9} candidates{:>5} empty{:>5} errors{time}",
            columns(row, &[("mode", 11), ("stage", 10)]),
            of("retrieval_limit"),
            of("requests"),
            of("candidates"),
            of("empty"),
            of("errors")
        ));
    }
    let ranks = result["presented_by_rank"].pairs();
    let ranks: Vec<String> = ranks
        .map(|(place, n)| format!("{place}: {}", n.line()))
        .collect();
    lines.push(format!("  presented, by rank: {}", ranks.join(", ")));
    for row in result["categories"].items() {
        let of = |name: &str| count(&row[name]);
        lines.push(format!(
            "  {}{:>6} inputs{:>6} beginnings{:>5} failed",
            columns(row, &[("category", 13)]),
            of("inputs"),
            of("beginnings"),
            of("failed")
        ));
    }
    let errors = result["errors"].pairs();
    lines.extend(errors.map(|(error, n)| format!("  {} x {error}", n.line())));
    lines.join("\n")
}

/// A line every ten seconds, for whoever waits.
fn progress() -> impl FnMut(usize, usize, usize) {
    let started = Instant::now();
    let mut last = started;
    move |count, total, failed| {
        if last.elapsed().as_secs() < 10 && count != total {
            return;
        }
        last = Instant::now();
        let left = started.elapsed().as_secs_f64() / count as f64 * (total - count) as f64;
        let minutes = left / 60.0;
        say(&format!(
            "{count}/{total}, {failed} failed, about {minutes:.0} minutes left"
        ));
    }
}

struct Terminal;

impl Person for Terminal {
    fn ask(&mut self, prompt: &str) -> Option<String> {
        print!("{prompt}");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let read = std::io::stdin().read_line(&mut line).ok()?;
        (read > 0).then(|| line.trim_end_matches(['\n', '\r']).to_owned())
    }

    fn tell(&mut self, message: &str) {
        println!("{message}");
    }
}

impl Call {
    /// None when it is not one of the commands here.
    pub(super) fn data(&self, command: &str) -> Option<Result<Done>> {
        Some(match command {
            "init" => self.init(),
            "status" => self.status(),
            "generate" => self.generate(),
            "import" => self.import(),
            "migrate" => self.migrate(),
            "backup" => self.backup(),
            "restore" => self.restore(),
            "schema" => self.schema(),
            "collect" => self.collect(),
            "runs" => self.runs(),
            "classify" => self.classify(),
            "proposals" => self.proposals(),
            "review" => self.review(),
            "history" => self.history(),
            "export" => self.export(),
            "build-filter" => self.build_filter(),
            _ => return None,
        })
    }

    fn store_to_write(&self) -> Result<Store> {
        Store::open_to_write(&self.root, &self.database()?)
    }

    /// The word of an option that has to be one of these.
    fn one_of<'a>(&self, name: &str, choices: &[&'a str]) -> Result<Option<&'a str>> {
        let given = self.given.all(name);
        Ok(among(name, &given, choices)?.first().copied())
    }

    fn not_both(&self, one: &str, other: &str) -> Result<()> {
        if self.given.flag(one) && self.given.flag(other) {
            return usage(format!("either --{one} or --{other}"));
        }
        Ok(())
    }

    fn init(&self) -> Result<Done> {
        let database = self.database()?;
        Store::create(&self.root, &database)?;
        let name = name_of(&database);
        done(object! {"database": &name}, format!("Created {name}"))
    }

    fn status(&self) -> Result<Done> {
        // Not read-only: this also finishes what was cut short.
        let counts = self.store_to_write()?.counts()?;
        let line = |(name, n): &(String, Value)| format!("{name:16}{:>10}", count(n));
        let lines: Vec<String> = counts.pairs().map(line).collect();
        let database = name_of(&self.database()?);
        let version = i64::from(VERSION);
        done(
            object! {"database": database, "version": version, "counts": counts},
            lines.join("\n"),
        )
    }

    fn generate(&self) -> Result<Done> {
        let count = self.given.number("count", 1000i64)?;
        let seed = self.given.number("seed", 42i64)?;
        let output = self.path("output", INPUTS);
        let prefixes = self.given.flag("include-prefixes");
        let made = generate::generate(&self.root, count, seed, prefixes)?;
        importers::write_inputs(&self.root, &output, &made)?;
        let manifest = made.manifest;
        let parts = manifest["categories"].pairs();
        let mut lines: Vec<String> = parts
            .chain(manifest["splits"].pairs())
            .map(|(name, n)| format!("{name:14}{:>7}", super::data::count(n)))
            .collect();
        lines.push(format!(
            "{:14}{:>7}, {} of them with unfinished letters",
            "prefixes",
            manifest["prefixes"].line(),
            manifest["unfinished"].line()
        ));
        let beside = importers::manifest_of(&output);
        lines.push(format!(
            "Wrote {} and {}",
            output.display(),
            beside.file_name().unwrap_or_default().display()
        ));
        done(manifest, lines.join("\n"))
    }

    fn import(&self) -> Result<Done> {
        let kind = self.given.place(0, "KIND").ok();
        let file = self.given.place(1, "FILE").ok().map(PathBuf::from);
        if let Some(kind) = kind.filter(|kind| !importers::KINDS.contains(kind)) {
            let kinds = importers::KINDS.join(", ");
            return usage(format!("{kind}: not one of {kinds}"));
        }
        let whole = self.given.flag("repository");
        if whole == kind.is_some() {
            return refused("either --repository, or a kind and a file");
        }
        let given = match (kind, file) {
            (Some(kind), Some(file)) => Some((kind, file)),
            (Some(_), None) => return refused("a kind needs a file"),
            _ => None,
        };
        let (store, root) = (self.store_to_write()?, &self.root);
        let files = match given {
            None => importers::repository(&store, root)?,
            Some(("labels", file)) => vec![export::import_labels(root, &store, &file)?],
            Some(("inputs", file)) => vec![importers::inputs(&store, root, &file)?.counts],
            Some((kind, file)) => {
                let terms = Terms {
                    license: self.given.get("license"),
                    origin: self.given.get("origin"),
                };
                vec![importers::file(&store, root, kind, &file, &terms)?]
            }
        };
        let line = |item: &Value| {
            let (name, records) = (text(&item["name"]), item["records"].line());
            format!("{name}: {records} records, {} added", item["added"].line())
        };
        let lines: Vec<String> = files.iter().map(line).collect();
        done(object! {"files": files}, lines.join("\n"))
    }

    fn migrate(&self) -> Result<Done> {
        let Migrated {
            before,
            after,
            kept,
        } = Store::migrate(&self.root, &self.database()?)?;
        let kept = kept.as_deref().map(name_of);
        let message = match &kept {
            Some(kept) => format!("Version {before} → {after}; the old file is {kept}"),
            None => format!("Version {after} already"),
        };
        let (before, after) = (i64::from(before), i64::from(after));
        done(
            object! {"before": before, "after": after, "kept": kept},
            message,
        )
    }

    fn backup(&self) -> Result<Done> {
        let target = self.given.place(0, "FILE")?;
        let target = self.store()?.backup(&self.root, target.as_ref())?;
        let name = name_of(&target);
        done(object! {"backup": &name}, format!("Wrote {name}"))
    }

    fn restore(&self) -> Result<Done> {
        let (source, database) = (self.given.place(0, "FILE")?, self.database()?);
        let kept = Store::restore(&self.root, source.as_ref(), &database)?;
        let (kept, name) = (kept.as_deref().map(name_of), name_of(&database));
        let mut message = format!("Restored {name}");
        if let Some(kept) = &kept {
            message += &format!("; what was there is now {kept}");
        }
        done(object! {"database": name, "kept": kept}, message)
    }

    fn schema(&self) -> Result<Done> {
        let script = MIGRATIONS.join("\n").trim().to_owned();
        let sha256 = Value::from(&script).digest();
        let message = format!("-- Version {VERSION}\n{script}");
        done(
            object! {"version": i64::from(VERSION), "sha256": sha256, "sql": script},
            message,
        )
    }

    fn collect(&self) -> Result<Done> {
        let input = PathBuf::from(self.given.need("input")?);
        self.not_both("resume", "again")?;
        let chosen = |name: &str, every: &[&'static str]| -> Result<Vec<&'static str>> {
            let given = self.given.all(name);
            if given.is_empty() || given.contains(&"all") {
                return Ok(every.to_vec());
            }
            among(name, &given, every)
        };
        let standard = Options::default();
        let timeout = self.given.get("timeout").map(str::parse).transpose();
        let options = Options {
            limit: self.given.number("limit", standard.limit)?,
            stages: chosen("stage", &STAGES)?,
            modes: chosen("mode", &MODES)?,
            splits: chosen("split", &SPLITS)?,
            retries: self.given.number("retries", standard.retries)?,
            timeout: timeout
                .map_err(|_| Error::Usage("--timeout: not a number".into()))?
                .unwrap_or(standard.timeout),
            jobs: self.given.number("jobs", standard.jobs)?,
            interrupted,
        };
        options.check()?;
        end_in_order();
        let (root, database) = (&self.root, self.database()?);
        let store = self.store_to_write()?;
        let alone = collect::alone(&database)?;
        let made = importers::inputs(&store, root, &input)?;
        let wanted = |item: &Value| options.splits.contains(&text(&item["split"]));
        let inputs: Vec<Value> = made.records.into_iter().filter(wanted).collect();
        if inputs.is_empty() {
            return refused("no input of these splits");
        }
        say("Reading the engine");
        let engine = root.join(ENGINE);
        let (parts, details) = fingerprints::engine(root, &engine)?;
        let ids: Value = inputs.iter().map(|item| &item["id"]).collect();
        let mut prints = parts.clone();
        prints.set("commit", fingerprints::commit(root)?);
        prints.set("input", ids.digest());
        prints.set("config", options.shaping().digest());
        let content = object! {
            "inputs": inputs.len(), "options": options.shaping(), "generator": &made.manifest, "engine": details,
            "environment": evaluate::environment(), "jobs": options.jobs,
        };
        let manifest = store.add_manifest("run", &content)?;
        let begin = match (self.given.flag("resume"), self.given.flag("again")) {
            (true, _) => Begin::Resume,
            (_, true) => Begin::Again,
            _ => Begin::New,
        };
        if interrupted() {
            return Err(Error::Stopped);
        }
        let seed = made.manifest["seed"].as_int();
        let run = collect::open_run(&store, &prints, begin, seed, &manifest)?;
        say(&format!("{run}: {} inputs", inputs.len()));
        let start = |stop| {
            let setting = Setting {
                timeout: options.timeout,
                stop,
                ..Setting::default()
            };
            Probe::start(root, setting)
        };
        collect::collect(&store, &run, &inputs, &options, start, progress()).map_err(|error| {
            match error {
                Error::Unusable(why) => Error::Unusable(format!("{why}; go on with --resume")),
                other => other,
            }
        })?;
        if fingerprints::engine(root, &engine)?.0 != parts {
            store.finish_run(&run, "failed")?;
            return refused(format!(
                "{run}: the engine changed in the meantime; start a new run"
            ));
        }
        let result = collect::summary(&store, &run)?;
        drop(alone);
        Ok(Done {
            message: summary(&result),
            good: count(&result["failed"]) == 0,
            result,
        })
    }

    fn runs(&self) -> Result<Done> {
        let store = self.store()?;
        if let Ok(run) = self.given.place(0, "RUN") {
            let result = collect::summary(&store, run)?;
            let message = summary(&result);
            return done(result, message);
        }
        let sql = "SELECT id,created,status,(SELECT count(*) FROM collected WHERE run=runs.id) AS inputs FROM runs ORDER BY rowid";
        let runs = store.db.all(sql, &[])?;
        let line = |row: &crate::sqlite::Row| {
            let [id, created, status] = ["id", "created", "status"].map(|name| row.text(name));
            format!(
                "{id}  {created}  {status:10}{:>7} inputs",
                row.int("inputs")
            )
        };
        let lines: Vec<String> = runs.iter().map(line).collect();
        let runs: Value = runs.iter().map(crate::sqlite::Row::object).collect();
        done(object! {"runs": runs}, or(lines, "No runs yet"))
    }

    fn classify(&self) -> Result<Done> {
        let dry_run = self.given.flag("dry-run");
        let path = lexicon::configured(&self.root)?;
        let lexicon = Lexicon::open(&path)?;
        let store = if dry_run {
            self.store()?
        } else {
            self.store_to_write()?
        };
        let run = newest(&store, self.given.get("run"))?;
        let print = hash::file(&path).map_err(crate::error::about(&path))?;
        let result = classify::classify(&self.root, &store, &run, &lexicon, &print, dry_run)?;
        let would = if dry_run {
            "would be added"
        } else {
            "proposals added"
        };
        let mut lines = vec![
            format!(
                "{run} ({}), rules {}: {} {would}, {} known, {} decided by people, {} held out",
                text(&result["status"]),
                text(&result["version"]),
                result["added"].line(),
                result["known"].line(),
                result["reviewed"].line(),
                result["held_out"].line()
            ),
            format!(
                "  {:45}{:>11}{:>11}{:>7}",
                "", "candidates", "presented", "1-8"
            ),
        ];
        for row in result["proposals"].items() {
            let [candidates, presented, first] =
                ["candidates", "presented", "first_page"].map(|name| count(&row[name]));
            let named = columns(row, &[("label", 18), ("reason", 27)]);
            lines.push(format!(
                "  {named}{candidates:>11}{presented:>11}{first:>7}"
            ));
        }
        lines.push(if dry_run {
            "Nothing was written".into()
        } else {
            "Only proposals: no label and no exclusion was changed".into()
        });
        done(result, lines.join("\n"))
    }

    fn wanted(&self, status: Option<&'static str>) -> Result<Wanted<'_>> {
        Ok(Wanted {
            label: self.one_of("label", &LABELS)?,
            reason: self.given.get("reason"),
            limit: self.given.number("limit", 50i64)?,
            status,
        })
    }

    fn proposals(&self) -> Result<Done> {
        let wanted = self.wanted(None)?;
        let store = self.store()?;
        let run = newest(&store, self.given.get("run"))?;
        let rows = classify::queue(&store, &run, &wanted)?;
        let rows: Vec<Value> = rows.into_iter().map(Value::from).collect();
        let line = |row: &Value| {
            let rank = row["rank"].as_int().map_or("-".into(), |n| n.to_string());
            format!(
                "{rank:>3} {:>4}  {}{} → {}  {}",
                count(&row["inputs"]),
                columns(row, &[("label", 18), ("reason", 27)]),
                text(&row["reading"]),
                text(&row["surface"]),
                text(&row["evidence"])
            )
        };
        let lines: Vec<String> = rows.iter().map(line).collect();
        done(
            object! {"run": run, "proposals": rows},
            or(lines, "Nothing to look at"),
        )
    }

    fn review(&self) -> Result<Done> {
        self.not_both("write", "read")?;
        let status = self.one_of("status", &["pending", "abstained", "rejected"])?;
        let sort = self.one_of("sort", &["impact", "reading"])?;
        let scope = self.one_of("scope", &SCOPES)?;
        let wanted = self.wanted(status.or(Some("pending")))?;
        let (write, read) = (self.given.path("write"), self.given.path("read"));
        let reviewer = self.given.get("reviewer").unwrap_or_default();
        if write.is_none() && reviewer.is_empty() {
            return refused("--reviewer: who decides? a short name");
        }
        if let Some(file) = read {
            let store = self.store_to_write()?;
            let counts = review::read_table(&store, &self.root, &file, reviewer)?;
            let message = format!(
                "{} decisions taken over, {} known, {} rows left empty",
                counts["added"].line(),
                counts["known"].line(),
                counts["empty"].line()
            );
            return done(counts, message);
        }
        if write.is_none() && !std::io::stdin().is_terminal() {
            return refused("one by one needs a terminal; use --write and --read for a table");
        }
        let store = self.store_to_write()?;
        let run = newest(&store, self.given.get("run"))?;
        let rows = review::waiting(&store, &run, &wanted, sort == Some("reading"))?;
        if let Some(file) = write {
            review::write_table(&self.root, &file, &rows)?;
            let count = rows.len();
            return done(
                object! {"rows": count},
                format!(
                    "Wrote {count} proposals to {}; fill in the first four columns, then use --read",
                    file.display()
                ),
            );
        }
        let counts = review::one_by_one(&store, rows, reviewer, scope, &mut Terminal)?;
        let message = format!(
            "{} decided, {} skipped, {} undone",
            counts["decided"].line(),
            counts["skipped"].line(),
            counts["undone"].line()
        );
        done(counts, message)
    }

    fn history(&self) -> Result<Done> {
        if let Some(id) = self.given.get("withdraw") {
            let part = |name| self.given.get(name).filter(|text| !text.is_empty());
            let (Some(reviewer), Some(reason)) = (part("reviewer"), part("reason")) else {
                return refused("--withdraw needs --reviewer and --reason");
            };
            review::withdraw(&self.store_to_write()?, id, reviewer, reason)?;
            return done(object! {"withdrawn": id}, format!("Withdrew {id}"));
        }
        let (reading, surface) = (
            self.given.place(0, "READING"),
            self.given.place(1, "SURFACE"),
        );
        let limit = self.given.number("limit", 50i64)?;
        let rows = review::history(&self.store()?, reading.ok(), surface.ok(), limit)?;
        let line = |row: &Value| {
            let or = |name: &str| row[name].as_str().unwrap_or("-");
            format!(
                "{}  {}{:18}{:12}{} → {}  {}: {}  {}",
                text(&row["created"]),
                columns(row, &[("decision", 10)]),
                or("label"),
                or("scope"),
                text(&row["reading"]),
                text(&row["surface"]),
                text(&row["reviewer"]),
                text(&row["reason"]),
                text(&row["id"])
            )
        };
        let lines: Vec<String> = rows.iter().map(line).collect();
        done(object! {"reviews": rows}, or(lines, "No decisions"))
    }

    fn export(&self) -> Result<Done> {
        self.one_of("format", &["jsonl"])?;
        let output = self.path("output", EXPORT);
        let manifest = export::export(&self.root, &self.store()?, &output)?;
        let id: String = text(&manifest["id"]).chars().take(12).collect();
        let mut lines = vec![format!("Wrote {}, {id}", output.display())];
        let line = |name: &str, n: &Value| format!("  {name:26}{:>7}", count(n));
        let files = manifest["files"].pairs();
        lines.extend(files.map(|(name, file)| line(name, &file["records"])));
        for part in ["labels", "scopes"] {
            lines.extend(manifest[part].pairs().map(|(name, n)| line(name, n)));
        }
        for (name, n) in manifest["left_out"].pairs() {
            lines.push(format!("  left out, {name}: {}", n.line()));
        }
        done(manifest, lines.join("\n"))
    }

    fn build_filter(&self) -> Result<Done> {
        self.not_both("dry-run", "write")?;
        let (files, write) = (Files::of(&self.root), self.given.flag("write"));
        let plan = match self.given.path("labels") {
            Some(folder) => {
                let labels = filter::labels_from(&self.root, &folder)?;
                filter::plan(&self.root, &labels, None, &files.table)?
            }
            None => {
                let store = self.store()?;
                let labels = filter::labels_of(&store)?;
                filter::plan(&self.root, &labels, Some(&store), &files.table)?
            }
        };
        if write {
            filter::write(&plan, &files)?;
        }
        let mut result = object! {"written": write};
        result.merge(&plan.summary());
        let last = if write {
            "Wrote the table and the Swift file; review them with git diff"
        } else {
            "Nothing was written; use --write"
        };
        done(result, format!("{}\n{last}", plan.describe()))
    }
}

fn or(lines: Vec<String>, nothing: &str) -> String {
    if lines.is_empty() {
        nothing.into()
    } else {
        lines.join("\n")
    }
}
