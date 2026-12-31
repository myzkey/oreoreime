//! Adds approved candidates to the exclusions of the app. The only part of the tool that
//! writes into the repository beside the records of `gate` and of the datasets, and only
//! these two files.
use crate::{
    candidate::{excluded, normalized_reading, Key},
    classify::{listed, LISTS},
    error::{about, refused, Error, Result},
    export::{self, Contents, Lines, FILES, PROTECTED},
    importers::COLUMNS,
    object, paths,
    store::Store,
    table,
    value::{Map, Value},
};
use oreoreime_core::sha256;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, PoisonError},
};

const TABLE: &str = "Data/default-candidate-exclusions.tsv";
const SWIFT: &str = "Packages/IMECore/Sources/Domain/DefaultCandidateExclusions.generated.swift";
/// Before the id of the decision, in the source of a row that was added here.
const MARK: &str = "ime-quality:";
/// Spellings that the tests of the app expect, whatever the database knows.
const FIXTURES: [&str; 7] = [
    "quality-corpus.json",
    "context-regression.json",
    "native-scenarios-development.json",
    "native-scenarios-validation.json",
    "anthy-corpus-1.json",
    "suggestion-positive-v1.json",
    "suggestion-accepted-variants-v1.json",
];

/// What a label says, and where: the scope of the row that it becomes.
fn reach(label: &str, scope: Option<&str>) -> Option<&'static str> {
    match (label, scope?) {
        ("invalid", "everywhere") => Some("everywhere"),
        ("invalid" | "low_quality", "suggestions") => Some("suggestions"),
        _ => None,
    }
}

fn why(reason: &str, word: &str) -> Option<String> {
    Some(match reason {
        "split-loanword" => format!("外来語「{word}」を割った表記"),
        "split-loanword-into-words" => format!("外来語「{word}」を別の語に割った表記"),
        "number-changed" => "打った数が変わる表記".into(),
        "mixed-kana" => format!("「{word}」のかなが混ざった表記"),
        _ => return None,
    })
}

/// One line of the table, as COLUMNS has it.
type Row = [String; COLUMNS.len()];

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name].as_str().unwrap_or_default()
}

fn key(row: &Row) -> Key {
    (row[1].clone(), row[2].clone())
}

fn hits(row: &Row, key: &Key) -> bool {
    let rule = (row[1].clone(), row[2].clone());
    match row[3].as_str() {
        "exact" => rule == *key,
        _ => excluded(&rule, &key.0, &key.1),
    }
}

/// The table and the Swift file made of it.
pub struct Files {
    pub table: PathBuf,
    pub swift: PathBuf,
}

impl Files {
    pub fn of(root: &Path) -> Self {
        Self {
            table: root.join(TABLE),
            swift: root.join(SWIFT),
        }
    }
}

