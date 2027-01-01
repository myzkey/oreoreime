//! Reads the corpora that `Data/quality/dataset-sources.json` names. Files are
//! compared with the hashes there before anything in them is looked at, and only
//! the text is taken: who said it, when, and what is known of them is not read.
use super::{plan::Source, text, wiki};
use crate::{
    error::{refused, Error, Result},
    json, paths,
};
use oreoreime_core::sha256;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::Path,
};

/// One text of a corpus.
pub struct Record {
    /// Where it is, so that it can be found again: `ami/IS1004a/22`.
    pub id: String,
    /// What belongs together: a conversation, an article, a mail, an entry.
    pub group: String,
    /// Things that groups share, such as the team of several meetings.
    pub shared: Option<String>,
    pub text: String,
    /// The reading, if people wrote it down.
    pub reading: Option<String>,
    /// A technical term, by the dictionary it is from.
    pub term: bool,
}

impl Record {
    fn new(source: &Source, group: &str, place: &str, text: &str) -> Self {
        let group = format!("{}/{group}", source.id);
        let id = if place.is_empty() {
            group.clone()
        } else {
            format!("{group}/{place}")
        };
        Self {
            id,
            group,
            shared: None,
            text: text.into(),
            reading: None,
            term: false,
        }
    }
}

/// The bytes of a file of the source, if they are those that were written down.
fn verified(folder: &Path, name: &str, expected: &str) -> Result<Vec<u8>> {
    let bytes = paths::read(&folder.join(name))?;
    if sha256::hex(&bytes) != expected {
        return refused(format!(
            "{name}: not the file that dataset-sources.json names"
        ));
    }
    Ok(bytes)
}

/// A folder of many files has one hash: of the list of their names and hashes.
fn verified_folder(folder: &Path, name: &str, expected: &str) -> Result<Vec<(String, Vec<u8>)>> {
    let place = folder.join(name);
    let entries =
        std::fs::read_dir(&place).map_err(|_| Error::Refused(format!("{name}: no such folder")))?;
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.ends_with(".json"))
        .collect();
    names.sort();
    let (mut list, mut files) = (String::new(), Vec::new());
    for file in names {
        let bytes = paths::read(&place.join(&file))?;
        list += &format!("{}  {file}\n", sha256::hex(&bytes));
        files.push((file, bytes));
    }
    let found = sha256::hex(list.as_bytes());
    if found != expected {
        return refused(format!(
            "{name}: not the files that dataset-sources.json names ({found})"
        ));
    }
    Ok(files)
}

/// `root` holds what the project wrote itself, `corpora` what was downloaded.
pub fn read(source: &Source, root: &Path, corpora: &Path) -> Result<Vec<Record>> {
    let folder = if source.own { root } else { corpora };
    if source.format == "real-persona-chat" {
        let file = &source.files[0];
        return real_persona_chat(source, &verified_folder(folder, &file.file, &file.sha256)?);
    }
    let mut files = Vec::new();
    for file in &source.files {
        files.push(verified(folder, &file.file, &file.sha256)?);
    }
    let texts = || -> Result<Vec<&str>> {
        let text = |bytes| {
            std::str::from_utf8(bytes)
                .map(|text: &str| text.trim_start_matches('\u{feff}'))
                .map_err(|_| Error::Refused(format!("{}: not UTF-8", source.id)))
        };
        files.iter().map(|bytes| text(bytes.as_slice())).collect()
    };
    let found = match source.format.as_str() {
        "jmultiwoz" => jmultiwoz(source, &files[0])?,
        "ami" => ami(source, &files)?,
        "massive" => massive(source, texts()?[0])?,
        "ruby" => ruby(source, &texts()?)?,
        "lines" => lines(source, texts()?[0]),
        "ntrex" => ntrex(source, &texts()?)?,
        "conllu" => conllu(source, &texts()?),
        "wiki" => {
            let pages = wiki::pages(texts()?[0])?;
            // Without a year, a page may be of any time.
            let recent = |page: &&wiki::Page| {
                source
                    .since
                    .is_none_or(|since| page.year.is_some_and(|year| year >= since))
            };
            pages
                .iter()
                .filter(recent)
                .map(|page| Record::new(source, &page.id, "", &page.text))
                .collect()
        }
        "mail" => mail(source, texts()?[0])?,
        "lexemes" => lexemes(source, &files)?,
        // They need to know which words the other corpora use.
        "jmdict" | "jmnedict" => Vec::new(),
        other => return refused(format!("{}: no importer for {other}", source.id)),
    };
    if found.is_empty() && !is_dictionary(source) {
        return refused(format!("{}: nothing was found in it", source.id));
    }
    Ok(found)
}

