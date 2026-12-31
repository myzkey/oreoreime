//! Decisions by people about proposals, one by one or as a table.
use crate::{
    candidate::{choice, LABELS, NEGATIVE, SCOPES},
    classify::{queue, Wanted},
    error::{refused, Error, Result},
    object, paths,
    store::{Review, Store},
    table,
    value::{Map, Value},
};
use std::{collections::HashSet, path::Path};

/// What is written in the first column of a table; nothing means: not now.
const ANSWERS: [(&str, &str); 4] = [
    ("approve", "approved"),
    ("relabel", "approved"),
    ("reject", "rejected"),
    ("abstain", "abstained"),
];
pub const COLUMNS: [&str; 16] = [
    "decision",
    "label",
    "scope",
    "reason",
    "reading",
    "surface",
    "proposed",
    "because",
    "evidence",
    "right",
    "rank",
    "inputs",
    "seen_in",
    "input_kinds",
    "proposal",
    "after",
];

fn text<'a>(row: &'a Value, name: &str) -> &'a str {
    row[name].as_str().unwrap_or_default()
}

fn words(row: &Value, name: &str, between: &str) -> String {
    let words: Vec<&str> = row[name].items().filter_map(Value::as_str).collect();
    words.join(between)
}

/// The newest decision about a candidate, or nothing.
pub fn last(store: &Store, reading: &str, surface: &str) -> Result<String> {
    let sql = "SELECT id FROM reviews WHERE key_reading=? AND key_surface=? ORDER BY sequence DESC LIMIT 1";
    let row = store.db.first(sql, &[reading.into(), surface.into()])?;
    Ok(row.map(|row| row.text("id").to_owned()).unwrap_or_default())
}

/// Proposals to decide about, with what helps to do so.
pub fn waiting(store: &Store, run: &str, wanted: &Wanted, by_reading: bool) -> Result<Vec<Value>> {
    let mut rows: Vec<Value> = queue(store, run, wanted)?
        .into_iter()
        .map(Value::from)
        .collect();
    if by_reading {
        rows.sort_by_cached_key(|row| {
            let own = |name| text(row, name).to_owned();
            let rank = row["rank"].as_int().unwrap_or(9999);
            (own("reading"), own("label"), rank, own("surface"))
        });
    }
    for row in &mut rows {
        let key: [Value; 2] = [row["reading"].clone(), row["surface"].clone()];
        let sql = "SELECT DISTINCT key_surface FROM current_records WHERE key_reading=? AND kind IN ('accepted','variant') ORDER BY source,record,item LIMIT 5";
        let right = store.db.all(sql, &key[..1])?;
        row.set(
            "right",
            right.iter().map(|r| &r["key_surface"]).collect::<Value>(),
        );
        let sql = "SELECT DISTINCT retrievals.mode||'/'||stage AS place,category FROM observations JOIN retrievals ON retrievals.id=retrieval JOIN inputs ON inputs.id=input
                                     WHERE run=? AND key_reading=? AND key_surface=?";
        let values = [run.into(), key[0].clone(), key[1].clone()];
        let places = store.db.all(sql, &values)?;
        for (name, column) in [("seen_in", "place"), ("input_kinds", "category")] {
            let mut found: Vec<&str> = places.iter().map(|place| place.text(column)).collect();
            found.sort_unstable();
            found.dedup();
            row.set(name, found);
        }
        let after = last(store, text(row, "reading"), text(row, "surface"))?;
        row.set("after", after);
    }
    Ok(rows)
}

/// What a person said about a row.
#[derive(Clone, Copy, Default)]
pub struct Answer<'a> {
    /// One of ANSWERS.
    pub decision: &'a str,
    pub label: Option<&'a str>,
    pub scope: Option<&'a str>,
    pub reason: &'a str,
}

