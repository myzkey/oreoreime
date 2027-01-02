//! Japanese with words of letters typed among it (#266, docs/mixed-latin.md): made
//! up here from sentences with a place for a word, written for this project, and
//! from words of letters, with the keys somebody would type for them. Nobody's
//! input is in it. The words and the sentences are split apart, so that the closed
//! part has words and sentences that development never had; it is a release
//! holdout, looked at once.
//!
//! Also input that is not to be converted: addresses, paths and names in code made
//! of the same words, split the same way.
use crate::{
    dataset::ledger::{Ledger, Set},
    error::{refused, Error, Result},
    json,
    keys::{joined, Keys},
    paths, today,
    value::Value,
};
use serde::Serialize;
use std::{collections::BTreeMap, path::Path};

pub const MANIFEST: &str = "Data/quality/mixed-latin.json";
pub const FOLDER: &str = "build/quality/mixed-latin";
/// What is written for it, in the repository.
pub const SOURCES: &str = "Packages/IMEQuality/data/mixed-latin";
/// What is hashed with each sentence and word to split them, and to pair them.
pub const SEED: &str = "266-mixed-latin";
/// The share of the sentences and of the words for development; the rest is closed.
pub const DEVELOPMENT: f64 = 0.6;
/// Words that go into each sentence.
pub const EACH: usize = 10;
/// What the set is for, said before anybody measured with it.
pub const PURPOSE: &str = "Whether words of letters typed among kana come out whole, and \
    whether input that is not to be converted stays as typed (#266). The closed parts are \
    used once, for the decision of docs/mixed-latin.md.";
const ABOUT: &str = "Japanese sentences with a word of letters, and addresses, paths and \
    names in code, with the keys that type them, made by `ime-quality-rs mixed-latin` from \
    what Packages/IMEQuality/data/mixed-latin has (written for this project, MIT). The sets \
    are under build/ and not kept in Git; their closed parts are release holdouts in \
    dataset-uses.json, looked at once.";

/// A sentence with a place `{}` for a word of letters.
#[derive(Clone, Debug)]
pub struct Frame {
    pub id: String,
    /// What fits the place: `noun`, or `verb` for a word followed by する.
    pub slot: String,
    pub reading: String,
    pub surface: String,
}

#[derive(Clone, Debug)]
pub struct Word {
    /// As it is usually written; typed in small letters.
    pub spelling: String,
    pub slot: String,
}

/// An address, a path or a name in code, with a place for a word.
#[derive(Clone, Debug)]
pub struct Form {
    pub form: String,
    pub keys: String,
}

fn rows(text: &str, name: &str, columns: usize) -> Result<Vec<Vec<String>>> {
    let mut lines = text.lines();
    if lines.next().map(|h| h.split('\t').count()) != Some(columns) {
        return refused(format!("{name}: a header of {columns} columns"));
    }
    lines
        .filter(|line| !line.is_empty())
        .map(|line| {
            let row: Vec<String> = line.split('\t').map(str::to_owned).collect();
            match row.len() == columns && row.iter().all(|c| !c.is_empty()) {
                true => Ok(row),
                false => refused(format!("{name}: not {columns} columns: {line}")),
            }
        })
        .collect()
}

fn slot_of(slot: &str, name: &str) -> Result<String> {
    match slot {
        "noun" | "verb" => Ok(slot.into()),
        _ => refused(format!("{name}: a slot is noun or verb, not {slot}")),
    }
}

pub fn frames(text: &str) -> Result<Vec<Frame>> {
    let name = "frames.tsv";
    rows(text, name, 4)?
        .into_iter()
        .map(|row| {
            let once = |t: &str| t.matches("{}").count() == 1;
            let kana = row[2]
                .chars()
                .all(|c| ('ぁ'..='ゖ').contains(&c) || "ー{}".contains(c));
            if !once(&row[2]) || !once(&row[3]) || !kana {
                return refused(format!(
                    "{name}: {}: one place, and a reading in kana",
                    row[0]
                ));
            }
            Ok(Frame {
                slot: slot_of(&row[1], name)?,
                id: row[0].clone(),
                reading: row[2].clone(),
                surface: row[3].clone(),
            })
        })
        .collect()
}

