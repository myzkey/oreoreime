//! `--name value` pairs. A name that a command does not know is an error.
use crate::error::{Error, Result};
use std::path::PathBuf;

pub struct Arguments {
    given: Vec<(String, String)>,
}

impl Arguments {
    pub fn parse(words: &[String], known: &[&str]) -> Result<Self> {
        let mut given = Vec::new();
        for pair in words.chunks(2) {
            let name = pair[0]
                .strip_prefix("--")
                .filter(|name| known.contains(name));
            let name = name.ok_or_else(|| Error::Usage(format!("{}: not known here", pair[0])))?;
            let value = pair
                .get(1)
                .ok_or_else(|| Error::Usage(format!("--{name} needs a value")))?;
            if given.iter().any(|(other, _)| other == name) {
                return Err(Error::Usage(format!("--{name} is given twice")));
            }
            given.push((name.to_owned(), value.clone()));
        }
        Ok(Self { given })
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        let found = self.given.iter().find(|(other, _)| other == name);
        found.map(|(_, value)| value.as_str())
    }

    pub fn need(&self, name: &str) -> Result<&str> {
        self.get(name)
            .ok_or_else(|| Error::Usage(format!("--{name} is needed")))
    }

    pub fn path(&self, name: &str) -> Option<PathBuf> {
        self.get(name).map(PathBuf::from)
    }

    pub fn number(&self, name: &str, otherwise: usize) -> Result<usize> {
        self.get(name).map_or(Ok(otherwise), |value| {
            value
                .parse()
                .map_err(|_| Error::Usage(format!("--{name}: not a whole number")))
        })
    }
}