/// Notes one answer. Refused if anything was decided since the row was read; the same
/// answer to the same row counts once.
pub fn decide(store: &Store, row: &Value, answer: &Answer, reviewer: &str) -> Result<bool> {
    let said = choice(
        answer.decision,
        "decision",
        &ANSWERS.map(|(answer, _)| answer),
    )?;
    let decision = ANSWERS
        .iter()
        .find(|(answer, _)| *answer == said)
        .map_or("", |(_, decision)| decision);
    let (reading, surface) = (text(row, "reading"), text(row, "surface"));
    let no = |why: String| refused(format!("{reading} → {surface}: {why}"));
    let sql = "SELECT * FROM proposals WHERE id=?";
    let proposal = store
        .db
        .first(sql, &[row["proposal"].clone()])?
        .filter(|known| {
            known.key() == (reading.into(), surface.into())
                && known.text("label") == text(row, "label")
        });
    let Some(proposal) = proposal else {
        return no("not as it was proposed".into());
    };
    let proposed = proposal.text("label");
    if said == "relabel" {
        if answer.label.is_none_or(|label| label == proposed) {
            return no("relabel needs another label".into());
        }
    } else if let Some(label) = answer.label.filter(|label| *label != proposed) {
        return no(format!(
            "{said} goes with the proposed label; use relabel for {label}"
        ));
    }
    if said != "approve" && answer.reason.is_empty() {
        return no(format!("{said} needs a reason"));
    }
    let label = (decision != "abstained").then(|| answer.label.unwrap_or(proposed));
    let negative = label.is_some_and(|label| NEGATIVE.contains(&label));
    if answer.scope.is_some() && (decision != "approved" || !negative) {
        return no(format!("a scope is only for {}", NEGATIVE.join(" and ")));
    }
    let reason = match answer.reason {
        "" => format!("as proposed: {}", proposal.text("reason")),
        reason => reason.into(),
    };
    let fields = object! {
        "reading": reading, "surface": surface, "decision": decision, "label": label, "scope": answer.scope,
        "reviewer": reviewer, "reason": &reason, "proposal": &proposal["id"],
    };
    let parts = [fields, text(row, "after").into()];
    let digest = parts.into_iter().collect::<Value>().digest();
    let id = format!("review-{}", &digest[..24]);
    let known = "SELECT 1 FROM reviews WHERE id=?";
    if store.db.first(known, &[(&id).into()])?.is_none() {
        if last(store, reading, surface)? != text(row, "after") {
            return no("somebody decided about it in the meantime".into());
        }
        let sql =
            "SELECT id FROM current_proposals WHERE key_reading=? AND key_surface=? AND proposer=?";
        let values = [reading.into(), surface.into(), proposal["proposer"].clone()];
        let current = store.db.first(sql, &values)?;
        if current.is_none_or(|current| current["id"] != proposal["id"]) {
            return no("there is a newer proposal".into());
        }
    }
    store.add_review(&Review {
        id: &id,
        reading,
        surface,
        decision,
        label,
        scope: answer.scope,
        proposal: Some(proposal.text("id")),
        reviewer,
        reason: &reason,
        created: None,
    })
}

/// Takes back the newest decision about a candidate; the history stays.
pub fn withdraw(store: &Store, review: &str, reviewer: &str, reason: &str) -> Result<()> {
    let sql = "SELECT * FROM reviews WHERE id=?";
    let Some(row) = store.db.first(sql, &[review.into()])? else {
        return refused(format!("review {review}: unknown"));
    };
    let (reading, surface) = row.key();
    if last(store, &reading, &surface)? != review || row.text("decision") == "withdrawn" {
        return refused(format!(
            "review {review}: not the newest decision about {reading} → {surface}"
        ));
    }
    let id = format!("withdrawal-{}", &Value::from(review).digest()[..24]);
    store.add_review(&Review {
        id: &id,
        reading: &reading,
        surface: &surface,
        decision: "withdrawn",
        label: None,
        scope: None,
        proposal: None,
        reviewer,
        reason,
        created: None,
    })?;
    Ok(())
}