pub fn is_dictionary(source: &Source) -> bool {
    matches!(source.format.as_str(), "jmdict" | "jmnedict")
}

/// Words alone, not sentences: a word is not new because it is not in Wikipedia.
pub fn is_word_list(source: &Source) -> bool {
    is_dictionary(source) || source.format == "lexemes"
}

#[derive(Deserialize)]
struct Chat {
    dialogue_id: u64,
    utterances: Vec<ChatLine>,
}
/// Only these two: not who spoke, nor when.
#[derive(Deserialize)]
struct ChatLine {
    utterance_id: u64,
    text: String,
}

fn real_persona_chat(source: &Source, files: &[(String, Vec<u8>)]) -> Result<Vec<Record>> {
    let mut found = Vec::new();
    for (name, bytes) in files {
        let chat: Chat = json::parse(bytes, name)?;
        found.extend(chat.utterances.iter().map(|line| {
            let group = chat.dialogue_id.to_string();
            Record::new(source, &group, &line.utterance_id.to_string(), &line.text)
        }));
    }
    Ok(found)
}

#[derive(Deserialize)]
struct Task {
    turns: Vec<Turn>,
}
#[derive(Deserialize)]
struct Turn {
    turn_id: u64,
    utterance: String,
}

fn jmultiwoz(source: &Source, bytes: &[u8]) -> Result<Vec<Record>> {
    let tasks: BTreeMap<String, Task> = json::parse(bytes, &source.id)?;
    let records = tasks.iter().flat_map(|(name, task)| {
        let name = name.trim_start_matches("dialogue_");
        let turns = task.turns.iter();
        turns.map(move |turn| Record::new(source, name, &turn.turn_id.to_string(), &turn.utterance))
    });
    Ok(records.collect())
}

#[derive(Deserialize)]
struct Meeting {
    id: String,
    conversation: Vec<Said>,
}
#[derive(Deserialize)]
struct Said {
    no: u64,
    ja_sentence: String,
}

fn ami(source: &Source, files: &[Vec<u8>]) -> Result<Vec<Record>> {
    let mut found = Vec::new();
    for bytes in files {
        let meetings: Vec<Meeting> = json::parse(bytes, &source.id)?;
        for meeting in &meetings {
            // IS1004a to IS1004d: one team, one product.
            let team = meeting
                .id
                .trim_end_matches(|c: char| c.is_ascii_lowercase());
            for said in &meeting.conversation {
                let place = said.no.to_string();
                let mut record = Record::new(source, &meeting.id, &place, &said.ja_sentence);
                record.shared = Some(format!("team {team}"));
                found.push(record);
            }
        }
    }
    Ok(found)
}

#[derive(Deserialize)]
struct Command {
    id: String,
    utt: String,
}

fn massive(source: &Source, text: &str) -> Result<Vec<Record>> {
    let read = |line: &str| json::parse::<Command>(line.as_bytes(), &source.id);
    let made = |c: Command| Record::new(source, &c.id, "", &c.utt);
    text.lines().map(|line| read(line).map(made)).collect()
}

