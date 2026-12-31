//! The last answers, in memory only. They are gone when the worker ends.
use crate::arrange::Arranged;

/// As many as `worker.py` keeps.
const LARGEST: usize = 256;

/// The latest is last.
#[derive(Default)]
pub struct Cache(Vec<(String, Arranged)>);

impl Cache {
    pub fn get(&mut self, reading: &str) -> Option<&Arranged> {
        let place = self.0.iter().position(|(kept, _)| kept == reading)?;
        self.0[place..].rotate_left(1);
        self.0.last().map(|(_, arranged)| arranged)
    }

    pub fn keep(&mut self, reading: &str, arranged: Arranged) {
        match self.0.iter().position(|(kept, _)| kept == reading) {
            Some(place) => drop(self.0.remove(place)),
            None if self.0.len() == LARGEST => drop(self.0.remove(0)),
            None => {}
        }
        self.0.push((reading.to_owned(), arranged));
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    #[cfg(test)]
    pub fn readings(&self) -> Vec<&str> {
        self.0.iter().map(|(reading, _)| reading.as_str()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_least_recently_used_goes_first() {
        let mut cache = Cache::default();
        for number in 0..LARGEST {
            cache.keep(&number.to_string(), Arranged::default());
        }
        assert!(cache.get("0").is_some() && cache.get("new").is_none());
        cache.keep("new", Arranged::default());
        cache.keep("2", Arranged::default());
        assert_eq!(cache.0.len(), LARGEST);
        assert!(cache.get("0").is_some() && cache.get("1").is_none());
        assert_eq!(cache.readings()[LARGEST - 3..], ["new", "2", "0"]);
        cache.clear();
        assert!(cache.readings().is_empty());
    }
}
