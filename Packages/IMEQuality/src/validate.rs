//! Looks for what is wrong, and changes nothing.
use crate::{
    candidate::{self, checked, NEGATIVE},
    error::Result,
    sqlite::Row,
    store::Store,
    value::Value,
};
use std::collections::HashMap;

#[derive(Debug)]
pub struct Problem {
    /// Or a warning.
    pub error: bool,
    pub code: &'static str,
    pub message: String,
}

impl Problem {
    pub fn severity(&self) -> &'static str {
        if self.error {
            "error"
        } else {
            "warning"
        }
    }
}

struct Found<'a> {
    store: &'a Store,
    problems: Vec<Problem>,
}

pub fn problems(store: &Store) -> Result<Vec<Problem>> {
    let mut found = Found {
        store,
        problems: Vec::new(),
    };
    let damage = store.db.all("PRAGMA integrity_check", &[])?;
    let first = damage.first().and_then(|row| row.cells[0].as_str());
    if damage.len() != 1 || first != Some("ok") {
        found.error("damaged", first.unwrap_or_default());
        return Ok(found.problems);
    }
    if schema(&Store::in_memory()?)? != schema(store)? {
        found.error("schema", "the tables are not those of this version");
        return Ok(found.problems);
    }
    for row in store.db.all("PRAGMA foreign_key_check", &[])? {
        let number = row["rowid"]
            .as_int()
            .map_or("None".into(), |n| n.to_string());
        found.error(
            "reference",
            format!(
                "{}, row {number}: refers to something in {} that is not there",
                row.text("table"),
                row.text("parent")
            ),
        );
    }
    found.texts()?;
    found.manifests()?;
    found.runs()?;
    found.collected()?;
    found.records()?;
    found.labels()?;
    Ok(found.problems)
}

fn schema(store: &Store) -> Result<Vec<Vec<Value>>> {
    let sql = "SELECT type,name,tbl_name,sql FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type,name";
    let rows = store.db.all(sql, &[])?;
    Ok(rows.into_iter().map(|row| row.cells).collect())
}

const FIELDS: [(&str, &str); 5] = [
    ("sources", "name,license,origin"),
    ("inputs", "id,reading,category,family,typed_keys"),
    ("runs", "id"),
    ("proposals", "key_reading,key_surface,reason,origins"),
    (
        "reviews",
        "id,scope,key_reading,key_surface,reviewer,reason",
    ),
];

fn key_of(row: &Row) -> (String, String) {
    (
        row.text("key_reading").into(),
        row.text("key_surface").into(),
    )
}