pub fn words(text: &str) -> Result<Vec<Word>> {
    let name = "words.tsv";
    rows(text, name, 2)?
        .into_iter()
        .map(|row| {
            let spelling = &row[0];
            if spelling.len() < 2 || !spelling.bytes().all(|b| b.is_ascii_alphabetic()) {
                return refused(format!("{name}: {spelling}: letters only"));
            }
            Ok(Word {
                spelling: spelling.clone(),
                slot: slot_of(&row[1], name)?,
            })
        })
        .collect()
}

pub fn forms(text: &str) -> Result<Vec<Form>> {
    let name = "protected.tsv";
    rows(text, name, 2)?
        .into_iter()
        .map(|row| {
            let fits = row[1].matches("{}").count() == 1
                && row[1]
                    .bytes()
                    .all(|b| b.is_ascii_graphic() && !b.is_ascii_uppercase());
            if !fits {
                return refused(format!("{name}: {}: one place, in keys", row[1]));
            }
            Ok(Form {
                form: row[0].clone(),
                keys: row[1].clone(),
            })
        })
        .collect()
}

fn hashed(text: &str) -> String {
    oreoreime_core::sha256::hex(format!("{SEED}/{text}").as_bytes())
}

/// The first share of them by their hash, and the rest; each of `groups` apart.
fn split<T: Clone>(
    all: &[T],
    id: impl Fn(&T) -> String,
    group: impl Fn(&T) -> String,
) -> (Vec<T>, Vec<T>) {
    let mut groups: BTreeMap<String, Vec<&T>> = BTreeMap::new();
    for one in all {
        groups.entry(group(one)).or_default().push(one);
    }
    let (mut first, mut rest) = (Vec::new(), Vec::new());
    for members in groups.values_mut() {
        members.sort_by_key(|one| hashed(&id(one)));
        let count = (members.len() as f64 * DEVELOPMENT).round() as usize;
        first.extend(members[..count].iter().map(|one| (*one).clone()));
        rest.extend(members[count..].iter().map(|one| (*one).clone()));
    }
    (first, rest)
}

/// The keys of a reading in kana, as the app's ordinary table takes them.
fn typed(keys: &Keys, reading: &str) -> Result<String> {
    if reading.is_empty() {
        return Ok(String::new());
    }
    match keys.units(reading) {
        Some(units) => Ok(joined(&units).1),
        None => refused(format!(
            "{reading}: cannot be typed with the ordinary table"
        )),
    }
}

/// Sentences of one part: each with the `EACH` words of its slot nearest to it by hash.
fn sentences(frames: &[Frame], words: &[Word], keys: &Keys) -> Result<Vec<Value>> {
    let mut items = Vec::new();
    for frame in frames {
        let mut fitting: Vec<&Word> = words.iter().filter(|w| w.slot == frame.slot).collect();
        fitting.sort_by_key(|w| hashed(&format!("{}/{}", frame.id, w.spelling)));
        let (before, after) = frame.reading.split_once("{}").expect("one place");
        let (before, after) = (typed(keys, before)?, typed(keys, after)?);
        for word in fitting.into_iter().take(EACH) {
            let letters = word.spelling.to_ascii_lowercase();
            items.push(crate::object! {
                "id": format!("mixed/{}/{}", frame.id, letters),
                "category": "mixed",
                "frame": frame.id.as_str(),
                "word": word.spelling.as_str(),
                "keys": format!("{before}{letters}{after}"),
                "surface": frame.surface.replace("{}", &word.spelling),
                "typed_surface": frame.surface.replace("{}", &letters),
            });
        }
    }
    items.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    Ok(items)
}

