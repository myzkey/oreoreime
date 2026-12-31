//! Command lines: `--name value`, `--name=value`, `--flag`, and what is left.
use crate::failure::{Failure, Result};
use std::collections::BTreeMap;

pub struct Options {
    values: BTreeMap<String, String>,
    flags: Vec<String>,
    pub rest: Vec<String>,
}

impl Options {
    /// Anything not in `valued`, `flags` or the `count` other arguments is refused.
    pub fn parse(
        arguments: &[String],
        valued: &[&str],
        flags: &[&str],
        count: usize,
    ) -> Result<Self> {
        let mut found = Self {
            values: BTreeMap::new(),
            flags: Vec::new(),
            rest: Vec::new(),
        };
        let mut arguments = arguments.iter();
        while let Some(argument) = arguments.next() {
            let (name, value) = match argument.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (argument.as_str(), None),
            };
            if valued.contains(&name) {
                let value = value
                    .or_else(|| arguments.next().cloned())
                    .ok_or_else(|| Failure::usage(format!("{name} needs a value")))?;
                found.values.insert(name.into(), value);
            } else if flags.contains(&argument.as_str()) {
                found.flags.push(argument.clone());
            } else if argument.starts_with('-') || found.rest.len() == count {
                return Err(Failure::usage(format!("Unexpected argument: {argument}")));
            } else {
                found.rest.push(argument.clone());
            }
        }
        if found.rest.len() != count {
            return Err(Failure::usage(
                "An argument is missing. See: cargo xtask help",
            ));
        }
        Ok(found)
    }

    pub fn value(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    pub fn has(&self, flag: &str) -> bool {
        self.flags.iter().any(|f| f == flag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(arguments: &[&str]) -> Result<Options> {
        let arguments: Vec<String> = arguments.iter().map(|a| a.to_string()).collect();
        Options::parse(&arguments, &["--output"], &["--check"], 1)
    }

    #[test]
    fn only_what_is_known_is_accepted() {
        for arguments in [
            &["a", "--output", "b", "--check"][..],
            &["--output=b", "--check", "a"],
        ] {
            let options = parse(arguments).unwrap();
            assert_eq!(options.value("--output"), Some("b"));
            assert!(options.has("--check"));
            assert_eq!(options.rest, ["a"]);
        }
        for wrong in [
            &[][..],
            &["a", "b"],
            &["a", "--output"],
            &["a", "--other"],
            &["a", "--check=1"],
        ] {
            assert_eq!(parse(wrong).err().unwrap().code, 2, "{wrong:?}");
        }
    }
}