pub fn history(
    store: &Store,
    reading: Option<&str>,
    surface: Option<&str>,
    limit: i64,
) -> Result<Vec<Value>> {
    let sql = "SELECT sequence,reviews.id,reviews.key_reading AS reading,reviews.key_surface AS surface,decision,reviews.label,scope,reviewer,reviews.reason,reviews.created,proposer,proposer_version
                               FROM reviews LEFT JOIN proposals ON proposals.id=proposal WHERE (? IS NULL OR reviews.key_reading=?) AND (? IS NULL OR reviews.key_surface=?)
                               ORDER BY sequence DESC LIMIT ?";
    let values = [
        reading.into(),
        reading.into(),
        surface.into(),
        surface.into(),
        limit.into(),
    ];
    let rows = store.db.all(sql, &values)?;
    Ok(rows.iter().map(crate::sqlite::Row::object).collect())
}

// A table ----------------------------------------------------------------

fn readable(evidence: &str) -> String {
    let evidence = Value::parse(evidence.as_bytes()).unwrap_or(Value::Null);
    let part = |(name, value): &(String, Value)| match value {
        Value::Text(text) => format!("{name}: {text}"),
        other => format!("{name}: {}", other.line()),
    };
    let parts: Vec<String> = evidence.pairs().map(part).collect();
    parts.join("; ")
}

pub fn write_table(root: &Path, path: &Path, rows: &[Value]) -> Result<()> {
    let place = paths::new(root, path)?;
    let mut lines = table::line(COLUMNS, '\t');
    for row in rows {
        let shown = COLUMNS.map(|name| match name {
            "proposed" => text(row, "label").to_owned(),
            "because" => text(row, "reason").to_owned(),
            "evidence" => readable(text(row, "evidence")),
            "right" => words(row, name, " / "),
            "seen_in" | "input_kinds" => words(row, name, " "),
            "rank" | "inputs" => row[name].as_int().map_or(String::new(), |n| n.to_string()),
            // For whoever fills it in.
            "decision" | "label" | "scope" | "reason" => String::new(),
            name => text(row, name).to_owned(),
        });
        lines += &table::line(shown.iter().map(String::as_str), '\t');
    }
    paths::put(&place, lines.as_bytes())
}

/// All of the filled-in rows, or none if one of them cannot be taken.
pub fn read_table(store: &Store, root: &Path, path: &Path, reviewer: &str) -> Result<Value> {
    let bytes = paths::limited(root, path, paths::MAX_FILE)?;
    let name = path.display();
    let data = std::str::from_utf8(&bytes).map_err(|_| Error::Refused("not UTF-8".into()))?;
    let rows = table::rows(data.trim_start_matches('\u{feff}'), '\t', true)
        .map_err(|e| Error::Refused(format!("{name}: not a table: {e}")))?;
    let Some((_, rows)) = rows.split_first().filter(|(head, _)| **head == COLUMNS) else {
        return refused(format!("{name}: not a table written by review --write"));
    };
    let (mut added, mut known, mut empty) = (0usize, 0usize, 0usize);
    let mut seen = HashSet::new();
    store.db.transaction(|| {
        for (cells, line) in rows.iter().zip(2..) {
            if cells.len() != COLUMNS.len() {
                return refused(format!("line {line}: {} columns", cells.len()));
            }
            let pairs = COLUMNS.iter().map(|name| (*name).to_owned()).zip(cells);
            let mut row: Value = pairs.collect::<Map>().into();
            let [decision, label, scope, reason] = [0, 1, 2, 3].map(|at| cells[at].trim());
            if decision.is_empty() {
                if cells[1..4].iter().any(|cell| !cell.is_empty()) {
                    return refused(format!("line {line}: filled in, but without a decision"));
                }
                empty += 1;
                continue;
            }
            let (reading, surface) = (&cells[4], &cells[5]);
            if !seen.insert((reading, surface)) {
                return refused(format!("line {line}: {reading} → {surface} is there twice"));
            }
            row.set("label", &cells[6]);
            let answer = Answer {
                decision,
                label: Some(label).filter(|label| !label.is_empty()),
                scope: Some(scope).filter(|scope| !scope.is_empty()),
                reason,
            };
            let new = decide(store, &row, &answer, reviewer).map_err(|error| match error {
                Error::Refused(why) => {
                    Error::Refused(format!("line {line}: {why}; nothing was taken over"))
                }
                other => other,
            })?;
            *(if new { &mut added } else { &mut known }) += 1;
        }
        Ok(())
    })?;
    Ok(object! {"added": added, "known": known, "empty": empty})
}