/// Each form with each word of the part that has no more than 12 letters.
fn protected(forms: &[Form], words: &[Word]) -> Vec<Value> {
    let mut items = Vec::new();
    for (index, form) in forms.iter().enumerate() {
        let mut fitting: Vec<&Word> = words.iter().filter(|w| w.spelling.len() <= 12).collect();
        fitting.sort_by_key(|w| hashed(&format!("{index}/{}", w.spelling)));
        for word in fitting.into_iter().take(EACH) {
            let keys = form.keys.replace("{}", &word.spelling.to_ascii_lowercase());
            items.push(crate::object! {
                "id": format!("protected/{index:02}/{}", word.spelling.to_ascii_lowercase()),
                "category": "protected",
                "form": form.form.as_str(),
                "keys": keys.as_str(),
                "surface": keys.as_str(),
            });
        }
    }
    items.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    items
}

#[derive(Serialize)]
struct Made {
    file: String,
    sha256: String,
    inputs: usize,
}

#[derive(Serialize)]
struct Source {
    file: String,
    sha256: String,
}

#[derive(Serialize)]
struct Manifest {
    version: u32,
    about: String,
    purpose: String,
    license: String,
    seed: String,
    development: f64,
    each: usize,
    sources: Vec<Source>,
    /// Sentences and words in each part.
    counts: BTreeMap<String, BTreeMap<String, usize>>,
    /// Which sentences and words are in the part for development. The closed
    /// part has the others, and its sets are not opened to see them.
    development_frames: Vec<String>,
    development_words: Vec<String>,
    files: BTreeMap<String, Made>,
}

/// The parts, each with its name in `FOLDER`, and what is said of them.
type Parts = (Vec<(String, Vec<Value>)>, Manifest);

fn parts(root: &Path) -> Result<Parts> {
    let read = |name: &str| -> Result<(String, Source)> {
        let place = root.join(SOURCES).join(name);
        let text = paths::read_text(&place)?;
        let source = Source {
            file: format!("{SOURCES}/{name}"),
            sha256: oreoreime_core::sha256::hex(text.as_bytes()),
        };
        Ok((text, source))
    };
    let (frame_text, frame_source) = read("frames.tsv")?;
    let (word_text, word_source) = read("words.tsv")?;
    let (form_text, form_source) = read("protected.tsv")?;
    let (all_frames, all_words, all_forms) =
        (frames(&frame_text)?, words(&word_text)?, forms(&form_text)?);
    let mut seen = std::collections::BTreeSet::new();
    let lower = |w: &Word| w.spelling.to_ascii_lowercase();
    if !all_words.iter().all(|w| seen.insert(lower(w))) {
        return refused("words.tsv: a word twice");
    }
    let (frames_d, frames_c) = split(&all_frames, |f| f.id.clone(), |f| f.slot.clone());
    let (words_d, words_c) = split(&all_words, lower, |w| w.slot.clone());
    let keys = Keys::default();
    let parts = vec![
        (
            "development".to_owned(),
            sentences(&frames_d, &words_d, &keys)?,
        ),
        ("closed".to_owned(), sentences(&frames_c, &words_c, &keys)?),
        (
            "protected-development".to_owned(),
            protected(&all_forms, &words_d),
        ),
        (
            "protected-closed".to_owned(),
            protected(&all_forms, &words_c),
        ),
    ];
    let mut counts = BTreeMap::new();
    for (part, frames, words) in [
        ("development", &frames_d, &words_d),
        ("closed", &frames_c, &words_c),
    ] {
        let mut count = BTreeMap::new();
        for slot in ["noun", "verb"] {
            count.insert(
                format!("{slot}_sentences"),
                frames.iter().filter(|f| f.slot == slot).count(),
            );
            count.insert(
                format!("{slot}_words"),
                words.iter().filter(|w| w.slot == slot).count(),
            );
        }
        counts.insert(part.to_owned(), count);
    }
    let mut development_frames: Vec<String> = frames_d.iter().map(|f| f.id.clone()).collect();
    development_frames.sort();
    let mut development_words: Vec<String> = words_d.iter().map(|w| w.spelling.clone()).collect();
    development_words.sort();
    let sources = vec![frame_source, word_source, form_source];
    let manifest = Manifest {
        version: 1,
        about: ABOUT.into(),
        purpose: PURPOSE.into(),
        license: "MIT: written for this project".into(),
        seed: SEED.into(),
        development: DEVELOPMENT,
        each: EACH,
        sources,
        counts,
        development_frames,
        development_words,
        files: BTreeMap::new(),
    };
    Ok((parts, manifest))
}

