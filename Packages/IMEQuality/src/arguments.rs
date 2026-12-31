//! What was given to a command. A name that it does not know is an error.
use crate::error::{Error, Result};
use std::path::PathBuf;

pub struct Arguments {
    given: Vec<(String, String)>,
    places: Vec<String>,
}

/// The names that a command knows, beside those that all have: `--database`,
/// `--config` and `--json`.
#[derive(Clone, Copy)]
pub struct Known {
    /// Without a value.
    pub flags: &'static [&'static str],
    pub values: &'static [&'static str],
    /// With all the words after them, up to the next name; and as often as wanted.
    pub lists: &'static [&'static str],
    /// How many words without a name there may be.
    pub places: usize,
}

impl Known {
    pub const NONE: Self = Self {
        flags: &[],
        values: &[],
        lists: &[],
        places: 0,
    };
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
        let places = Vec::new();
        Ok(Self { given, places })
    }

    /// Names with a value after them or after `=`, and names that stand alone.
    pub fn of(words: &[String], known: &Known) -> Result<Self> {
        let usage = |message: String| Err(Error::Usage(message));
        let mut given: Vec<(String, String)> = Vec::new();
        let mut places = Vec::new();
        let mut words = words.iter();
        while let Some(word) = words.next() {
            let Some(name) = word.strip_prefix("--") else {
                if places.len() < known.places {
                    places.push(word.clone());
                    continue;
                }
                return usage(format!("{word}: not known here"));
            };
            let (name, joined) = match name.split_once('=') {
                Some((name, value)) => (name, Some(value.to_owned())),
                None => (name, None),
            };
            let value = if known.flags.contains(&name) || name == "json" {
                if joined.is_some() {
                    return usage(format!("--{name} has no value"));
                }
                String::new()
            } else if [known.values, known.lists, &["database", "config"]]
                .concat()
                .contains(&name)
            {
                let next = joined.or_else(|| {
                    let next = words
                        .as_slice()
                        .first()
                        .filter(|next| !next.starts_with("--"));
                    next.is_some().then(|| words.next().cloned()).flatten()
                });
                match next {
                    Some(value) => value,
                    None => return usage(format!("--{name} needs a value")),
                }
            } else {
                return usage(format!("--{name}: not known here"));
            };
            let again = given.iter().any(|(other, _)| other == name);
            if again && !known.lists.contains(&name) {
                return usage(format!("--{name} is given twice"));
            }
            given.push((name.to_owned(), value));
            while known.lists.contains(&name) {
                match words.as_slice().first() {
                    Some(next) if !next.starts_with("--") => {
                        given.push((name.to_owned(), next.clone()));
                        words.next();
                    }
                    _ => break,
                }
            }
        }
        Ok(Self { given, places })
    }

    /// The word without a name at this place.
    pub fn place(&self, at: usize, what: &str) -> Result<&str> {
        let found = self.places.get(at).map(String::as_str);
        found.ok_or_else(|| Error::Usage(format!("{what} is needed")))
    }

    pub fn flag(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        let found = self.given.iter().find(|(other, _)| other == name);
        found.map(|(_, value)| value.as_str())
    }

    pub fn all(&self, name: &str) -> Vec<&str> {
        let found = self.given.iter().filter(|(other, _)| other == name);
        found.map(|(_, value)| value.as_str()).collect()
    }

    pub fn need(&self, name: &str) -> Result<&str> {
        self.get(name)
            .ok_or_else(|| Error::Usage(format!("--{name} is needed")))
    }

    pub fn path(&self, name: &str) -> Option<PathBuf> {
        self.get(name).map(PathBuf::from)
    }

    pub fn number<T: std::str::FromStr>(&self, name: &str, otherwise: T) -> Result<T> {
        self.get(name).map_or(Ok(otherwise), |value| {
            value
                .parse()
                .map_err(|_| Error::Usage(format!("--{name}: not a whole number")))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_taken_with_their_values() {
        let known = Known {
            flags: &["fixed"],
            values: &["show", "output"],
            lists: &["used"],
            places: 1,
        };
        let of = |line: &str| {
            let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
            Arguments::of(&words, &known)
        };
        let given = of("--show 3 one --fixed --output=a=b --json").unwrap();
        assert_eq!(given.number("show", 50usize).unwrap(), 3);
        assert_eq!(given.get("output"), Some("a=b"));
        assert_eq!(given.place(0, "ONE").unwrap(), "one");
        assert!(given.place(1, "TWO").is_err());
        assert!(given.flag("fixed") && given.flag("json") && !given.flag("config"));
        let given = of("--used a b --show 1 c --used=d").unwrap();
        assert_eq!(given.all("used"), ["a", "b", "d"]);
        assert_eq!(given.place(0, "ONE").unwrap(), "c");
        for wrong in [
            "--used",
            "--show",
            "--show --fixed",
            "--other 1",
            "one two",
            "--fixed=1",
            "--show 1 --show 2",
        ] {
            assert!(matches!(of(wrong), Err(Error::Usage(_))), "{wrong}");
        }
        assert!(of("--show x").unwrap().number("show", 50usize).is_err());
    }
}