/// The Swift file for this table. The rules are in Tools/xtask, for the build too.
fn generated(root: &Path, table: &str) -> Result<String> {
    // One cargo at a time: another might put a new program in the place of the one that
    // is just starting.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut command = Command::new("cargo");
    command
        .args(["run", "--quiet", "--locked", "--manifest-path"])
        .arg(root.join("Tools/xtask/Cargo.toml"))
        .args(["--", "generate-default-exclusions", "--render"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let unusable = |e: io::Error| Error::Unusable(format!("cargo: {e}"));
    let mut process = command.spawn().map_err(unusable)?;
    if let Some(mut input) = process.stdin.take() {
        // Whoever stops reading says why at the end.
        let _ = input.write_all(table.as_bytes());
    }
    let done = process.wait_with_output().map_err(unusable)?;
    if done.status.success() {
        return String::from_utf8(done.stdout).map_err(|_| Error::Refused("not UTF-8".into()));
    }
    if done.status.code().is_none() {
        return Err(Error::Unusable(format!("cargo xtask: {}", done.status)));
    }
    let why = String::from_utf8_lossy(&done.stderr).trim().to_owned();
    refused(if why.is_empty() { "refused" } else { &why })
}

fn rows(table: &str) -> Result<Vec<Row>> {
    let rows = table::rows(table, '\t', false).map_err(Error::Refused)?;
    let rows = rows.into_iter().skip(1).filter(|row| !row.is_empty());
    rows.map(|row| {
        Row::try_from(row).map_err(|_| Error::Refused("a row with other columns".into()))
    })
    .collect()
}

fn written(rows: &[Row]) -> String {
    let lines = rows
        .iter()
        .map(|row| table::line(row.iter().map(String::as_str), '\t'));
    table::line(COLUMNS, '\t') + &lines.collect::<String>()
}

fn within(place: &str, error: Error) -> Error {
    crate::candidate::within(place, error)
}

/// What must stay, in the order in which it was named.
#[derive(Default)]
struct Stay {
    order: Vec<Key>,
    why: HashMap<Key, String>,
}

impl Stay {
    fn add(&mut self, key: Key, why: impl FnOnce() -> String) {
        if !self.why.contains_key(&key) {
            self.order.push(key.clone());
            self.why.insert(key, why());
        }
    }
}

/// From the files as they are now and not as once imported.
fn protected(root: &Path, labels: &Lines) -> Result<Stay> {
    let mut found = Stay::default();
    debug_assert_eq!(FILES[3], PROTECTED);
    for line in &labels[3] {
        let key = (
            text(line, "reading").to_owned(),
            text(line, "surface").to_owned(),
        );
        found.add(key, || {
            format!("{} by {}", text(line, "kind"), text(line, "record"))
        });
    }
    for name in FIXTURES {
        let place = root.join("Tests/Fixtures").join(name);
        let bytes = paths::limited(root, &place, paths::MAX_FILE)?;
        let items =
            Value::parse(&bytes).map_err(|e| Error::Refused(format!("{name}: not JSON ({e})")))?;
        for item in items.items() {
            let reading = normalized_reading(text(item, "reading"));
            for surface in item["accepted"].items().filter_map(Value::as_str) {
                found.add((reading.clone(), surface.to_owned()), || {
                    format!("{name}: {}", text(item, "id"))
                });
            }
        }
    }
    for (name, path) in LISTS {
        for (reading, surfaces) in listed(root, path)? {
            let reading = normalized_reading(&reading);
            for surface in surfaces {
                found.add((reading.clone(), surface), || format!("the {name} list"));
            }
        }
    }
    Ok(found)
}

fn row(label: &Value, scope: &str) -> Row {
    let (proposal, review) = (&label["proposal"], &label["review"]);
    let reason = text(review, "reason");
    let known = reason
        .starts_with("as proposed: ")
        .then(|| {
            why(
                text(proposal, "reason"),
                text(&proposal["evidence"], "word"),
            )
        })
        .flatten();
    let reason = known.unwrap_or_else(|| reason.into());
    let (reading, surface) = (text(label, "reading"), text(label, "surface"));
    let id = [reading, surface].into_iter().collect::<Value>().digest();
    let typing = if scope == "suggestions" {
        "。入力中の候補だけ"
    } else {
        ""
    };
    [
        format!("quality-{}", &id[..16]),
        reading.into(),
        surface.into(),
        "exact".into(),
        format!("{reason}。人が確認。完全一致のみ{typing}"),
        format!("{MARK}{}", text(review, "id")),
        scope.into(),
    ]
}

/// What the files would be.
pub struct Plan {
    table: String,
    swift: String,
    before: Vec<u8>,
    pub added: Vec<Row>,
    pub removed: Vec<Row>,
    passed_over: BTreeMap<String, usize>,
    total: usize,
}

/// Only if this database knows the decision, and that it no longer stands.
fn taken_back(store: &Store, row: &Row) -> Result<bool> {
    let known = "SELECT 1 FROM reviews WHERE id=?";
    let review = row[5].trim_start_matches(MARK);
    if store.db.first(known, &[review.into()])?.is_none() {
        return Ok(false);
    }
    let now = store.approved(&key(row))?;
    let now = now.and_then(|(label, scope)| reach(&label, scope.as_deref()));
    Ok(now != Some(row[6].as_str()))
}

/// `store` tells which decisions were taken back; without it nothing is.
pub fn plan(root: &Path, labels: &Lines, store: Option<&Store>, table: &Path) -> Result<Plan> {
    let name = table.display().to_string();
    let before = paths::limited(root, table, paths::MAX_FILE)?;
    let old =
        std::str::from_utf8(&before).map_err(|_| Error::Refused(format!("{name}: not UTF-8")))?;
    generated(root, old).map_err(|e| within(&name, e))?;
    let (mut keep, mut removed) = (Vec::new(), Vec::new());
    for row in rows(old).map_err(|e| within(&name, e))? {
        let back = match store {
            Some(store) if row[5].starts_with(MARK) => taken_back(store, &row)?,
            _ => false,
        };
        if back { &mut removed } else { &mut keep }.push(row);
    }
    let stay = protected(root, labels)?;
    let mut passed_over: BTreeMap<String, usize> = BTreeMap::new();
    let mut added = Vec::new();
    for label in labels[..3].iter().flatten() {
        let key = (
            text(label, "reading").to_owned(),
            text(label, "surface").to_owned(),
        );
        let named = format!("{} → {}", key.0, key.1);
        let (what, scope) = (text(label, "label"), label["scope"].as_str());
        let passed = match (what, scope, reach(what, scope)) {
            ("invalid", None, _) => "scope_undecided",
            ("invalid", _, None) | ("low_quality", Some(_), None) => "narrower_scope",
            ("invalid" | "low_quality", _, Some(to)) => {
                if text(label, "split") == "holdout" {
                    "held_out"
                } else if let Some(why) = stay.why.get(&key) {
                    return refused(format!("{named}: approved as invalid, but {why}"));
                } else if key.0 == normalized_reading(&key.1) {
                    return refused(format!(
                        "{named}: only the reading itself, which always has to stay"
                    ));
                } else if keep.iter().any(|rule| {
                    hits(rule, &key) && (rule[6] == "everywhere" || to == "suggestions")
                }) {
                    "excluded_already"
                } else {
                    added.push(row(label, to));
                    continue;
                }
            }
            _ => "another_label",
        };
        *passed_over.entry(passed.into()).or_default() += 1;
    }
    let text = if added.is_empty() && removed.is_empty() {
        old.to_owned()
    } else {
        // Those written by hand stay where they are, word for word.
        let (mut mine, mut all): (Vec<Row>, Vec<Row>) =
            keep.into_iter().partition(|row| row[5].starts_with(MARK));
        mine.extend(added.iter().cloned());
        mine.sort_by_key(key);
        all.extend(mine);
        written(&all)
    };
    let new = |e| within("the new table", e);
    let swift = generated(root, &text).map_err(new)?;
    let checked = rows(&text).map_err(new)?;
    for row in &checked {
        // Rules by hand may reach further than one candidate.
        let hit = stay.order.iter().find(|key| {
            let held = stay.why[*key].starts_with("held");
            !held && hits(row, key)
        });
        if let Some(key) = hit {
            let why = &stay.why[key];
            return refused(format!(
                "{} would take away {} → {} ({why})",
                row[0], key.0, key.1
            ));
        }
    }
    Ok(Plan {
        table: text,
        swift,
        before,
        added,
        removed,
        passed_over,
        total: checked.len(),
    })
}

pub fn labels_of(store: &Store) -> Result<Lines> {
    Ok(export::contents(store)?.lines)
}

pub fn labels_from(root: &Path, folder: &Path) -> Result<Lines> {
    let Contents { lines, .. } = export::read(root, folder)?;
    Ok(lines)
}

/// Both files or neither.
pub fn write(plan: &Plan, files: &Files) -> Result<()> {
    write_with(plan, files, &|from, to| fs::rename(from, to))
}

fn write_with(
    plan: &Plan,
    files: &Files,
    replace: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> Result<()> {
    let table = fs::read(&files.table).map_err(about(&files.table))?;
    if table != plan.before {
        let name = files.table.display();
        return refused(format!("{name}: changed in the meantime"));
    }
    let old = fs::read(&files.swift).map_err(about(&files.swift))?;
    let mut ready: Vec<PathBuf> = Vec::new();
    let mut work = || {
        for (path, text) in [(&files.table, &plan.table), (&files.swift, &plan.swift)] {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let beside = path.with_file_name(format!(".{name}.{}", std::process::id()));
            let mut file = fs::File::create_new(&beside).map_err(about(&beside))?;
            ready.push(beside);
            let rights = fs::metadata(path).map(|data| data.permissions());
            file.write_all(text.as_bytes())
                .and_then(|()| file.set_permissions(rights?))
                .map_err(about(path))?;
        }
        replace(&ready[0], &files.table).map_err(about(&files.table))?;
        replace(&ready[1], &files.swift).map_err(|error| {
            let _ = fs::write(&files.table, &plan.before);
            let _ = fs::write(&files.swift, &old);
            about(&files.swift)(error)
        })
    };
    let done = work();
    for beside in ready {
        let _ = fs::remove_file(beside);
    }
    done
}

impl Plan {
    pub fn summary(&self) -> Value {
        let rows = |rows: &[Row]| -> Value {
            let row = |row: &Row| -> Value {
                let names = COLUMNS.iter().map(|name| (*name).to_owned());
                names.zip(row.iter().cloned()).collect::<Map>().into()
            };
            rows.iter().map(row).collect()
        };
        object! {
            "added": rows(&self.added),
            "removed": rows(&self.removed),
            "passed_over": self.passed_over.clone().into_iter().collect::<Map>(),
            "total": self.total,
            "table_sha256": sha256::hex(self.table.as_bytes()),
            "swift_sha256": sha256::hex(self.swift.as_bytes()),
        }
    }

    pub fn describe(&self) -> String {
        let mut lines = Vec::new();
        for (sign, rows) in [("+", &self.added), ("-", &self.removed)] {
            for row in rows {
                lines.push(format!(
                    "{sign} {} → {}  {}  {}",
                    row[1], row[2], row[4], row[5]
                ));
            }
        }
        for (name, count) in &self.passed_over {
            lines.push(format!("  passed over, {name}: {count}"));
        }
        lines.push(format!(
            "{} added, {} removed, {} in all",
            self.added.len(),
            self.removed.len(),
            self.total
        ));
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        review::{self, tests::answer},
        store::tests::{propose, with_inputs, Folder},
    };

    const HAND: [[&str; 7]; 2] = [
        [
            "hand-1",
            "でーた",
            "デー他",
            "contains",
            "わけ",
            "user-report:x",
            "everywhere",
        ],
        [
            "hand-2",
            "さーばー",
            "サー馬ー",
            "exact",
            "わけ",
            "suggestion-audit-v1:x",
            "everywhere",
        ],
    ];

    struct Set {
        root: PathBuf,
        folder: Folder,
        files: Files,
        store: Store,
        source: i64,
    }

    impl Set {
        fn new(name: &str) -> Self {
            let (root, folder) = (paths::root().unwrap(), Folder::new(name));
            let files = Files {
                table: folder.0.join("table.tsv"),
                swift: folder.0.join("x.swift"),
            };
            let line = |row: [&'static str; 7]| table::line(row, '\t');
            let text = line(COLUMNS) + &HAND.map(line).concat();
            fs::write(&files.table, &text).unwrap();
            fs::write(&files.swift, generated(&root, &text).unwrap()).unwrap();
            let inputs = [
                ["a", "くらうど", "train"],
                ["b", "さーばー", "development"],
                ["c", "かーてん", "holdout"],
                ["d", "でーた", "train"],
            ];
            let (store, source) = with_inputs("made up", true, &inputs);
            Self {
                root,
                folder,
                files,
                store,
                source,
            }
        }

        fn approve(&self, reading: &str, surface: &str, label: &str, scope: &str) {
            let proposal = propose(&self.store, [reading, surface, label], "1");
            let after = review::last(&self.store, reading, surface).unwrap();
            let row = object! {"reading": reading, "surface": surface, "label": label, "proposal": proposal, "after": after};
            review::decide(
                &self.store,
                &row,
                &answer("approve", "", scope, ""),
                "tester",
            )
            .unwrap();
        }

        fn plan(&self) -> Result<Plan> {
            plan(
                &self.root,
                &labels_of(&self.store)?,
                Some(&self.store),
                &self.files.table,
            )
        }

        fn write(&self) -> Plan {
            let plan = self.plan().unwrap();
            write(&plan, &self.files).unwrap();
            plan
        }

        fn text(&self) -> String {
            fs::read_to_string(&self.files.table).unwrap()
        }

        /// What was added after the two rows by hand: spelling and scope.
        fn added(&self) -> Vec<(String, String)> {
            let rows = rows(&self.text()).unwrap();
            assert_eq!(rows[..2], HAND.map(|row| row.map(str::to_owned)));
            rows[2..]
                .iter()
                .map(|row| (row[2].clone(), row[6].clone()))
                .collect()
        }
    }

    fn spellings(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|row| row[2].as_str()).collect()
    }

    #[test]
    fn only_what_is_approved_for_everywhere_gets_in() {
        let set = Set::new("filter-in");
        set.approve("くらうど", "クラウ度", "invalid", "everywhere");
        set.approve("くらうど", "九ラウ度", "invalid", "");
        set.approve("くらうど", "九ラウド", "invalid", "ranking");
        set.approve("くらうど", "蔵うど", "low_quality", "");
        set.approve("かーてん", "カー点", "invalid", "everywhere");
        set.approve("さーばー", "サー馬ー", "invalid", "everywhere");
        set.approve("でーた", "デー他", "invalid", "everywhere");
        propose(&set.store, ["くらうど", "苦ラウド", "invalid"], "1");
        // Looking changes nothing.
        let (before, swift) = (set.text(), fs::read(&set.files.swift).unwrap());
        set.plan().unwrap();
        assert_eq!(
            (set.text(), fs::read(&set.files.swift).unwrap()),
            (before.clone(), swift)
        );
        let plan = set.write();
        let passed: Vec<_> = plan
            .passed_over
            .iter()
            .map(|(name, n)| (name.as_str(), *n))
            .collect();
        assert_eq!(
            passed,
            [
                ("another_label", 1),
                ("excluded_already", 2),
                ("held_out", 1),
                ("narrower_scope", 1),
                ("scope_undecided", 1)
            ]
        );
        assert_eq!(set.added(), [("クラウ度".into(), "everywhere".into())]);
        let id = review::last(&set.store, "くらうど", "クラウ度").unwrap();
        assert_eq!(
            plan.added[0][4],
            "外来語「クラウド」を割った表記。人が確認。完全一致のみ"
        );
        assert_eq!(plan.added[0][5], format!("{MARK}{id}"));
        assert_eq!(
            fs::read_to_string(&set.files.swift).unwrap(),
            generated(&set.root, &set.text()).unwrap()
        );
        // Again adds nothing, and an export says the same.
        let again = set.write();
        assert!(again.added.is_empty() && again.removed.is_empty());
        let out = set.folder.0.join("out");
        export::export(&set.root, &set.store, &out).unwrap();
        let labels = labels_from(&set.root, &out).unwrap();
        let other = super::plan(&set.root, &labels, None, &set.files.table).unwrap();
        assert_eq!(other.summary(), again.summary());
        // Taken back, it leaves again; without the database nobody can tell.
        review::withdraw(&set.store, &id, "tester", "no").unwrap();
        let labels = labels_of(&set.store).unwrap();
        let blind = super::plan(&set.root, &labels, None, &set.files.table).unwrap();
        assert!(blind.removed.is_empty());
        assert_eq!(spellings(&set.write().removed), ["クラウ度"]);
        assert_eq!(set.text(), before);
    }

    #[test]
    fn what_is_right_but_not_while_typing_is_only_kept_from_suggestions() {
        let set = Set::new("filter-typing");
        set.approve("くらうど", "蔵うど", "low_quality", "suggestions");
        set.approve("くらうど", "九ラウド", "invalid", "suggestions");
        set.approve("さーばー", "サー馬ー", "low_quality", "suggestions");
        let plan = set.write();
        assert_eq!(
            plan.passed_over.into_iter().collect::<Vec<_>>(),
            [("excluded_already".into(), 1)]
        );
        let [one, other] = ["九ラウド", "蔵うど"].map(str::to_owned);
        assert_eq!(
            set.added(),
            [
                (one.clone(), "suggestions".into()),
                (other.clone(), "suggestions".into())
            ]
        );
        assert!(plan
            .added
            .iter()
            .all(|row| row[4].ends_with("入力中の候補だけ")));
        // Wrong everywhere after all: the row for suggestions gives way.
        set.approve("くらうど", "蔵うど", "invalid", "everywhere");
        let plan = set.write();
        assert_eq!(
            (spellings(&plan.removed), spellings(&plan.added)),
            (vec!["蔵うど"], vec!["蔵うど"])
        );
        assert_eq!(
            set.added(),
            [(one, "suggestions".into()), (other, "everywhere".into())]
        );
    }

    #[test]
    fn the_order_of_decisions_does_not_matter() {
        let tables = [["クラウ度", "九ラウ度"], ["九ラウ度", "クラウ度"]].map(|order| {
            let set = Set::new("filter-order");
            for surface in order {
                set.approve("くらうど", surface, "invalid", "everywhere");
                set.write();
            }
            set.text()
        });
        assert_eq!(tables[0], tables[1]);
    }

    #[test]
    fn what_is_right_stops_everything() {
        let set = Set::new("filter-right");
        // The database does not know that this is in the fixtures of the app.
        let name = set.root.join("Tests/Fixtures/quality-corpus.json");
        let items = Value::parse(&fs::read(name).unwrap()).unwrap();
        let item = items.items().next().unwrap();
        let (reading, surface) = (
            text(item, "reading"),
            item["accepted"].items().next().unwrap(),
        );
        let input = object! {"id": "x", "reading": reading, "category": "c", "family": "x", "unfinished": "", "split": "train", "roots": Vec::<String>::new()};
        set.store.add_inputs(set.source, &[input]).unwrap();
        set.approve(reading, surface.as_str().unwrap(), "invalid", "everywhere");
        let error = set.plan().err().unwrap().to_string();
        assert!(error.contains("approved as invalid, but"), "{error}");
        for surface in ["くらうど", "クラウド"] {
            let set = Set::new("filter-reading");
            set.approve("くらうど", surface, "invalid", "everywhere");
            let error = set.plan().err().unwrap().to_string();
            // A list or fixture of the app may know it too.
            let named = ["always has to stay", "approved as invalid, but"];
            assert!(named.iter().any(|why| error.contains(why)), "{error}");
        }
        let set = Set::new("filter-broad");
        let broad = "x\tでーた\tデータ\tcontains\tわけ\tx\teverywhere\n";
        fs::write(&set.files.table, set.text() + broad).unwrap();
        let error = set.plan().err().unwrap().to_string();
        assert!(error.contains("would take away"), "{error}");
    }

    #[test]
    fn damaged_tables_are_refused() {
        let set = Set::new("filter-damaged");
        let good = set.text();
        let review = format!("{MARK}review-{}", "0".repeat(24));
        for bad in [
            format!("{good}x\n"),
            good.clone() + &table::line(HAND[0], '\t'),
            good.replace("contains", "some"),
            good.replace("でーた", "データ"),
            format!("{good}q\tあ\t亜\tcontains\tr\t{review}\teverywhere\n"),
            format!("{good}q\tあ\t亜\texact\tr\t{MARK}x\teverywhere\n"),
            format!("{good}q\tあ\t亜\tcontains\tr\tuser-report:x\tsuggestions\n"),
            format!("{good}q\tあ\t亜\texact\tr\tuser-report:x\tsomewhere\n"),
            good.replace("わけ", "わけ\"\"\"#"),
        ] {
            fs::write(&set.files.table, &bad).unwrap();
            assert!(matches!(set.plan(), Err(Error::Refused(_))), "{bad}");
        }
    }

    #[test]
    fn both_files_or_neither() {
        let set = Set::new("filter-both");
        set.approve("くらうど", "クラウ度", "invalid", "everywhere");
        let state = || (set.text(), fs::read(&set.files.swift).unwrap());
        let (plan, before) = (set.plan().unwrap(), state());
        let full = |from: &Path, to: &Path| {
            if to == set.files.swift {
                return Err(io::Error::other("full"));
            }
            fs::rename(from, to)
        };
        assert!(write_with(&plan, &set.files, &full).is_err());
        assert_eq!(state(), before);
        assert_eq!(set.folder.names(), ["table.tsv", "x.swift"]);
        fs::write(&set.files.table, set.text() + "\n").unwrap();
        let error = write(&plan, &set.files).unwrap_err().to_string();
        assert!(error.contains("in the meantime"), "{error}");
    }

    /// What was judged for measuring makes no exclusion.
    #[test]
    fn the_labels_for_measuring_are_not_read_here() {
        let name = ["evaluation", "labels"].join("-");
        for source in [
            include_str!("filter.rs"),
            include_str!("export.rs"),
            include_str!("importers.rs"),
            include_str!("review.rs"),
        ] {
            assert!(!source.contains(&name));
        }
    }

    #[test]
    fn the_repository_is_in_order() {
        let root = paths::root().unwrap();
        let files = Files::of(&root);
        let before = fs::read_to_string(&files.table).unwrap();
        let hand = rows(&before).unwrap();
        assert!(hand.iter().filter(|row| !row[5].starts_with(MARK)).count() >= 191);
        let plan = plan(&root, &Lines::default(), None, &files.table).unwrap();
        assert_eq!(plan.table, before);
        assert_eq!(plan.swift, fs::read_to_string(&files.swift).unwrap());
    }
}
