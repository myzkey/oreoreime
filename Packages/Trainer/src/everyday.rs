//! `everyday-models`: adds everyday sentences of Tatoeba to the models made from
//! Wikipedia.
//!
//!   everyday-models [--output build/data/engine/everyday]
//!
//! Run from the root of the repository, as the other build steps are.
//!
//! Which words follow each other in an encyclopedia says little about messages. Each
//! sentence counts once: counted more often, common words make every pair that was never
//! seen look wrong. One in twenty is left out for good, so that conversion can be
//! measured with it. The character model is mixed, so that a small source does not make
//! what Wikipedia knows look unlikely.
use crate::{arguments::Arguments, Result};
use oreoreime_core::morphology::{Analyser, Lattice};
use oreoreime_core::sha256;
use oreoreime_quality::{
    bzip2, object,
    sentences::{bare, is_left_out},
    value::Value,
};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
};
use unicode_normalization::UnicodeNormalization;

/// How much of the mixed character model is the everyday one.
const SHARE: f64 = 0.15;
const CONTENT: [&str; 5] = ["名詞", "動詞", "形容詞", "副詞", "形状詞"];
/// What a longer context that was never seen costs; as in `language_model.rs`.
fn backoff() -> f64 {
    -(0.4f64.ln())
}
/// The size of a character in a key.
const CHARACTER: u32 = 21;
const ONE: u64 = (1 << CHARACTER) - 1;
const TWO: u64 = (1 << (2 * CHARACTER)) - 1;

/// How often words were seen, and two together: the first above the second.
#[derive(Clone, Debug, Default, PartialEq)]
struct Counts {
    single: HashMap<u32, u32>,
    pairs: BTreeMap<u64, u32>,
}

/// Counts of all words, and of content words alone, which are paired across others.
#[derive(Default)]
struct Counter {
    all: Counts,
    content: Counts,
}

impl Counter {
    /// The words of a sentence by number, 0 for those without, and whether they are
    /// content words.
    fn add(&mut self, sentence: impl Iterator<Item = (u32, bool)>) {
        let mut last = [0; 2];
        for (word, content) in sentence {
            let models = [Some(&mut self.all), content.then_some(&mut self.content)];
            for (counts, last) in models.into_iter().zip(&mut last) {
                let Some(counts) = counts else { continue };
                if word != 0 {
                    *counts.single.entry(word).or_default() += 1;
                    if *last != 0 {
                        let pair = u64::from(*last) << 32 | u64::from(word);
                        *counts.pairs.entry(pair).or_default() += 1;
                    }
                }
                *last = word;
            }
        }
    }
}

fn number<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..at.checked_add(N)?)?.try_into().ok()
}

/// The word model of `language_model.rs` with the new counts added.
fn merged(model: &[u8], new: &Counts) -> Result<Vec<u8>> {
    let whole = |at: usize| number(model, at).map(u32::from_le_bytes);
    let parts = || {
        let (size, known) = (whole(8)? as usize, whole(12)? as usize);
        let length = 16 + 4 * size + 12 * known;
        (model.starts_with(b"OREWORD5") && model.len() == length).then_some(size)
    };
    let size = parts().ok_or("Invalid word model")?;
    let (counts, pairs) = model[16..].split_at(4 * size);
    let four = |bytes: &[u8]| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let mut counts: Vec<u32> = counts.chunks_exact(4).map(four).collect();
    let pair = |bytes: &[u8]| {
        let key = u64::from(four(&bytes[4..])) << 32 | u64::from(four(bytes));
        (key, four(&bytes[8..]))
    };
    let mut pairs: BTreeMap<u64, u32> = pairs.chunks_exact(12).map(pair).collect();
    let too_many = "Too many of a word";
    for (word, count) in &new.single {
        if let Some(sum) = counts.get_mut(*word as usize) {
            *sum = sum.checked_add(*count).ok_or(too_many)?;
        }
    }
    for (key, count) in &new.pairs {
        if ((key >> 32) as usize) < size && ((key & 0xffff_ffff) as usize) < size {
            let sum = pairs.entry(*key).or_default();
            *sum = sum.checked_add(*count).ok_or(too_many)?;
        }
    }
    let mut bytes = b"OREWORD5".to_vec();
    bytes.extend((size as u32).to_le_bytes());
    bytes.extend((pairs.len() as u32).to_le_bytes());
    bytes.extend(counts.iter().flat_map(|count| count.to_le_bytes()));
    for (key, count) in pairs {
        bytes.extend(key.to_le_bytes());
        bytes.extend(count.to_le_bytes());
    }
    Ok(bytes)
}