/// `NAME:漢字(かんじ)かな,カンジカナ`. The kana in brackets are the reading; what
/// follows the comma is how it is said, which writes は as ワ and is not used.
fn ruby(source: &Source, texts: &[&str]) -> Result<Vec<Record>> {
    let mut found = Vec::new();
    for line in texts
        .iter()
        .flat_map(|text| text.lines())
        .filter(|line| !line.is_empty())
    {
        let parts = line
            .split_once(':')
            .and_then(|(n, rest)| Some((n, rest.rsplit_once(',')?.0)));
        let Some((name, marked)) = parts else {
            return refused(format!("{}: a line of another form", source.id));
        };
        let (written, reading) = read_ruby(marked);
        let mut record = Record::new(source, name, "", &written);
        record.reading = Some(reading);
        found.push(record);
    }
    Ok(found)
}

fn read_ruby(marked: &str) -> (String, String) {
    let (mut written, mut reading) = (String::new(), String::new());
    let mut rest = marked;
    while let Some((before, after)) = rest.split_once('(') {
        let Some((kana, after)) = after.split_once(')') else {
            break;
        };
        written.push_str(before);
        // What is not kana before the bracket is what it reads.
        let base = before.trim_end_matches(|c: char| text::is_kanji(c) || c == 'ヶ' || c == '〇');
        reading.push_str(base);
        reading.push_str(kana);
        rest = after;
    }
    written.push_str(rest);
    reading.push_str(rest);
    (written, reading)
}

fn lines(source: &Source, text: &str) -> Vec<Record> {
    let numbered = text
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty());
    numbered
        .map(|(n, line)| Record::new(source, &(n + 1).to_string(), "", line))
        .collect()
}

fn ntrex(source: &Source, texts: &[&str]) -> Result<Vec<Record>> {
    let [text, documents] = texts else {
        return refused(format!("{}: needs the text and the documents", source.id));
    };
    if text.lines().count() != documents.lines().count() {
        return refused(format!("{}: not a document for each line", source.id));
    }
    let both = text.lines().zip(documents.lines()).enumerate();
    let made = both.map(|(n, (line, document))| {
        Record::new(source, document.trim(), &(n + 1).to_string(), line)
    });
    Ok(made.collect())
}

fn conllu(source: &Source, texts: &[&str]) -> Vec<Record> {
    let (mut found, mut id) = (Vec::new(), "");
    for line in texts.iter().flat_map(|text| text.lines()) {
        if let Some(name) = line.strip_prefix("# sent_id = ") {
            id = name;
        } else if let Some(text) = line.strip_prefix("# text = ") {
            found.push(Record::new(source, id, "", text));
        }
    }
    found
}

/// Written for this project by a model: the mail, a sentence of it, its reading.
fn mail(source: &Source, text: &str) -> Result<Vec<Record>> {
    let mut found = Vec::new();
    for (n, line) in text.lines().enumerate().skip(1) {
        let fields: Vec<&str> = line.split('\t').collect();
        let [mail, written, reading] = fields[..] else {
            return refused(format!(
                "{}: line {} has not three fields",
                source.id,
                n + 1
            ));
        };
        let mut record = Record::new(source, mail, &(n + 1).to_string(), written);
        record.reading = Some(reading.into());
        found.push(record);
    }
    Ok(found)
}

#[derive(Deserialize)]
struct Dictionary<T> {
    words: Vec<T>,
}
#[derive(Deserialize)]
struct Form {
    text: String,
    #[serde(default)]
    common: bool,
}
#[derive(Deserialize)]
struct Word {
    id: String,
    kanji: Vec<Form>,
    kana: Vec<Form>,
    sense: Vec<Sense>,
}
#[derive(Deserialize)]
struct Sense {
    #[serde(default)]
    field: Vec<String>,
    #[serde(default)]
    misc: Vec<String>,
}
#[derive(Deserialize)]
struct Name {
    id: String,
    kanji: Vec<Form>,
    kana: Vec<Form>,
    translation: Vec<Translation>,
}
#[derive(Deserialize)]
struct Translation {
    #[serde(rename = "type", default)]
    kinds: Vec<String>,
}

/// Names of particular people, and given names, are left out.
const NAMES: [&str; 8] = [
    "place",
    "station",
    "organization",
    "company",
    "product",
    "work",
    "surname",
    "group",
];
const LONGEST_WORD: usize = 14;