// One by one -------------------------------------------------------------

const KEYS: &str = "a approve  l other label  r reject  u unsure  s skip  z undo  q quit";

/// Whoever is asked. No answer means that there will be none any more.
pub trait Person {
    fn ask(&mut self, prompt: &str) -> Option<String>;
    fn tell(&mut self, message: &str);
}

/// None when there are no more answers.
fn chosen<'a>(
    person: &mut dyn Person,
    prompt: &str,
    choices: &[&'a str],
) -> Option<Option<&'a str>> {
    let named: Vec<String> = choices
        .iter()
        .zip(1..)
        .map(|(name, number)| format!("{number} {name}"))
        .collect();
    let prompt = format!("{prompt} [{}] ", named.join(", "));
    loop {
        let answer = person.ask(&prompt)?;
        let answer = answer.trim();
        if answer.is_empty() {
            return Some(None);
        }
        let by_number = answer
            .parse::<usize>()
            .ok()
            .and_then(|at| choices.get(at.checked_sub(1)?));
        if let Some(found) = by_number.or_else(|| choices.iter().find(|name| **name == answer)) {
            return Some(Some(found));
        }
    }
}

enum Next {
    Decided,
    Skipped,
    Undone,
    /// Ask about the same row again.
    Same,
    End,
}

struct Session<'a> {
    store: &'a Store,
    rows: Vec<Value>,
    reviewer: &'a str,
    /// For each negative label, instead of asking.
    scope: Option<&'a str>,
    at: usize,
    done: Vec<(usize, String)>,
}

impl Session<'_> {
    fn step(&mut self, person: &mut dyn Person) -> Result<Next> {
        let row = self.rows[self.at].clone();
        let fixed = self.scope;
        let limits = |person: &mut dyn Person, label: &str| {
            if !NEGATIVE.contains(&label) {
                return Some(None);
            }
            if fixed.is_some() {
                return Some(fixed);
            }
            chosen(person, "where? empty: not decided yet", &SCOPES)
        };
        let Some(answer) = person.ask(&format!("{KEYS} > ")) else {
            return Ok(Next::End);
        };
        let reason;
        let answer = match answer.trim() {
            "q" => return Ok(Next::End),
            "s" => return Ok(Next::Skipped),
            "z" => return self.undo(person),
            "a" => {
                let Some(scope) = limits(person, text(&row, "label")) else {
                    return Ok(Next::End);
                };
                Answer {
                    decision: "approve",
                    scope,
                    ..Answer::default()
                }
            }
            "l" => {
                let proposed = text(&row, "label");
                let others: Vec<&str> = LABELS.into_iter().filter(|l| *l != proposed).collect();
                let label = match chosen(person, "label?", &others) {
                    None => return Ok(Next::End),
                    Some(None) => return Ok(Next::Same),
                    Some(Some(label)) => label,
                };
                let Some(scope) = limits(person, label) else {
                    return Ok(Next::End);
                };
                let Some(said) = person.ask("reason? ") else {
                    return Ok(Next::End);
                };
                reason = said;
                Answer {
                    decision: "relabel",
                    label: Some(label),
                    scope,
                    reason: reason.trim(),
                }
            }
            key @ ("r" | "u") => {
                let Some(said) = person.ask("reason? ") else {
                    return Ok(Next::End);
                };
                reason = said;
                Answer {
                    decision: if key == "r" { "reject" } else { "abstain" },
                    reason: reason.trim(),
                    ..Answer::default()
                }
            }
            _ => return Ok(Next::Same),
        };
        decide(self.store, &row, &answer, self.reviewer)?;
        Ok(Next::Decided)
    }

    fn last(&self, at: usize) -> Result<String> {
        let row = &self.rows[at];
        last(self.store, text(row, "reading"), text(row, "surface"))
    }

    fn undo(&mut self, person: &mut dyn Person) -> Result<Next> {
        let Some((at, review)) = self.done.pop() else {
            person.tell("  nothing to undo");
            return Ok(Next::Same);
        };
        self.at = at;
        withdraw(self.store, &review, self.reviewer, "undone at once")?;
        let after = self.last(at)?;
        self.rows[at].set("after", after);
        Ok(Next::Undone)
    }
}