/// As candidates are written: no full-width figures or letters, no full stop at the end.
fn written(text: &str) -> String {
    let narrow = |c: char| match c {
        '０'..='９' | 'Ａ'..='Ｚ' | 'ａ'..='ｚ' => {
            char::from_u32(c as u32 - 0xfee0).unwrap_or(c)
        }
        _ => c,
    };
    let text: String = text.nfc().map(narrow).collect();
    text.trim_end_matches('。').to_owned()
}

/// Costs of one, two and three characters, and of one that is not known.
#[derive(Default)]
struct Characters {
    tables: [BTreeMap<u64, f64>; 3],
    unknown: f64,
}

impl Characters {
    /// Smoothed as for `context.bin`. Of two and three characters, only what was seen
    /// at least MINIMUM times.
    fn learn<'a>(texts: impl Iterator<Item = &'a str>, minimum: u64) -> Self {
        const TAU: f64 = 10.0;
        let mut counts: [BTreeMap<u64, u64>; 3] = Default::default();
        let mut contexts: [HashMap<u64, u64>; 2] = Default::default();
        for text in texts {
            let (mut a, mut b) = (0, 0);
            for c in written(text).chars().map(|c| c as u64).chain([0]) {
                let two = b << CHARACTER | c;
                for (table, key) in counts.iter_mut().zip([c, two, a << (2 * CHARACTER) | two]) {
                    *table.entry(key).or_default() += 1;
                }
                *contexts[0].entry(b).or_default() += 1;
                *contexts[1].entry(a << CHARACTER | b).or_default() += 1;
                (a, b) = (b, c);
            }
        }
        let total = counts[0].values().sum::<u64>() as f64;
        let all = total + 0.1 * (counts[0].len() + 1) as f64;
        let one = counts[0]
            .iter()
            .map(|(key, count)| (*key, (*count as f64 + 0.1) / all));
        let one: HashMap<u64, f64> = one.collect();
        let longer = |order: usize, shorter: &HashMap<u64, f64>, mask: u64| {
            let share = |(key, count): (&u64, &u64)| {
                let seen = contexts[order - 1][&(key >> CHARACTER)] as f64;
                let share = (*count as f64 + TAU * shorter[&(key & mask)]) / (seen + TAU);
                (*key, share)
            };
            counts[order]
                .iter()
                .map(share)
                .collect::<HashMap<u64, f64>>()
        };
        let two = longer(1, &one, ONE);
        let three = longer(2, &two, TWO);
        let kept = |order: usize, shares: HashMap<u64, f64>, minimum: u64| {
            let often = |(key, _): &(u64, f64)| counts[order][key] >= minimum;
            let kept = shares.into_iter().filter(often);
            kept.map(|(key, share)| (key, -share.ln())).collect()
        };
        Self {
            tables: [
                kept(0, one, 0),
                kept(1, two, minimum),
                kept(2, three, minimum),
            ],
            unknown: -(0.1 / all).ln(),
        }
    }

    fn read(bytes: &[u8]) -> Result<Self> {
        let sizes = [8, 12, 16].map(|at| number(bytes, at).map_or(0, u32::from_le_bytes) as usize);
        let length = 28 + 12 * sizes.iter().sum::<usize>();
        if !bytes.starts_with(b"ORELM3\0\0") || bytes.len() != length {
            return Err("Invalid character model".into());
        }
        let mut found = Self {
            unknown: number(bytes, 20).map_or(0.0, f64::from_le_bytes),
            ..Self::default()
        };
        let mut rest = bytes[28..].chunks_exact(12);
        for (table, size) in found.tables.iter_mut().zip(sizes) {
            let row = |row: &[u8]| {
                let key = number(row, 0).map_or(0, u64::from_le_bytes);
                (
                    key,
                    f64::from(number(row, 8).map_or(0.0, f32::from_le_bytes)),
                )
            };
            *table = rest.by_ref().take(size).map(row).collect();
        }
        Ok(found)
    }

    /// As `LanguageModel::next` in `language_model.rs`, with ORDER characters before.
    fn cost(&self, key: u64, order: usize) -> f64 {
        let mut found = *self.tables[0].get(&(key & ONE)).unwrap_or(&self.unknown);
        for (table, mask) in self.tables[1..=order].iter().zip([TWO, u64::MAX]) {
            found = table
                .get(&(key & mask))
                .map_or(found + backoff(), |cost| *cost);
        }
        found
    }

    /// Both models as one: the probabilities are mixed, then written as costs.
    fn mixed(&self, own: &Self, share: f64) -> Vec<u8> {
        let mix = |a: f64, b: f64| -((1.0 - share) * (-a).exp() + share * (-b).exp()).ln();
        let mut bytes = b"ORELM3\0\0".to_vec();
        let mut rows = Vec::new();
        for order in 0..3 {
            let keys = self.tables[order].keys().chain(own.tables[order].keys());
            let keys: std::collections::BTreeSet<u64> = keys.copied().collect();
            bytes.extend((keys.len() as u32).to_le_bytes());
            for key in keys {
                let cost = mix(self.cost(key, order), own.cost(key, order)).max(0.0);
                rows.extend(key.to_le_bytes());
                rows.extend((cost as f32).to_le_bytes());
            }
        }
        bytes.extend(mix(self.unknown, own.unknown).to_le_bytes());
        bytes.extend(rows);
        bytes
    }
}