struct Entry {
    record: Record,
    surface: String,
    reading: String,
    /// In general use by the dictionary itself; others only count where the
    /// corpora use them.
    common: bool,
}

/// Words and names with the reading that the dictionaries give. Only those with one
/// reading and, of its reading, one spelling, so that there is one right answer.
pub fn dictionaries<'a>(
    sources: &[&Source],
    corpora: &Path,
    texts: impl Iterator<Item = &'a str>,
) -> Result<Vec<Record>> {
    let mut entries = Vec::new();
    for source in sources {
        let bytes = verified(corpora, &source.files[0].file, &source.files[0].sha256)?;
        if source.format == "jmdict" {
            let read: Dictionary<Word> = json::parse(&bytes, &source.id)?;
            entries.extend(read.words.iter().filter_map(|word| of_word(source, word)));
        } else {
            let read: Dictionary<Name> = json::parse(&bytes, &source.id)?;
            entries.extend(read.words.iter().filter_map(|name| of_name(source, name)));
        }
    }
    let wanted: HashSet<&str> = entries
        .iter()
        .filter(|e| !e.common)
        .map(|e| e.surface.as_str())
        .collect();
    let used = used(&wanted, texts);
    let used: HashSet<String> = used.into_iter().map(str::to_owned).collect();
    let (mut readings, mut spellings) = (
        HashMap::<String, BTreeSet<String>>::new(),
        HashMap::<String, BTreeSet<String>>::new(),
    );
    for entry in &entries {
        // Any other reading makes a spelling doubtful; a spelling only competes
        // for a reading when it is in use.
        readings
            .entry(entry.surface.clone())
            .or_default()
            .insert(entry.reading.clone());
        if entry.common || used.contains(&entry.surface) {
            let key = text::skeleton(&entry.reading);
            spellings
                .entry(key)
                .or_default()
                .insert(entry.surface.clone());
        }
    }
    let one = |entry: &Entry| {
        (entry.common || used.contains(&entry.surface))
            && readings[&entry.surface].len() == 1
            && spellings[&text::skeleton(&entry.reading)].len() == 1
    };
    let mut seen = HashSet::new();
    let kept = entries
        .into_iter()
        .filter(|entry| one(entry) && seen.insert(entry.surface.clone()));
    Ok(kept.map(|entry| entry.record).collect())
}

fn entry(source: &Source, id: &str, surface: &str, kana: &str, common: bool) -> Option<Entry> {
    let (surface, reading) = (text::tidy(surface), text::hiragana(&text::tidy(kana)));
    let length = surface.chars().count();
    if !(2..=LONGEST_WORD).contains(&length) || !reading.chars().all(text::is_hiragana) {
        return None;
    }
    let mut record = Record::new(source, id, "", &surface);
    record.reading = Some(reading.clone());
    Some(Entry {
        record,
        surface,
        reading,
        common,
    })
}

fn of_word(source: &Source, word: &Word) -> Option<Entry> {
    let term = word.sense.iter().any(|sense| !sense.field.is_empty());
    if word.sense.iter().any(|s| {
        s.misc
            .iter()
            .any(|m| matches!(m.as_str(), "vulg" | "derog" | "X"))
    }) {
        return None;
    }
    let usually_kana = word.sense.first()?.misc.iter().any(|misc| misc == "uk");
    let chosen = |forms: &[Form]| -> Option<(String, bool)> {
        let common: Vec<&Form> = forms.iter().filter(|form| form.common).collect();
        match (common.as_slice(), forms) {
            ([one], _) => Some((one.text.clone(), true)),
            ([], [one]) => Some((one.text.clone(), false)),
            _ => None,
        }
    };
    let (kana, common_kana) = chosen(&word.kana)?;
    let (surface, common) = if word.kanji.is_empty() {
        (kana.clone(), common_kana)
    } else if usually_kana {
        return None;
    } else {
        chosen(&word.kanji)?
    };
    // Words of hiragana alone ask nothing of a conversion.
    if surface.chars().all(text::is_hiragana) || (!common && !term) {
        return None;
    }
    let mut made = entry(source, &word.id, &surface, &kana, common)?;
    made.record.term = term && !common;
    Some(made)
}

