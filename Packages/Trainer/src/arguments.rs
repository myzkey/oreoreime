//! `--name value` pairs. A name that a command does not know is an error. They are read
//! as the quality tools read them; what is wrong is told as a message.
use crate::Result;
use oreoreime_quality::arguments;
use std::path::PathBuf;

pub struct Arguments(arguments::Arguments);

impl Arguments {
    pub fn parse(words: &[String], known: &[&str]) -> Result<Self> {
        let given = arguments::Arguments::parse(words, known).map_err(|e| e.to_string())?;
        Ok(Self(given))
    }
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name)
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
