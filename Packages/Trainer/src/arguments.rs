//! `--name value` pairs. A name that a command does not know is an error.
use crate::Result;
use std::path::PathBuf;

pub struct Arguments(Vec<(String, String)>);

impl Arguments {
    pub fn parse(words: &[String], known: &[&str]) -> Result<Self> {
        let mut given: Vec<(String, String)> = Vec::new();
        for pair in words.chunks(2) {
            let name = pair[0].strip_prefix("--").filter(|n| known.contains(n));
            let name = name.ok_or(format!("{}: not known here", pair[0]))?;
            let value = pair.get(1).ok_or(format!("--{name} needs a value"))?;
            if given.iter().any(|(other, _)| other == name) {
                return Err(format!("--{name} is given twice"));
            }
            given.push((name.to_owned(), value.clone()));
        }
        Ok(Self(given))
    }
    pub fn get(&self, name: &str) -> Option<&str> {
        let found = self.0.iter().find(|(other, _)| other == name);
        found.map(|(_, value)| value.as_str())
    }
    pub fn need(&self, name: &str) -> Result<&str> {
        self.get(name).ok_or(format!("--{name} is needed"))
    }
    pub fn path(&self, name: &str) -> Result<PathBuf> {
        self.need(name).map(PathBuf::from)
    }
    pub fn number<T: std::str::FromStr>(&self, name: &str, otherwise: T) -> Result<T> {
        self.get(name).map_or(Ok(otherwise), |value| {
            value.parse().map_err(|_| format!("--{name}: not a number"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_misspelled_name_is_not_passed_over() {
        let words = |list: &[&str]| list.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let known = ["seed", "labels"];
        let given = Arguments::parse(&words(&["--seed", "7"]), &known).unwrap();
        assert_eq!(given.number("seed", 0), Ok(7));
        assert_eq!(given.number("labels", 3), Ok(3));
        assert!(given.need("labels").is_err());
        for wrong in [
            &["--sed", "7"][..],
            &["--seed"],
            &["seed", "7"],
            &["--seed", "7", "--seed", "8"],
        ] {
            assert!(
                Arguments::parse(&words(wrong), &known).is_err(),
                "{wrong:?}"
            );
        }
    }
}