fn of_name(source: &Source, name: &Name) -> Option<Entry> {
    let kinds: Vec<&str> = name
        .translation
        .iter()
        .flat_map(|t| t.kinds.iter().map(String::as_str))
        .collect();
    if kinds.is_empty() || !kinds.iter().all(|kind| NAMES.contains(kind)) {
        return None;
    }
    let ([kanji], [kana]) = (name.kanji.as_slice(), name.kana.as_slice()) else {
        return None;
    };
    entry(source, &name.id, &kanji.text, &kana.text, false)
}

/// A lexeme of Wikidata, as a line of its dump has it: only what is read here.
#[derive(Deserialize)]
struct Lexeme {
    id: String,
    language: String,
    #[serde(rename = "lexicalCategory")]
    category: String,
    lemmas: BTreeMap<String, Lemma>,
    #[serde(default)]
    claims: serde_json::Value,
}
#[derive(Deserialize)]
struct Lemma {
    value: String,
}

/// Japanese.
const JAPANESE: &str = "Q5287";
/// Proper noun.
const PROPER_NOUN: &str = "Q147276";
/// What a lexeme is (P31) that makes it a name: family, given and other names of
/// people; of places, countries, settlements, cities, prefectures and stars; of
/// peoples, organisations and trademarks.
const NAMED: [&str; 17] = [
    "Q101352",
    "Q202444",
    "Q12308941",
    "Q11879590",
    "Q3409032",
    "Q10856962",
    "Q7884789",
    "Q11420631",
    "Q1292091",
    "Q65208402",
    "Q4135718",
    "Q117352755",
    "Q752078",
    "Q1137656",
    "Q60596982",
    "Q167270",
    "Q82799",
];

impl Lexeme {
    fn lemma(&self, script: &str) -> Option<String> {
        self.lemmas
            .get(script)
            .map(|lemma| text::tidy(&lemma.value))
    }

    fn named(&self) -> bool {
        let kinds = self.claims["P31"].as_array().into_iter().flatten();
        let mut ids =
            kinds.filter_map(|claim| claim["mainsnak"]["datavalue"]["value"]["id"].as_str());
        self.category == PROPER_NOUN || ids.any(|id| NAMED.contains(&id))
    }
}

/// Japanese lexemes of Wikidata with the reading in hiragana that people gave them
/// (`ja-hira`), as words with one right answer. Names are left out. A spelling with
/// another reading, and a reading with another spelling, either here or among the
/// words in general use of JMdict, would make the answer doubtful: such a lexeme is
/// left out too. Nothing of JMdict becomes an input.
fn lexemes(source: &Source, files: &[Vec<u8>]) -> Result<Vec<Record>> {
    let [lexemes, jmdict] = files else {
        return refused(format!("{}: needs the lexemes and JMdict", source.id));
    };
    let text = std::str::from_utf8(lexemes)
        .map_err(|_| Error::Refused(format!("{}: not UTF-8", source.id)))?;
    let mut all = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_end_matches(',');
        if matches!(line, "" | "[" | "]") {
            continue;
        }
        let lexeme: Lexeme = json::parse(line.as_bytes(), &source.id)?;
        if lexeme.language == JAPANESE {
            all.push(lexeme);
        }
    }
    let (mut readings, mut spellings) = (
        HashMap::<String, BTreeSet<String>>::new(),
        HashMap::<String, BTreeSet<String>>::new(),
    );
    let pairs = all.iter().filter_map(|lexeme| {
        let surface = lexeme.lemma("ja")?;
        Some((lexeme, surface, text::hiragana(&lexeme.lemma("ja-hira")?)))
    });
    let pairs: Vec<(&Lexeme, String, String)> = pairs.collect();
    for (_, surface, reading) in &pairs {
        readings
            .entry(surface.clone())
            .or_default()
            .insert(reading.clone());
        spellings
            .entry(text::skeleton(reading))
            .or_default()
            .insert(surface.clone());
    }
    let dictionary: Dictionary<Word> = json::parse(jmdict, &source.id)?;
    for word in &dictionary.words {
        let kanji = word.kanji.iter().filter(|form| form.common);
        let kanji: Vec<String> = kanji.map(|form| text::tidy(&form.text)).collect();
        let usually_kana = word
            .sense
            .first()
            .is_some_and(|sense| sense.misc.iter().any(|misc| misc == "uk"));
        for kana in &word.kana {
            let found = spellings
                .entry(text::skeleton(&text::hiragana(&text::tidy(&kana.text))))
                .or_default();
            found.extend(kanji.iter().cloned());
            if kana.common && (word.kanji.is_empty() || usually_kana) {
                found.insert(text::tidy(&kana.text));
            }
        }
    }
    let mut kept = Vec::new();
    for (lexeme, surface, reading) in pairs {
        let length = surface.chars().count();
        let one = readings[&surface].len() == 1
            && spellings[&text::skeleton(&reading)].len() == 1
            && (2..=LONGEST_WORD).contains(&length)
            && reading.chars().all(text::is_hiragana)
            // Words of hiragana alone ask nothing of a conversion.
            && !surface.chars().all(text::is_hiragana);
        if one && !lexeme.named() {
            let mut record = Record::new(source, &lexeme.id, "", &surface);
            record.reading = Some(reading);
            kept.push(record);
        }
    }
    Ok(kept)
}