fn described(row: &Value, at: usize, all: usize) -> String {
    let or = |text: String| if text.is_empty() { "-".into() } else { text };
    let rank = row["rank"].as_int().map_or("-".into(), |n| n.to_string());
    format!(
        "\n{at}/{all}  {} → {}\n  proposed: {} ({}) {}\n  known to be right: {}\n  best rank {rank}, {} inputs ({}), {}",
        text(row, "reading"),
        text(row, "surface"),
        text(row, "label"),
        text(row, "reason"),
        readable(text(row, "evidence")),
        or(words(row, "right", " / ")),
        row["inputs"].line(),
        words(row, "input_kinds", ", "),
        words(row, "seen_in", ", "),
    )
}

pub fn one_by_one(
    store: &Store,
    rows: Vec<Value>,
    reviewer: &str,
    scope: Option<&str>,
    person: &mut dyn Person,
) -> Result<Value> {
    let (mut decided, mut skipped, mut undone) = (0usize, 0usize, 0usize);
    let mut session = Session {
        store,
        rows,
        reviewer,
        scope,
        at: 0,
        done: Vec::new(),
    };
    while let Some(row) = session.rows.get(session.at) {
        person.tell(&described(row, session.at + 1, session.rows.len()));
        match session.step(person) {
            Ok(Next::End) => break,
            Ok(Next::Same) => {}
            Ok(Next::Skipped) => {
                skipped += 1;
                session.at += 1;
            }
            Ok(Next::Undone) => {
                decided -= 1;
                undone += 1;
            }
            Ok(Next::Decided) => {
                let review = session.last(session.at)?;
                session.done.push((session.at, review));
                decided += 1;
                session.at += 1;
            }
            Err(Error::Refused(why)) => person.tell(&format!("  not taken: {why}")),
            Err(other) => return Err(other),
        }
    }
    Ok(object! {"decided": decided, "skipped": skipped, "undone": undone})
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::store::tests::{add_record, propose, show, start, with_inputs, Folder};

    pub fn prepared(publishable: bool) -> Store {
        let inputs = [
            ["i1", "でーた", "train"],
            ["i2", "さーばー", "development"],
            ["i3", "えんじん", "train"],
        ];
        let (store, source) = with_inputs("made up", publishable, &inputs);
        add_record(&store, source, "i1", ["accepted", "でーた", "データ"]);
        add_record(&store, source, "h1", ["held", "さーばー", "サー場ー"]);
        start(&store, "r");
        for (id, reading, surfaces) in [
            (
                "i1",
                "でーた",
                &[
                    ("データ", "valid"),
                    ("デー多", "invalid"),
                    ("デー田", "invalid"),
                ][..],
            ),
            (
                "i2",
                "さーばー",
                &[("サーバー", "valid"), ("サー馬ー", "invalid")],
            ),
            (
                "i3",
                "えんじん",
                &[("エンジン", "valid"), ("猿人", "low_quality")],
            ),
        ] {
            let shown: Vec<&str> = surfaces.iter().map(|(surface, _)| *surface).collect();
            show(&store, "r", id, reading, &shown);
            for (surface, label) in surfaces {
                propose(&store, [reading, surface, label], "1");
            }
        }
        store
    }

    fn all(status: &'static str) -> Wanted<'static> {
        Wanted {
            label: None,
            reason: None,
            limit: 50,
            status: Some(status),
        }
    }

    fn rows(store: &Store) -> Vec<Value> {
        waiting(store, "r", &all("pending"), false).unwrap()
    }

    fn names(rows: &[Value]) -> Vec<&str> {
        rows.iter().map(|row| text(row, "surface")).collect()
    }

    fn row(store: &Store, surface: &str) -> Value {
        let rows = rows(store);
        rows.iter()
            .find(|row| text(row, "surface") == surface)
            .unwrap()
            .clone()
    }

    pub fn answer<'a>(
        decision: &'a str,
        label: &'a str,
        scope: &'a str,
        reason: &'a str,
    ) -> Answer<'a> {
        Answer {
            decision,
            label: Some(label).filter(|text| !text.is_empty()),
            scope: Some(scope).filter(|text| !text.is_empty()),
            reason,
        }
    }

    pub fn say(store: &Store, surface: &str, answer: Answer) -> Result<bool> {
        decide(store, &row(store, surface), &answer, "tester")
    }

    fn approved(store: &Store, reading: &str, surface: &str) -> Option<String> {
        let found = store.approved(&(reading.into(), surface.into())).unwrap();
        found.map(|(label, _)| label)
    }

    fn reviews(store: &Store) -> i64 {
        store.counts().unwrap()["reviews"].as_int().unwrap()
    }

    #[test]
    fn what_is_shown() {
        let store = prepared(true);
        let one = row(&store, "デー多");
        assert_eq!(words(&one, "right", " "), "データ");
        assert_eq!(
            (one["rank"].as_int(), one["inputs"].as_int()),
            (Some(2), Some(1))
        );
        assert_eq!(words(&one, "seen_in", " "), "conversion/presented");
        assert_eq!(
            (
                words(&one, "input_kinds", " ").as_str(),
                text(&one, "after")
            ),
            ("loanword", "")
        );
        assert_eq!(names(&rows(&store))[..3], ["猿人", "サー馬ー", "デー多"]);
        let wanted = Wanted {
            label: Some("invalid"),
            ..all("pending")
        };
        let sorted = waiting(&store, "r", &wanted, true).unwrap();
        assert_eq!(names(&sorted), ["サー馬ー", "デー多", "デー田"]);
    }

    #[test]
    fn each_answer() {
        let store = prepared(true);
        say(&store, "デー多", answer("approve", "", "everywhere", "")).unwrap();
        say(
            &store,
            "サー馬ー",
            answer("relabel", "low_quality", "ranking", "rare"),
        )
        .unwrap();
        say(&store, "猿人", answer("reject", "", "", "a real word")).unwrap();
        say(&store, "エンジン", answer("abstain", "", "", "not sure")).unwrap();
        assert_eq!(
            approved(&store, "でーた", "デー多").as_deref(),
            Some("invalid")
        );
        assert_eq!(
            approved(&store, "さーばー", "サー馬ー").as_deref(),
            Some("low_quality")
        );
        assert_eq!(approved(&store, "えんじん", "猿人"), None);
        assert_eq!(approved(&store, "えんじん", "エンジン"), None);
        for (status, left) in [("rejected", "猿人"), ("abstained", "エンジン")] {
            assert_eq!(
                names(&waiting(&store, "r", &all(status), false).unwrap()),
                [left]
            );
        }
        let pending = rows(&store);
        let mut left = names(&pending);
        left.sort_unstable();
        assert_eq!(left, ["サーバー", "データ", "デー田"]);
    }

    #[test]
    fn what_is_refused() {
        let store = prepared(true);
        for (surface, answer) in [
            ("デー多", answer("relabel", "", "", "x")),
            ("デー多", answer("relabel", "invalid", "", "x")),
            ("デー多", answer("relabel", "valid", "", "")),
            ("デー多", answer("reject", "", "", "")),
            ("デー多", answer("approve", "valid", "", "")),
            ("デー多", answer("approve", "", "all", "")),
            ("エンジン", answer("approve", "", "everywhere", "")),
            ("デー多", answer("maybe", "", "", "")),
            // The repository accepts it.
            ("データ", answer("relabel", "invalid", "", "x")),
        ] {
            assert!(
                matches!(say(&store, surface, answer), Err(Error::Refused(_))),
                "{surface}"
            );
        }
        assert_eq!(reviews(&store), 0);
    }

    #[test]
    fn the_same_answer_counts_once_and_another_is_a_conflict() {
        let store = prepared(true);
        let (one, yes) = (
            row(&store, "デー多"),
            answer("approve", "", "everywhere", ""),
        );
        assert!(decide(&store, &one, &yes, "tester").unwrap());
        assert!(!decide(&store, &one, &yes, "tester").unwrap());
        let no = decide(&store, &one, &answer("reject", "", "", "no"), "other").unwrap_err();
        assert!(no.to_string().contains("in the meantime"));
        let old = row(&store, "デー田");
        propose(&store, ["でーた", "デー田", "low_quality"], "2");
        let no = decide(&store, &old, &yes, "tester").unwrap_err();
        assert!(no.to_string().contains("newer proposal"));
        // Taken back, and an old table does not bring it back.
        let id = last(&store, "でーた", "デー多").unwrap();
        withdraw(&store, &id, "tester", "too quick").unwrap();
        assert!(!decide(&store, &one, &yes, "tester").unwrap());
        assert_eq!(approved(&store, "でーた", "デー多"), None);
        say(&store, "デー多", yes).unwrap();
        let rows = history(&store, Some("でーた"), Some("デー多"), 50).unwrap();
        let decisions: Vec<&str> = rows.iter().map(|row| text(row, "decision")).collect();
        assert_eq!(decisions, ["approved", "withdrawn", "approved"]);
        let no = withdraw(&store, &id, "tester", "again").unwrap_err();
        assert!(no.to_string().contains("not the newest"));
    }

    #[test]
    fn a_rejected_label_stays_rejected_in_a_new_version() {
        let store = prepared(true);
        say(&store, "デー多", answer("reject", "", "", "a brand")).unwrap();
        propose(&store, ["でーた", "デー多", "invalid"], "2");
        assert!(!names(&rows(&store)).contains(&"デー多"));
        propose(&store, ["でーた", "デー多", "low_quality"], "3");
        assert!(names(&rows(&store)).contains(&"デー多"));
    }

    // Tables --------------------------------------------------------------

    /// Changes cells of the rows for these spellings.
    type Cells<'a> = &'a [(&'a str, &'a [(&'a str, &'a str)])];

    fn table(store: &Store, folder: &Folder, cells: Cells) -> std::path::PathBuf {
        let (root, path) = (paths::root().unwrap(), folder.0.join("r.tsv"));
        let _ = std::fs::remove_file(&path);
        write_table(&root, &path, &rows(store)).unwrap();
        let mut rows = table::rows(&std::fs::read_to_string(&path).unwrap(), '\t', true).unwrap();
        let at = |name: &str| COLUMNS.iter().position(|column| *column == name).unwrap();
        for row in &mut rows {
            let surface = row[at("surface")].clone();
            for (_, cells) in cells.iter().filter(|(name, _)| *name == surface) {
                for (name, text) in *cells {
                    row[at(name)] = (*text).into();
                }
            }
        }
        let line = |row: &Vec<String>| table::line(row.iter().map(String::as_str), '\t');
        let lines: String = rows.iter().map(line).collect();
        std::fs::write(&path, format!("\u{feff}{lines}")).unwrap();
        path
    }

    #[test]
    fn a_table_there_and_back() {
        let (store, folder) = (prepared(true), Folder::new("table"));
        let root = paths::root().unwrap();
        let path = table(
            &store,
            &folder,
            &[
                (
                    "デー多",
                    &[("decision", "approve"), ("scope", "everywhere")],
                ),
                ("猿人", &[("decision", "reject"), ("reason", "a real word")]),
            ],
        );
        for (added, known) in [(2usize, 0usize), (0, 2)] {
            let found = read_table(&store, &root, &path, "tester").unwrap();
            assert_eq!(
                found,
                object! {"added": added, "known": known, "empty": 5usize}
            );
        }
        assert_eq!(
            approved(&store, "でーた", "デー多").as_deref(),
            Some("invalid")
        );
    }

    #[test]
    fn all_of_a_table_or_nothing() {
        let (store, folder) = (prepared(true), Folder::new("table-wrong"));
        let root = paths::root().unwrap();
        let good: &[_] = &[("decision", "approve")];
        for wrong in [
            &[("decision", "yes")][..],
            &[("decision", "reject")],
            &[("label", "valid")],
            &[("decision", "approve"), ("scope", "all")],
            &[("decision", "approve"), ("surface", "別")],
            &[("decision", "approve"), ("proposed", "valid")],
            &[("decision", "approve"), ("proposal", "x")],
            &[
                ("decision", "approve"),
                ("surface", "サー馬ー"),
                ("reading", "さーばー"),
            ],
        ] {
            let path = table(&store, &folder, &[("サー馬ー", good), ("デー田", wrong)]);
            let error = read_table(&store, &root, &path, "tester").unwrap_err();
            assert!(error.to_string().contains("line "), "{wrong:?}: {error}");
            assert_eq!(reviews(&store), 0);
        }
        let path = folder.0.join("other.tsv");
        std::fs::write(&path, "a\tb\n").unwrap();
        assert!(read_table(&store, &root, &path, "tester").is_err());
    }

    // One by one ----------------------------------------------------------

    struct Told(std::vec::IntoIter<&'static str>, String);

    impl Person for Told {
        fn ask(&mut self, _: &str) -> Option<String> {
            self.0.next().map(str::to_owned)
        }

        fn tell(&mut self, message: &str) {
            self.1 += message;
        }
    }

    fn session(store: &Store, scope: Option<&str>, answers: Vec<&'static str>) -> (Value, String) {
        let mut person = Told(answers.into_iter(), String::new());
        let counts = one_by_one(store, rows(store), "tester", scope, &mut person).unwrap();
        (counts, person.1)
    }

    #[test]
    fn a_session() {
        let store = prepared(true);
        // 猿人 (skipped), サー馬ー, デー多, デー田 …
        let answers = vec![
            "s",
            "a",
            "1",
            "?",
            "l",
            "low_quality",
            "",
            "odd",
            "r",
            "",
            "r",
            "fine",
            "q",
        ];
        let (counts, said) = session(&store, None, answers);
        assert_eq!(
            counts,
            object! {"decided": 3usize, "skipped": 1usize, "undone": 0usize}
        );
        assert!(said.contains("needs a reason"));
        let scope = |reading: &str, surface: &str| {
            store
                .approved(&(reading.into(), surface.into()))
                .unwrap()
                .unwrap()
        };
        assert_eq!(
            scope("さーばー", "サー馬ー"),
            ("invalid".into(), Some("everywhere".into()))
        );
        assert_eq!(scope("でーた", "デー多"), ("low_quality".into(), None));
        assert_eq!(reviews(&store), 3);
    }

    #[test]
    fn undo() {
        let store = prepared(true);
        let (counts, _) = session(&store, Some("suggestions"), vec!["a", "z", "z", "a"]);
        assert_eq!(
            counts,
            object! {"decided": 1usize, "skipped": 0usize, "undone": 1usize}
        );
        assert_eq!(reviews(&store), 3);
        assert_eq!(
            approved(&store, "えんじん", "猿人").as_deref(),
            Some("low_quality")
        );
    }
}
