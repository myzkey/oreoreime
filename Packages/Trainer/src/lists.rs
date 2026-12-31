//! `lists`: what the engine finds for each reading, before anything is judged.
//! Searching takes most of the time, so it is done once and kept.
//!
//!   lists --profile PROFILE.json --items FILE --output NEW.jsonl
use crate::{arguments::Arguments, items::Item, manifest::Manifest, Result};
use oreoreime_core::development::{
    next::{features::SEARCHED, Costs, Entry},
    Converter, Costed,
};
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufWriter, Write},
    path::Path,
    time::Instant,
};

#[derive(Clone, Debug, PartialEq)]
pub struct List {
    pub item: Item,
    pub surfaces: Vec<String>,
    /// Of the first ones.
    pub costs: Vec<Option<Costed>>,
}

impl List {
    /// What the search gave a candidate; none for what is offered as typed.
    pub fn cost(&self, at: usize) -> Option<f64> {
        let costs = self.costs.get(at)?.as_ref()?;
        Some(costs.total).filter(|cost| !cost.is_nan())
    }

    pub fn entries(&self) -> Vec<Entry<'_>> {
        let listed = self.surfaces.iter().zip(&self.costs);
        let entries = listed.map(|(surface, costs)| Entry {
            surface,
            costs: costs.as_ref().map(|c| Costs {
                search: &c.search,
                neural: c.neural,
                phrases: &c.phrases,
            }),
        });
        entries.collect()
    }

    /// The places, counted from 0, of the right spellings.
    pub fn right(&self) -> Vec<usize> {
        let is_right = |at: &usize| self.item.right.contains(&self.surfaces[*at]);
        (0..self.surfaces.len()).filter(is_right).collect()
    }

    fn written(&self) -> Value {
        let costs = self.costs.iter().map(|costs| {
            let costs = costs.as_ref()?;
            Some(json!([
                costs.search,
                costs.neural,
                costs.phrases,
                costs.total
            ]))
        });
        json!({
            "id": self.item.id, "family": self.item.family, "group": self.item.group,
            "reading": self.item.reading, "right": self.item.right,
            "surfaces": self.surfaces, "costs": costs.collect::<Vec<_>>(),
        })
    }

    fn parse(line: &str) -> Option<Self> {
        let row: Value = serde_json::from_str(line).ok()?;
        let text = |field: &str| row[field].as_str().map(str::to_owned);
        let texts = |field: &str| -> Option<Vec<String>> {
            let list = row[field].as_array()?.iter();
            list.map(|s| s.as_str().map(str::to_owned)).collect()
        };
        let costed = |costs: &Value| -> Option<Option<Costed>> {
            if costs.is_null() {
                return Some(None);
            }
            let search: Option<Vec<f64>> = costs[0].as_array()?.iter().map(Value::as_f64).collect();
            let search: [f64; SEARCHED] = search?.try_into().ok()?;
            let phrases = costs[2].as_array()?.iter();
            let phrases = phrases.map(|p| Some((p[0].as_u64()? as usize, p[1].as_str()?.into())));
            Some(Some(Costed {
                search,
                neural: costs[1].as_f64()?,
                phrases: phrases.collect::<Option<_>>()?,
                // Lists that were made before this was written have none.
                total: costs[3].as_f64().unwrap_or(f64::NAN),
            }))
        };
        Some(Self {
            item: Item {
                id: text("id")?,
                family: text("family")?,
                group: text("group")?,
                reading: text("reading")?,
                right: texts("right")?,
            },
            surfaces: texts("surfaces")?,
            costs: row["costs"]
                .as_array()?
                .iter()
                .map(costed)
                .collect::<Option<_>>()?,
        })
    }
}

pub fn read(bytes: &[u8]) -> Result<Vec<List>> {
    let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    let list = |line| List::parse(line).ok_or("Not a file of lists".to_owned());
    text.lines().map(list).collect()
}

pub fn run(words: &[String]) -> Result<()> {
    let given = Arguments::parse(words, &["profile", "items", "output"])?;
    let profile = Manifest::default().read("profile", &given.path("profile")?)?;
    let profile: Value = serde_json::from_slice(&profile).map_err(|e| e.to_string())?;
    let items = crate::items::read(&given.path("items")?)?;
    let output = given.path("output")?;
    if output.exists() {
        return Err("The output is there already".into());
    }
    let mut converter = Converter::open(&profile)?;
    // Under another name until it is whole.
    let part = output.with_extension("part");
    let file = fs::File::create(&part).map_err(|e| e.to_string())?;
    let (mut file, started) = (BufWriter::new(file), Instant::now());
    let count = items.len();
    for item in items {
        let listed = converter.list(&item.reading)?;
        let list = List {
            item,
            surfaces: listed.surfaces,
            costs: listed.costs,
        };
        writeln!(file, "{}", list.written()).map_err(|e| e.to_string())?;
    }
    file.flush().map_err(|e| e.to_string())?;
    fs::rename(&part, &output).map_err(|e| e.to_string())?;
    println!(
        "{count} readings in {:.0} s",
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

/// The lists of a file, noted in the manifest under PART.
pub fn noted(manifest: &mut Manifest, part: &str, path: &Path) -> Result<Vec<List>> {
    read(&manifest.read(part, path)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_list_is_read_as_it_was_written() {
        let costed = Costed {
            search: [0.1, 1e-9, -3.5, 1.0 / 3.0, 0.0, 6.0, 7.0, 8.0, 123456.789],
            neural: 45.678901234567,
            phrases: vec![(1, "蚊".into()), (2, "が\"、".into())],
            total: 71.25,
        };
        let list = List {
            item: Item {
                id: "a".into(),
                family: "b".into(),
                group: "c".into(),
                reading: "かがが".into(),
                right: vec!["蚊がが".into()],
            },
            surfaces: vec!["蚊が\"、".into(), "蚊がが".into(), "かがが".into()],
            costs: vec![Some(costed), None],
        };
        let read = read(list.written().to_string().as_bytes()).unwrap();
        assert_eq!(read, std::slice::from_ref(&list));
        assert_eq!(list.right(), [1]);
        assert_eq!(list.entries().len(), 2);
    }
}