impl Found<'_> {
    fn error(&mut self, code: &'static str, message: impl Into<String>) {
        self.add(true, code, message);
    }

    fn add(&mut self, error: bool, code: &'static str, message: impl Into<String>) {
        self.problems.push(Problem {
            error,
            code,
            message: message.into(),
        });
    }

    fn each(&mut self, sql: &str, mut each: impl FnMut(&mut Self, Row)) -> Result<()> {
        let store = self.store;
        store.db.each(sql, &[], |row| {
            each(self, row);
            Ok(())
        })
    }

    fn texts(&mut self) -> Result<()> {
        for (table, names) in FIELDS {
            let sql = format!("SELECT rowid AS number,{names} FROM {table}");
            self.each(&sql, |found, row| {
                for name in names.split(',') {
                    let wrong = row[name]
                        .as_str()
                        .and_then(|text| checked(text, name).err());
                    if let Some(error) = wrong {
                        let number = row.int("number");
                        found.error("text", format!("{table}, row {number}: {error}"));
                    }
                }
            })?;
        }
        for table in ["source_records", "observations"] {
            let sql = format!(
                "SELECT rowid AS number,reading,surface,key_reading,key_surface FROM {table}"
            );
            self.each(&sql, |found, row| {
                let place = format!("{table}, row {}", row.int("number"));
                match candidate::key(row.text("reading"), row.text("surface")) {
                    Ok(key) if key == key_of(&row) => {}
                    Ok(_) => found.error(
                        "key",
                        format!("{place}: the key does not belong to the text"),
                    ),
                    Err(error) => found.error("text", format!("{place}: {error}")),
                }
            })?;
        }
        for table in ["proposals", "reviews"] {
            let sql = format!("SELECT rowid AS number,key_reading,key_surface FROM {table}");
            self.each(&sql, |found, row| {
                let key = key_of(&row);
                // What is no text at all was reported above.
                if candidate::key(&key.0, &key.1).is_ok_and(|normal| normal != key) {
                    let number = row.int("number");
                    found.error(
                        "key",
                        format!("{table}, row {number}: not a normalized key"),
                    );
                }
            })?;
        }
        Ok(())
    }

    fn manifests(&mut self) -> Result<()> {
        self.each("SELECT hash,kind,content FROM manifests", |found, row| {
            let text = row.text("content");
            let intact = Value::parse(text.as_bytes()).is_ok_and(|content| {
                let same = content.canonical() == text;
                let whole = [Value::from(row.text("kind")), content];
                same && whole.into_iter().collect::<Value>().digest() == row.text("hash")
            });
            if !intact {
                let name: String = row.text("hash").chars().take(12).collect();
                found.error("manifest", format!("manifest {name}: was changed"));
            }
        })
    }

    fn runs(&mut self) -> Result<()> {
        let sql = "SELECT retrievals.id,run,input,stage,returned,count(rank) AS found,coalesce(max(rank),0) AS last,count(DISTINCT key_reading||char(0)||key_surface) AS different
                   FROM retrievals LEFT JOIN observations ON retrieval=retrievals.id GROUP BY retrievals.id";
        self.each(sql, |found, row| {
            let place = ["run", "input", "stage"].map(|name| row.text(name)).join(", ");
            let [returned, stored, last, different] =
                ["returned", "found", "last", "different"].map(|name| row.int(name));
            if stored != returned || last != returned {
                found.error("ranks", format!("{place}: {returned} candidates were returned, {stored} are stored, up to rank {last}"));
            } else if different != stored {
                let again = stored - different;
                found.add(false, "repeated", format!("{place}: {again} candidates appear again further down"));
            }
        })
    }

    fn collected(&mut self) -> Result<()> {
        // Otherwise nobody could say whether it is held out.
        let sql =
            "SELECT DISTINCT input,key_reading FROM observations JOIN retrievals ON id=retrieval
                   WHERE (input,key_reading) NOT IN (SELECT input,key_reading FROM input_readings)";
        self.each(sql, |found, row| {
            let (input, reading) = (row.text("input"), row.text("key_reading"));
            found.error(
                "reading",
                format!("{input}: brought up {reading}, which is not its reading"),
            );
        })?;
        let sql = "SELECT runs.id,json_extract(content,'$.inputs') AS wanted,(SELECT count(*) FROM collected WHERE run=runs.id) AS found
                   FROM runs JOIN manifests ON hash=manifest WHERE status='finished' AND manifests.kind='run'";
        self.each(sql, |found, row| {
            if row["wanted"] != row["found"] {
                let wanted = row["wanted"]
                    .as_int()
                    .map_or("None".into(), |n| n.to_string());
                let (id, there) = (row.text("id"), row.int("found"));
                found.error(
                    "incomplete",
                    format!("{id}: finished with {there} of {wanted} inputs"),
                );
            }
        })?;
        let sql = "SELECT run,input FROM retrievals WHERE run IN (SELECT run FROM collected) GROUP BY run,input
                   HAVING NOT EXISTS (SELECT 1 FROM collected WHERE collected.run=retrievals.run AND collected.input=retrievals.input)";
        self.each(sql, |found, row| {
            let place = format!("{}, {}", row.text("run"), row.text("input"));
            found.error(
                "incomplete",
                format!("{place}: seen, but not noted as collected"),
            );
        })
    }

    fn records(&mut self) -> Result<()> {
        let records = self.store.db.all("SELECT * FROM current_records", &[])?;
        let (rules, others): (Vec<_>, Vec<_>) = records
            .iter()
            .partition(|row| row.text("kind") == "excluded");
        let mut seen: HashMap<(String, String), &str> = HashMap::new();
        for row in &rules {
            let record = row.text("record");
            if let Some(first) = seen.get(&key_of(row)) {
                self.error(
                    "duplicate",
                    format!("{record}: excludes the same as {first}"),
                );
            }
            seen.entry(key_of(row)).or_insert(record);
        }
        let broad = rules.iter().filter(|row| row.text("match") == "contains");
        let broad: Vec<_> = broad.map(|row| (key_of(row), row.text("record"))).collect();
        for row in &others {
            let key = key_of(row);
            let by =
                |(rule, _): &&(candidate::Key, &str)| candidate::excluded(rule, &key.0, &key.1);
            let blocking = seen.get(&key).copied();
            if let Some(rule) =
                blocking.or_else(|| broad.iter().find(by).map(|(_, record)| *record))
            {
                let (record, kind) = (row.text("record"), row.text("kind"));
                self.error(
                    "conflict",
                    format!(
                        "{record}: {} → {} is {kind}, but excluded by {rule}",
                        key.0, key.1
                    ),
                );
            }
        }
        let (held, taken): (Vec<_>, Vec<_>) = others
            .iter()
            .copied()
            .partition(|row| row.text("kind") == "held");
        let taken: HashMap<_, _> = taken
            .iter()
            .map(|row| (key_of(row), row.text("record")))
            .collect();
        for row in held {
            if let Some(other) = taken.get(&key_of(row)) {
                let record = row.text("record");
                self.add(
                    false,
                    "held",
                    format!("{record}: set aside, but accepted by {other}"),
                );
            }
        }
        Ok(())
    }

    fn labels(&mut self) -> Result<()> {
        let sql = "SELECT reviews.id FROM reviews JOIN proposals ON proposals.id=proposal WHERE (reviews.key_reading,reviews.key_surface)<>(proposals.key_reading,proposals.key_surface)";
        self.each(sql, |found, row| {
            let id = row.text("id");
            found.error(
                "proposal",
                format!("review {id}: about another candidate than its proposal"),
            );
        })?;
        let negative = NEGATIVE.map(|label| format!("'{label}'")).join(",");
        let sql = format!("SELECT label,current_records.* FROM approved_labels JOIN current_records USING(key_reading,key_surface)
                           WHERE label IN ({negative}) AND kind<>'excluded' OR label IN ('valid','valid_variant') AND kind='excluded'");
        self.each(&sql, |found, row| {
            let (key, kind) = (key_of(&row), row.text("kind"));
            let (label, record) = (row.text("label"), row.text("record"));
            let message = format!(
                "{} → {}: approved as {label}, but {kind} in {record}",
                key.0, key.1
            );
            found.add(kind != "held", "label", message);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::{prints, with_input};

    fn codes(store: &Store) -> Vec<&'static str> {
        problems(store).unwrap().iter().map(|p| p.code).collect()
    }

    /// Every kind of damage is found, as the tests of the Python tool have it.
    #[test]
    fn damage_is_found() {
        let store = with_input("1");
        store.db.script("PRAGMA foreign_keys=OFF").unwrap();
        let manifest = store
            .add_manifest("run", &crate::object! {"inputs": 1usize})
            .unwrap();
        store.start_run("run", &prints(), None, &manifest).unwrap();
        let seen = crate::object! {"observations": vec![crate::object! {"stage": "ranked", "mode": "diagnostic", "limit": 9usize,
        "candidates": vec![crate::object! {"reading": "あ", "surface": "亜", "origin": "search"}]}], "reading": "あ", "unfinished": ""};
        assert!(store.add_answer("run", "1", &seen, None).unwrap());
        store.finish_run("run", "finished").unwrap();
        assert!(codes(&store).is_empty(), "{:?}", problems(&store).unwrap());
        for (damage, code) in [
            ("UPDATE observations SET key_surface='x'", "key"),
            ("UPDATE observations SET surface='a'||char(10)", "text"),
            ("UPDATE observations SET rank=2", "ranks"),
            (
                "UPDATE observations SET reading='い',key_reading='い'",
                "reading",
            ),
            ("DELETE FROM collected", "incomplete"),
            ("UPDATE manifests SET content='{\"inputs\":2}'", "manifest"),
            ("UPDATE inputs SET family='a'||char(9)", "text"),
            ("DELETE FROM inputs", "reference"),
            ("CREATE TABLE more(a)", "schema"),
        ] {
            store.db.script("SAVEPOINT s").unwrap();
            store.db.script(damage).unwrap();
            let found = codes(&store);
            assert!(found.contains(&code), "{damage}: {found:?}");
            store.db.script("ROLLBACK TO s; RELEASE s").unwrap();
        }
        assert!(codes(&store).is_empty());
    }

    #[test]
    fn contradictions_between_records_and_labels_are_found() {
        let store = with_input("1");
        let row = |record: &str, kind: &str, surface: &str, matches: &str| {
            let sql = format!("INSERT INTO source_records VALUES(1,'{record}',0,'{kind}','c','あい','{surface}','あい','{surface}',{matches},'')");
            store.db.script(&sql).unwrap();
        };
        row("a", "accepted", "愛", "NULL");
        row("h", "held", "愛", "NULL");
        row("v", "variant", "藍色", "NULL");
        assert_eq!(codes(&store), ["held"]);
        row("x", "excluded", "愛", "'exact'");
        row("y", "excluded", "愛", "'exact'");
        row("z", "excluded", "藍", "'contains'");
        assert_eq!(
            codes(&store),
            ["duplicate", "conflict", "conflict", "conflict", "held"]
        );
        let review = |id: &str, surface: &str, label: &str| {
            store.db.script(&format!("INSERT INTO reviews(id,key_reading,key_surface,decision,label,reviewer,reason,created) VALUES('{id}','あい','{surface}','approved','{label}','r','r','t')")).unwrap();
        };
        review("1", "愛", "invalid");
        review("2", "藍", "valid");
        let labels = problems(&store).unwrap();
        let labels: Vec<_> = labels.iter().filter(|p| p.code == "label").collect();
        assert_eq!(labels.iter().filter(|p| p.error).count(), 2);
        assert_eq!(labels.len(), 3);
    }
}
