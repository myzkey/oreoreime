//! Which set was used when, for what and at which commit. A Release Holdout decides
//! once; after that it is only good for development, and only when somebody says so.
//! `ab` notes here what it opens.
use crate::{
    error::{refused, Result},
    json, paths, today,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

pub const LEDGER: &str = "Data/quality/dataset-uses.json";

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Set {
    pub name: String,
    /// development, release, external, reserve or regression.
    pub role: String,
    pub inputs: usize,
    pub made: String,
    /// When and why it became a set for development.
    pub moved: Option<Moved>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Moved {
    pub date: String,
    pub reason: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Use {
    pub sha256: String,
    pub date: String,
    pub commit: String,
    pub purpose: String,
    pub by: String,
    /// started: opened, and nothing was reported yet. finished: the result is known.
    pub status: String,
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Ledger {
    pub version: u32,
    pub about: String,
    pub sets: BTreeMap<String, Set>,
    pub uses: Vec<Use>,
}

impl Ledger {
    pub fn read(root: &Path) -> Result<Self> {
        let found: Self = json::read(&root.join(LEDGER))?;
        let known = |status: &str| matches!(status, "started" | "finished");
        if found.version != 1
            || found
                .uses
                .iter()
                .any(|one| !known(&one.status) || !found.sets.contains_key(&one.sha256))
        {
            return refused(format!(
                "{LEDGER}: of another version, or a use of a set it does not have"
            ));
        }
        Ok(found)
    }

    pub fn write(&self, root: &Path) -> Result<()> {
        paths::write(
            root,
            &root.join(LEDGER),
            json::pretty(self)?.as_bytes(),
            &[LEDGER],
        )
    }

    fn set(&self, sha256: &str) -> Result<&Set> {
        self.sets
            .get(sha256)
            .map_or_else(|| refused("the ledger does not know this set"), Ok)
    }

    pub fn finished(&self, sha256: &str) -> bool {
        self.uses
            .iter()
            .any(|one| one.sha256 == sha256 && one.status == "finished")
    }

    /// Forgets a set that was made again before anybody used it.
    pub fn replace_unused(&mut self, name: &str) {
        let uses = &self.uses;
        self.sets
            .retain(|hash, set| set.name != name || uses.iter().any(|one| one.sha256 == *hash));
    }

    pub fn add(&mut self, sha256: String, set: Set) -> Result<()> {
        match self.sets.get(&sha256) {
            Some(known) if known.role == set.role || known.moved.is_some() => Ok(()),
            Some(known) => refused(format!("{} is in the ledger as {}", known.name, known.role)),
            None => {
                self.sets.insert(sha256, set);
                Ok(())
            }
        }
    }

    /// Notes that a set is about to be opened, or refuses. A run that stopped before
    /// it reported anything may be done again, but only for the same at the same commit.
    pub fn open(&mut self, sha256: &str, commit: &str, purpose: &str, by: &str) -> Result<()> {
        let set = self.set(sha256)?;
        if set.role == "reserve" {
            return refused(format!("{}: kept for a later release", set.name));
        }
        if set.role == "release" {
            let other = |one: &&Use| {
                one.sha256 == sha256
                    && (one.status == "finished" || one.commit != commit || one.purpose != purpose)
            };
            if let Some(before) = self.uses.iter().find(other) {
                return refused(format!(
                    "{}: spent on {} for: {}",
                    set.name, before.date, before.purpose
                ));
            }
        }
        if purpose.trim().is_empty() {
            return refused("say what the set is used for");
        }
        // Another run for the same, at the same commit, is the same use.
        let same = |one: &Use| {
            one.sha256 == sha256
                && one.status == "started"
                && one.commit == commit
                && one.purpose == purpose
        };
        if self.uses.iter().any(same) {
            return Ok(());
        }
        self.uses.push(Use {
            sha256: sha256.into(),
            date: today::date(),
            commit: commit.into(),
            purpose: purpose.into(),
            by: by.into(),
            status: "started".into(),
        });
        Ok(())
    }

    pub fn finish(&mut self, sha256: &str) -> Result<()> {
        let open = self
            .uses
            .iter_mut()
            .rev()
            .find(|one| one.sha256 == sha256 && one.status == "started");
        match open {
            Some(one) => {
                one.status = "finished".into();
                Ok(())
            }
            None => refused("no use of this set was started"),
        }
    }

    /// A spent set becomes one for development. One that is not spent stays: it would be
    /// lost for a decision.
    pub fn move_to_development(&mut self, sha256: &str, reason: &str) -> Result<()> {
        let name = self.set(sha256)?.name.clone();
        if !self.finished(sha256) {
            return refused(format!(
                "{name}: it was not used yet, and would be lost for a decision"
            ));
        }
        if reason.trim().is_empty() {
            return refused("say why");
        }
        let Some(set) = self
            .sets
            .get_mut(sha256)
            .filter(|set| set.role != "development")
        else {
            return refused(format!("{name}: is for development already"));
        };
        set.role = "development".into();
        set.moved = Some(Moved {
            date: today::date(),
            reason: reason.into(),
        });
        Ok(())
    }

    pub fn describe(&self) -> String {
        let mut lines = Vec::new();
        for (sha256, set) in &self.sets {
            let state = match (&set.moved, self.finished(sha256)) {
                (Some(moved), _) => {
                    format!("moved to development on {}: {}", moved.date, moved.reason)
                }
                (None, true) => "used".into(),
                (None, false) => "not used".into(),
            };
            lines.push(format!(
                "{:12} {:28} {:6} inputs  {}  {state}",
                set.role,
                set.name,
                set.inputs,
                &sha256[..12]
            ));
            for one in self.uses.iter().filter(|one| one.sha256 == *sha256) {
                let commit: String = one.commit.chars().take(12).collect();
                lines.push(format!(
                    "  {} {:8} {commit} {} ({})",
                    one.date, one.status, one.purpose, one.by
                ));
            }
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ledger(role: &str) -> Ledger {
        let set = Set {
            name: "x".into(),
            role: role.into(),
            inputs: 1,
            made: "2026-12-31".into(),
            moved: None,
        };
        Ledger {
            version: 1,
            about: String::new(),
            sets: BTreeMap::from([("a".into(), set)]),
            uses: vec![],
        }
    }

    #[test]
    fn a_release_holdout_decides_once() {
        let mut found = ledger("release");
        assert!(found.move_to_development("a", "too early").is_err());
        found.open("a", "c1", "decide", "test").unwrap();
        // It stopped: again at the same commit, but not with another program.
        assert!(found.open("a", "c2", "decide", "test").is_err());
        found.open("a", "c1", "decide", "test").unwrap();
        // Measured again for the same, it is one use.
        assert_eq!(found.uses.len(), 1);
        found.finish("a").unwrap();
        assert!(found.open("a", "c1", "decide", "test").is_err());
        found.move_to_development("a", "spent").unwrap();
        assert!(found.move_to_development("a", "again").is_err());
        found.open("a", "c3", "tune", "test").unwrap();
    }

    #[test]
    fn a_set_that_was_used_is_not_forgotten() {
        let mut found = ledger("release");
        found.open("a", "c", "decide", "test").unwrap();
        found.replace_unused("x");
        assert_eq!(found.sets.len(), 1);
        let mut unused = ledger("release");
        unused.replace_unused("y");
        assert_eq!(unused.sets.len(), 1);
        unused.replace_unused("x");
        assert!(unused.sets.is_empty());
    }

    #[test]
    fn a_reserve_and_an_unknown_set_stay_closed() {
        assert!(ledger("reserve").open("a", "c", "look", "test").is_err());
        assert!(ledger("release").open("b", "c", "look", "test").is_err());
        assert!(ledger("external").open("a", "c", " ", "test").is_err());
    }

    #[test]
    fn the_ledger_of_the_repository_is_written_as_the_tools_write_it() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let found = Ledger::read(&root).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join(LEDGER)).unwrap(),
            json::pretty(&found).unwrap()
        );
    }
}