pub fn set_text(items: &[Value]) -> String {
    Value::List(items.to_vec()).pretty(1) + "\n"
}

/// Makes the sets, writes them under `FOLDER`, the manifest, and the parts into the
/// ledger, the closed ones as release holdouts that nobody has opened. A closed
/// part that was opened is not made again otherwise.
pub fn make(root: &Path) -> Result<Value> {
    let (parts, mut manifest) = parts(root)?;
    let mut ledger = Ledger::read(root)?;
    for (part, items) in &parts {
        let name = format!("mixed-latin/{part}.json");
        let place = root.join(FOLDER).join(format!("{part}.json"));
        let text = set_text(items);
        let sha256 = oreoreime_core::sha256::hex(text.as_bytes());
        let closed = part.ends_with("closed");
        if closed {
            let known = ledger.sets.iter().filter(|(_, s)| s.name == name);
            let opened = known
                .filter(|(hash, _)| ledger.uses.iter().any(|u| &u.sha256 == *hash))
                .any(|(hash, _)| *hash != sha256);
            if opened {
                return refused(format!("{name}: opened already; it is not made again"));
            }
        }
        // Written over only when it is the same; a closed part is never read here.
        paths::write(root, &place, text.as_bytes(), &[])?;
        ledger.replace_unused(&name);
        ledger.add(
            sha256.clone(),
            Set {
                name,
                role: if closed { "release" } else { "development" }.into(),
                inputs: items.len(),
                made: today::date(),
                moved: None,
            },
        )?;
        manifest.files.insert(
            part.clone(),
            Made {
                file: format!("{FOLDER}/{part}.json"),
                sha256,
                inputs: items.len(),
            },
        );
    }
    let text = json::pretty(&manifest)?;
    paths::write(root, &root.join(MANIFEST), text.as_bytes(), &[MANIFEST])?;
    ledger.write(root)?;
    Value::parse(text.as_bytes()).map_err(Error::Refused)
}

pub fn describe(result: &Value) -> String {
    let mut lines = vec!["mixed-latin: made".to_owned()];
    if let Some(files) = result["files"].as_map() {
        for (part, made) in &files.0 {
            lines.push(format!(
                "  {part}: {} inputs, sha256 {}",
                made["inputs"].as_int().unwrap_or_default(),
                made["sha256"].as_str().unwrap_or_default()
            ));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_and_words_are_split_apart_and_typed() {
        let frames = frames(
            "frame\tslot\treading\tsurface\na\tnoun\t{}のせっていをかえる\t{}の設定を変える\n\
             b\tnoun\tきのう{}をみた\t昨日{}を見た\nc\tverb\tさっき{}した\tさっき{}した\n",
        )
        .unwrap();
        let words =
            words("spelling\tslot\nGitHub\tnoun\nAPI\tnoun\nDocker\tnoun\npush\tverb\n").unwrap();
        let made = sentences(&frames[..1], &words, &Keys::default()).unwrap();
        assert_eq!(made.len(), 3);
        let github = made
            .iter()
            .find(|i| i["word"].as_str() == Some("GitHub"))
            .unwrap();
        assert_eq!(github["keys"].as_str(), Some("githubnosetteiwokaeru"));
        assert_eq!(github["surface"].as_str(), Some("GitHubの設定を変える"));
        assert_eq!(
            github["typed_surface"].as_str(),
            Some("githubの設定を変える")
        );
        let (first, rest) = split(&words, |w| w.spelling.clone(), |w| w.slot.clone());
        assert_eq!((first.len(), rest.len()), (3, 1));
        assert!(super::frames("frame\tslot\treading\tsurface\na\tnoun\tの設定\t{}\n").is_err());
        assert!(super::words("spelling\tslot\nC++\tnoun\n").is_err());
        let forms = forms("form\tkeys\nhost\t{}.example.org\n").unwrap();
        let made = protected(&forms, &words[..1]);
        assert_eq!(made[0]["keys"].as_str(), Some("github.example.org"));
    }
}