fn read(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn parsed(path: &Path) -> Result<Value> {
    Value::parse(&read(path)?).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn run(words: &[String]) -> Result<()> {
    let given = Arguments::parse(words, &["output"])?;
    let root = Path::new(".");
    let engine = root.join("build/data/engine");
    let output = given
        .get("output")
        .map_or(engine.join("everyday"), PathBuf::from);
    if output.symlink_metadata().is_ok() {
        let place = output.display();
        return Err(format!(
            "{place} already exists; move it aside before rebuilding"
        ));
    }
    let source = &parsed(&root.join("Data/sources.lock.json"))?["sentences"];
    let field = |name: &str| {
        source[name]
            .as_str()
            .ok_or(format!("The source has no {name}"))
    };
    let archive = root.join("build/data/raw").join(field("file")?);
    if fs::read(&archive)
        .ok()
        .map(|bytes| sha256::hex(&bytes))
        .as_deref()
        != Some(field("sha256")?)
    {
        let place = archive.display();
        return Err(format!(
            "{place} is missing or another version than in Data/sources.lock.json"
        ));
    }
    let lines = bzip2::unpacked(&read(&archive)?).map_err(|e| e.to_string())?;
    let lines = String::from_utf8(lines).map_err(|_| "The archive is not UTF-8")?;
    let texts: Option<Vec<&str>> = lines.lines().map(|line| line.split('\t').nth(2)).collect();
    let texts = texts.ok_or("A line is no sentence of Tatoeba")?;
    let kept = texts
        .iter()
        .copied()
        .filter(|text| !is_left_out(&bare(text)));
    let kept: Vec<&str> = kept.collect();

    let vocabulary = parsed(&engine.join("dictionary/vocabulary.json"))?;
    let ids = vocabulary
        .items()
        .map(|word| word.as_str().unwrap_or_default());
    let ids: HashMap<&str, u32> = ids.zip(0..).collect();
    let analyser = Analyser::open(&engine.join("orthography")).map_err(|e| e.to_string())?;
    let mut lattice = Lattice::default();
    let mut counter = Counter::default();
    for text in &kept {
        let text: String = text.nfkc().collect();
        let tokens = analyser
            .analyse(&text, &mut lattice)
            .map_err(|e| e.to_string())?;
        let mut sentence = Vec::with_capacity(tokens.len());
        for token in &tokens {
            let features = analyser.features(token).map_err(|e| e.to_string())?;
            let content = features
                .first()
                .is_some_and(|kind| CONTENT.contains(&kind.as_str()));
            let id = ids.get(&text[token.start..token.end]).copied();
            sentence.push((id.unwrap_or(0), content));
        }
        counter.add(sentence.into_iter());
    }

    let notice = ["credit", "license", "license_url", "terms_url"].map(field);
    let mut notice = notice.into_iter().collect::<Result<Vec<_>>>()?.join("\n");
    notice +=
        "\nChanges: counts of words, pairs of words and characters only; no sentence is kept.\n";
    // Characters as they are written: NFKC would turn ！ into !.
    let own = Characters::learn(kept.iter().copied(), 2);
    let part = output.with_extension("part");
    if part.exists() {
        fs::remove_dir_all(&part).map_err(|e| e.to_string())?;
    }
    for (name, file) in [
        ("word", "wordlm.bin"),
        ("content", "wordlm.bin"),
        ("context", "context.bin"),
    ] {
        let (base, folder) = (engine.join(name), part.join(name));
        let old = read(&base.join(file))?;
        let data = match name {
            "word" => merged(&old, &counter.all)?,
            "content" => merged(&old, &counter.content)?,
            _ => Characters::read(&old)?.mixed(&own, SHARE),
        };
        let licenses = folder.join("Licenses");
        fs::create_dir_all(&licenses).map_err(|e| format!("{}: {e}", licenses.display()))?;
        let put = |place: &Path, bytes: &[u8]| {
            fs::write(place, bytes).map_err(|e| format!("{}: {e}", place.display()))
        };
        for entry in fs::read_dir(base.join("Licenses")).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            put(&licenses.join(entry.file_name()), &read(&entry.path())?)?;
        }
        put(&licenses.join("Tatoeba.txt"), notice.as_bytes())?;
        put(&folder.join(file), &data)?;
        let mut manifest = parsed(&base.join("manifest.json"))?;
        manifest.set(
            "added",
            object! {
                "source": source, "sentences": kept.len(), "left_out": texts.len() - kept.len(),
                "base_sha256": sha256::hex(&old), "model_sha256": sha256::hex(&data),
                "builder_sha256": sha256::hex(include_bytes!("everyday.rs")),
            },
        );
        put(
            &folder.join("manifest.json"),
            (manifest.pretty(2) + "\n").as_bytes(),
        )?;
        println!("{} {}", output.join(name).join(file).display(), data.len());
    }
    fs::rename(&part, &output).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(counts: &[u32], pairs: &[(u64, u32)]) -> Vec<u8> {
        let mut bytes = b"OREWORD5".to_vec();
        bytes.extend((counts.len() as u32).to_le_bytes());
        bytes.extend((pairs.len() as u32).to_le_bytes());
        counts.iter().for_each(|n| bytes.extend(n.to_le_bytes()));
        for (key, count) in pairs {
            bytes.extend(key.to_le_bytes());
            bytes.extend(count.to_le_bytes());
        }
        bytes
    }

    fn key(text: &str) -> u64 {
        text.chars().fold(0, |key, c| key << CHARACTER | c as u64)
    }

    #[test]
    fn content_words_are_paired_across_particles() {
        // 昨日 1, は 2, 寝 3, and a mark that has no number.
        let mut counter = Counter::default();
        counter.add([(1, true), (2, false), (3, true)].into_iter());
        counter.add([(1, true), (0, false), (3, true)].into_iter());
        assert_eq!(counter.all.single, [(1, 2), (2, 1), (3, 2)].into());
        assert_eq!(
            counter.all.pairs,
            [(1 << 32 | 2, 1), (2 << 32 | 3, 1)].into()
        );
        assert_eq!(counter.content.pairs, [(1 << 32 | 3, 2)].into());
    }

    #[test]
    fn counts_are_added_and_pairs_stay_in_order() {
        let new = Counts {
            single: [(1, 1), (9, 1)].into(),
            pairs: [(1 << 32 | 2, 3), (2 << 32 | 1, 1), (1 << 32 | 9, 7)].into(),
        };
        let old = model(&[0, 5, 6], &[(2 << 32 | 1, 4)]);
        let wanted = model(&[0, 6, 6], &[(1 << 32 | 2, 3), (2 << 32 | 1, 5)]);
        assert_eq!(merged(&old, &new).unwrap(), wanted);
        assert!(merged(&old[..old.len() - 1], &new).is_err());
        let full = model(&[0, u32::MAX, 6], &[]);
        assert!(merged(&full, &new).is_err());
    }

    #[test]
    fn the_same_sentences_are_always_left_out() {
        let left_out = |text: &str| is_left_out(&bare(text));
        assert_eq!(left_out("昨日は寝た。"), left_out("昨日は寝た！"));
        let count = (0..4000)
            .filter(|n| left_out(&format!("{n}番目の文")))
            .count();
        assert!((120..280).contains(&count), "{count}");
    }

    #[test]
    fn figures_are_learned_as_they_are_written_and_full_stops_are_dropped() {
        let found = Characters::learn(["ねこ１。", "ねこ1"].into_iter(), 1);
        let [one, two, _] = &found.tables;
        assert!(!one.contains_key(&key("１")) && !one.contains_key(&key("。")));
        assert!(one[&key("ね")] < found.unknown);
        assert!(two.contains_key(&key("ねこ")));
    }

    #[test]
    fn mixed_models_keep_what_either_knows() {
        let learned = |text: &str| Characters::learn([text].into_iter(), 1);
        let (base, own) = (learned("いぬがいる"), learned("ねこがいる"));
        let model = Characters::read(&base.mixed(&own, 0.25)).unwrap();
        let cat = key("ねこ");
        assert!(model.cost(cat, 1) < base.cost(cat, 1) && model.cost(cat, 1) > own.cost(cat, 1));
        let same = Characters::read(&base.mixed(&own, 0.0)).unwrap();
        let dog = key("いぬ");
        assert!((same.cost(dog, 1) - base.cost(dog, 1)).abs() < 1e-5);
        let bytes = base.mixed(&own, SHARE);
        assert!(Characters::read(&bytes[..bytes.len() - 1]).is_err());
    }
}