/// Those of `wanted` that the texts contain.
fn used<'w, 'a>(
    wanted: &HashSet<&'w str>,
    texts: impl Iterator<Item = &'a str>,
) -> HashSet<&'w str> {
    let mut found = HashSet::new();
    for text in texts {
        let mut ends: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
        ends.push(text.len());
        for start in 0..ends.len() {
            let last = (start + LONGEST_WORD + 1).min(ends.len());
            for end in (start + 2)..last {
                if let Some(word) = wanted.get(&text[ends[start]..ends[end]]) {
                    found.insert(*word);
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::plan::tests::source;

    #[test]
    fn the_reading_is_in_the_brackets() {
        let made = ruby(
            &source("rohan", "ruby"),
            &["A_1:流(なが)し斬(ぎ)りがデバフ、他者(たしゃ)へ。,ナガシ"],
        )
        .unwrap();
        assert_eq!(made[0].text, "流し斬りがデバフ、他者へ。");
        assert_eq!(
            made[0].reading.as_deref(),
            Some("ながしぎりがデバフ、たしゃへ。")
        );
        assert_eq!(made[0].id, "rohan/A_1");
    }

    #[test]
    fn who_spoke_is_not_read() {
        let chat = br#"{"dialogue_id": 5, "interlocutors": ["AA", "BB"], "utterances": [
            {"utterance_id": 0, "interlocutor_id": "AA", "text": "\u3053\u3093", "timestamp": "2022"}]}"#;
        let made = real_persona_chat(
            &source("rpc", "real-persona-chat"),
            &[("5.json".into(), chat.to_vec())],
        )
        .unwrap();
        assert_eq!(
            (
                made[0].id.as_str(),
                made[0].group.as_str(),
                made[0].text.as_str()
            ),
            ("rpc/5/0", "rpc/5", "こん")
        );
    }

    #[test]
    fn meetings_of_a_team_are_shared() {
        let file = br#"[{"id": "IS1004a", "conversation": [{"no": 1, "speaker": "A", "ja_sentence": "x"}]}]"#;
        let made = ami(&source("ami", "ami"), &[file.to_vec()]).unwrap();
        assert_eq!(made[0].shared.as_deref(), Some("team IS1004"));
    }

    #[test]
    fn words_are_kept_with_one_right_answer() {
        let form = |text: &str, common| Form {
            text: text.into(),
            common,
        };
        let word = |id: &str, kanji: &str, kana: &str, common, field: &[&str]| Word {
            id: id.into(),
            kanji: vec![form(kanji, common)],
            kana: vec![form(kana, common)],
            sense: vec![Sense {
                field: field.iter().map(|f| f.to_string()).collect(),
                misc: vec![],
            }],
        };
        let source = source("jmdict", "jmdict");
        assert!(of_word(&source, &word("1", "公園", "こうえん", true, &[])).is_some());
        assert!(of_word(&source, &word("2", "廻廊", "かいろう", false, &[])).is_none());
        assert!(
            of_word(
                &source,
                &word("3", "演算子", "えんざんし", false, &["comp"])
            )
            .unwrap()
            .record
            .term
        );
        assert_eq!(
            used(
                &HashSet::from(["演算子", "公園"]),
                ["この演算子は"].into_iter()
            ),
            HashSet::from(["演算子"])
        );
    }

    #[test]
    fn lexemes_are_kept_with_one_right_answer_and_no_name() {
        let lexeme = |id: &str, category: &str, ja: &str, hira: &str, kind: &str| {
            let claims = if kind.is_empty() {
                "{}".to_owned()
            } else {
                format!(
                    r#"{{"P31": [{{"mainsnak": {{"datavalue": {{"value": {{"id": "{kind}"}}}}}}}}]}}"#
                )
            };
            format!(
                r#"{{"type": "lexeme", "id": "{id}", "language": "Q5287", "lexicalCategory": "{category}", "lemmas": {{"ja": {{"language": "ja", "value": "{ja}"}}, "ja-hira": {{"language": "ja-hira", "value": "{hira}"}}}}, "claims": {claims}, "forms": []}},"#
            )
        };
        let lines = [
            "[".to_owned(),
            lexeme("L1", "Q1084", "卵白", "らんぱく", ""),
            lexeme("L2", "Q147276", "富士山", "ふじさん", ""),
            lexeme("L3", "Q1084", "中川", "なかがわ", "Q101352"),
            // Another spelling in general use, in JMdict.
            lexeme("L4", "Q1084", "公園", "こうえん", ""),
            // Two readings of one spelling.
            lexeme("L5", "Q1084", "片言", "かたこと", ""),
            lexeme("L6", "Q1084", "片言", "へんげん", ""),
            lexeme("L7", "Q1084", "くすり", "くすり", ""),
            r#"{"type": "lexeme", "id": "L8", "language": "Q1860", "lexicalCategory": "Q1084", "lemmas": {"ja": {"language": "ja", "value": "卵黄"}, "ja-hira": {"language": "ja-hira", "value": "らんおう"}}, "claims": {}}"#.to_owned(),
            "]".to_owned(),
        ];
        let jmdict = r#"{"words": [
            {"id": "1", "kanji": [{"text": "公演", "common": true}], "kana": [{"text": "こうえん", "common": true}], "sense": [{"misc": []}]},
            {"id": "2", "kanji": [{"text": "卵白", "common": true}], "kana": [{"text": "らんぱく", "common": true}], "sense": [{"misc": []}]}]}"#;
        let made = lexemes(
            &source("lexemes", "lexemes"),
            &[lines.join("\n").into_bytes(), jmdict.as_bytes().to_vec()],
        )
        .unwrap();
        let kept: Vec<(&str, &str, Option<&str>)> = made
            .iter()
            .map(|r| (r.id.as_str(), r.text.as_str(), r.reading.as_deref()))
            .collect();
        assert_eq!(kept, [("lexemes/L1", "卵白", Some("らんぱく"))]);
    }

    #[test]
    fn names_of_people_are_left_out() {
        let name = |kind: &str| Name {
            id: "1".into(),
            kanji: vec![Form {
                text: "山田町".into(),
                common: false,
            }],
            kana: vec![Form {
                text: "やまだまち".into(),
                common: false,
            }],
            translation: vec![Translation {
                kinds: vec![kind.into()],
            }],
        };
        let source = source("jmnedict", "jmnedict");
        assert!(of_name(&source, &name("place")).is_some());
        assert!(
            of_name(&source, &name("person")).is_none() && of_name(&source, &name("fem")).is_none()
        );
    }
}
