//! Builds the dictionary of the engine from UniDic 2025.12 and the frequencies of
//! NWJC. The numbers of the words that a model was made with stay the same when their
//! list is given.
use crate::failure::{Failure, Result};
use crate::options::Options;
use crate::sqlite::{Cell, Database};
use crate::{files, json, zip};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use unicode_normalization::UnicodeNormalization;

// How a line of UniDic is divided is known to the engine already.
#[path = "../../../Packages/CorpusIME/src/morphology/features.rs"]
mod features;

const CONTENT: [&str; 5] = ["名詞", "動詞", "形容詞", "副詞", "形状詞"];
/// The sizes of the header and of one word.
const HEADER: usize = 72;
const TOKEN: usize = 16;
const SCHEMA: &str = "PRAGMA journal_mode=OFF;PRAGMA synchronous=OFF;
      CREATE TABLE lexicon(reading TEXT NOT NULL,surface TEXT NOT NULL,left_id INTEGER NOT NULL,
      right_id INTEGER NOT NULL,lexical REAL NOT NULL,prior REAL NOT NULL,word_id INTEGER NOT NULL,
      PRIMARY KEY(reading,surface,left_id,right_id)) WITHOUT ROWID;
      CREATE TABLE metadata(key TEXT PRIMARY KEY,value TEXT NOT NULL) WITHOUT ROWID;BEGIN;";

pub fn run(root: &Path, arguments: &[String]) -> Result<()> {
    let options = Options::parse(arguments, &["--output", "--seed-vocabulary"], &[], 0)?;
    let output = options.value("--output");
    let output = output.ok_or_else(|| Failure::usage("--output NEW_DIRECTORY is needed"))?;
    let seed = options.value("--seed-vocabulary").map(Path::new);
    make(root, Path::new(output), seed)
}

pub fn make(root: &Path, output: &Path, seed: Option<&Path>) -> Result<()> {
    if output.symlink_metadata().is_ok() {
        return Err(format!("{}: exists already", output.display()).into());
    }
    let sources = json::read(&root.join("Data/sources.lock.json"))?;
    let archive = |name: &str| -> Result<_> {
        let source = &sources[name];
        let path = root
            .join("build/data/raw")
            .join(json::text(source, "file")?);
        if files::sha256(&path)? != json::text(source, "sha256")? {
            return Err(Failure::from(format!(
                "{}: not what is recorded",
                path.display()
            )));
        }
        Ok(path)
    };
    let (unidic, nwjc) = (archive("dictionary")?, archive("frequency")?);
    let vocabulary = match seed {
        Some(path) => serde_json::from_str(&files::read(path)?)?,
        None => vec![String::new()],
    };
    // Under another name until it is whole.
    let name = output.file_name().ok_or("The output has no name")?;
    let part = output.with_file_name(format!("{}.part", name.to_string_lossy()));
    if part.exists() {
        std::fs::remove_dir_all(&part)?;
    }
    let notices = part.join("Licenses");
    files::create_directory(&notices)?;
    for entry in zip::names(&unidic)? {
        if entry == "README.md" || entry.starts_with("license/") && !entry.ends_with('/') {
            let name = entry.rsplit('/').next().unwrap_or(&entry);
            files::write(
                &notices.join(format!("UniDic-{name}")),
                zip::read(&unidic, &entry)?,
            )?;
        }
    }
    let matrix = part.join("matrix.bin");
    zip::unpack(&unidic, "matrix.bin", &matrix)?;
    let shape = Shape::of(&matrix)?;
    let mut found = Found::read(&zip::read(&unidic, "sys.dic")?, &shape)?;
    let words = Words::number(vocabulary, &found);
    let mut frequency = HashMap::new();
    zip::lines(&nwjc, "NWJC-surface-1gram.txt", |line| {
        let wrong = || format!("Unexpected line: {line}");
        let (word, count) = line.rsplit_once('\t').ok_or_else(wrong)?;
        let word: String = word.nfc().collect();
        let count: u64 = count.trim().parse().map_err(|_| wrong())?;
        if words.needed.contains(&word) {
            *frequency.entry(word).or_insert(0) += count;
        }
        Ok(())
    })?;
    let readings = found.store(&part.join("lexicon.sqlite3"), &shape, &words, &frequency)?;
    let write = |name: &str, value: Value| files::write(&part.join(name), json::one_line(&value));
    write("vocabulary.json", json!(words.all))?;
    write("content-lefts.json", json!(found.content))?;
    let grammar = json!({"numbers": found.numbers, "counters": found.counters});
    write("number-grammar.json", grammar)?;
    let old = &sources["frequency"];
    let notice = ["credit", "license", "notice_url"].map(|field| json::text(old, field));
    let mut text = String::new();
    for line in notice {
        text += line?;
        text += "\n";
    }
    text +=
        "Changes: conditional reading/spelling frequency prior, independent dictionary format.\n";
    files::write(&notices.join("NWJC.txt"), text)?;
    let mut artifacts = serde_json::Map::new();
    for path in files::below(&part)? {
        if path.parent() == Some(&part) && path.is_file() {
            let hashed = json!({"sha256": files::sha256(&path)?, "bytes": path.metadata()?.len()});
            artifacts.insert(files::name_in(&part, &path)?, hashed);
        }
    }
    let counts = json!({
        "raw_tokens": found.tokens, "skipped_tokens": found.skipped, "rows": found.records.len(),
        "readings": readings, "actual_surfaces": words.needed.len(),
        "vocabulary_id_slots": words.all.len(),
        "left_contexts": shape.lefts, "right_contexts": shape.rights,
    });
    let manifest = json!({
        "version": 6, "external_engine_assets_used": false,
        "sources": [sources["dictionary"], old],
        "builder_sha256": crate::text::hex(&Sha256::digest(include_bytes!("prepare_dictionary.rs"))),
        "word_id_parent_vocabulary_sha256": seed.map(files::sha256).transpose()?,
        "scoring": "UniDic lexical and connection cost /700; separate NWJC conditional spelling prior; same-reading lemma and ASCII-width alternatives",
        "counts": counts, "artifacts": artifacts,
    });
    files::write(&part.join("manifest.json"), json::indented(&manifest, 2))?;
    std::fs::rename(&part, output)?;
    println!("{counts}");
    Ok(())
}

/// How many contexts the connection costs are for.
struct Shape {
    rights: usize,
    lefts: usize,
}

impl Shape {
    fn of(matrix: &Path) -> Result<Self> {
        let mut head = [0; 4];
        std::io::Read::read_exact(&mut std::fs::File::open(matrix)?, &mut head)?;
        let side = |at| usize::from(u16::from_le_bytes([head[at], head[at + 1]]));
        let found = Self {
            rights: side(0),
            lefts: side(2),
        };
        if matrix.metadata()?.len() != 4 + 2 * (found.rights * found.lefts) as u64 {
            return Err("Matrix shape mismatch".into());
        }
        Ok(found)
    }
}

/// As Python's `str.isspace`, which also counts the separators of files and records.
fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

fn hiragana(text: &str) -> String {
    let hiragana = |c: char| match c {
        'ァ'..='ヶ' => char::from_u32(c as u32 - 96).unwrap_or(c),
        _ => c,
    };
    text.nfc().map(hiragana).collect()
}

/// Full-width letters, figures and marks as ASCII.
fn narrow(text: &str) -> String {
    let narrow = |c: char| match c {
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
        _ => c,
    };
    text.chars().map(narrow).collect()
}

/// Reading, spelling, left and right context.
type Key = (String, String, u16, u16);

/// What is used of the dictionary.
#[derive(Default)]
struct Found {
    /// The lowest cost of each.
    records: BTreeMap<Key, i16>,
    content: BTreeSet<u16>,
    numbers: BTreeSet<u16>,
    counters: BTreeSet<u16>,
    tokens: usize,
    skipped: usize,
}

impl Found {
    fn read(bytes: &[u8], shape: &Shape) -> Result<Self> {
        let header = bytes.get(..HEADER).ok_or("Truncated dictionary")?;
        let number = |at: usize| {
            let bytes = &header[4 * at..4 * at + 4];
            bytes
                .iter()
                .rev()
                .fold(0, |sum, byte| sum << 8 | usize::from(*byte))
        };
        let (version, kind, count) = (number(1), number(2), number(3));
        let (trie, tokens, size) = (number(6), number(7), number(8));
        if (version, kind) != (102, 0)
            || tokens != count * TOKEN
            || !header[40..].starts_with(b"UTF-8")
        {
            return Err("Unsupported binary header".into());
        }
        let (base, start) = (HEADER + trie, HEADER + trie + tokens);
        if start + size != bytes.len() {
            return Err("Truncated dictionary".into());
        }
        let mut found = Self {
            tokens: count,
            ..Self::default()
        };
        for token in bytes[base..start].chunks_exact(TOKEN) {
            let half = |at: usize| u16::from_le_bytes([token[at], token[at + 1]]);
            let offset = u32::from_le_bytes([token[8], token[9], token[10], token[11]]) as usize;
            let (left, right, cost) = (half(0), half(2), half(6) as i16);
            if usize::from(left) >= shape.lefts
                || usize::from(right) >= shape.rights
                || offset >= size
            {
                return Err("Invalid context/feature bounds".into());
            }
            let line = bytes[start + offset..].split(|byte| *byte == 0).next();
            let line = std::str::from_utf8(line.unwrap_or_default());
            let fields = features::split(line.map_err(|_| "A feature is not UTF-8")?);
            found.add(&fields, left, right, cost)?;
        }
        Ok(found)
    }

    fn add(&mut self, fields: &[String], left: u16, right: u16, cost: i16) -> Result<()> {
        if fields.len() != 29 {
            return Err("Unexpected modern UniDic schema".into());
        }
        // The kana as they are written are field 20. Field 9 is how it is said, and
        // field 17 is not what it was in UniDic 2.1.2.
        let (reading, surface) = (hiragana(&fields[20]), fields[8].nfc().collect::<String>());
        let typed = |c: char| matches!(c, 'ぁ'..='ゖ' | 'ー');
        let length = reading.chars().count();
        if surface.is_empty() || !(1..=64).contains(&length) || !reading.chars().all(typed) {
            self.skipped += 1;
            return Ok(());
        }
        let kinds = &fields[..4];
        if CONTENT.contains(&kinds[0].as_str()) {
            self.content.insert(left);
        }
        if kinds.iter().any(|kind| kind == "数詞") {
            self.numbers.insert(left);
        }
        if kinds.iter().any(|kind| kind.contains("助数詞")) {
            self.counters.insert(left);
        }
        let mut spellings = BTreeSet::from([narrow(&surface), surface]);
        if hiragana(&fields[6]) == reading {
            let lemma = fields[7].split('-').next().unwrap_or_default();
            if !["", "*"].contains(&lemma) && !lemma.chars().any(is_space) {
                spellings.insert(narrow(lemma));
            }
        }
        for spelling in spellings {
            let lowest = self.records.entry((reading.clone(), spelling, left, right));
            let lowest = lowest.or_insert(cost);
            *lowest = cost.min(*lowest);
        }
        Ok(())
    }

    /// Writes the words, and says how many readings there are.
    fn store(
        &mut self,
        path: &Path,
        shape: &Shape,
        words: &Words,
        frequency: &HashMap<String, u64>,
    ) -> Result<usize> {
        let count = |surface: &str| frequency.get(surface).copied().unwrap_or(0) + 1;
        let mut sums: HashMap<&str, u64> = HashMap::new();
        let mut last = None;
        for (reading, surface, ..) in self.records.keys() {
            // Each spelling once, whatever its grammar.
            if last.replace((reading, surface)) != Some((reading, surface)) {
                *sums.entry(reading).or_default() += count(surface);
            }
        }
        let database = Database::create(path)?;
        database.run(SCHEMA)?;
        let mut insert = database.statement("INSERT INTO lexicon VALUES (?,?,?,?,?,?,?)")?;
        for ((reading, surface, left, right), cost) in &self.records {
            let prior = (sums[reading.as_str()] as f64 / count(surface) as f64).ln();
            insert.row(&[
                Cell::Text(reading),
                Cell::Text(surface),
                Cell::Whole((*left).into()),
                Cell::Whole((*right).into()),
                Cell::Real(f64::from(*cost) / 700.0),
                Cell::Real(prior),
                Cell::Whole(words.ids[surface] as i64),
            ])?;
        }
        drop(insert);
        let mut insert = database.statement("INSERT INTO metadata VALUES (?,?)")?;
        let (lefts, rights) = (shape.lefts.to_string(), shape.rights.to_string());
        for (key, value) in [
            ("format", "corpus-ime-v6"),
            ("lefts", &lefts),
            ("rights", &rights),
        ] {
            insert.row(&[Cell::Text(key), Cell::Text(value)])?;
        }
        drop(insert);
        database.run("COMMIT;VACUUM")?;
        database.close()?;
        Ok(sums.len())
    }
}

/// Every word with its number: those of before, then the new ones.
struct Words {
    all: Vec<String>,
    ids: HashMap<String, usize>,
    /// Those that this dictionary has.
    needed: BTreeSet<String>,
}

impl Words {
    fn number(mut all: Vec<String>, found: &Found) -> Self {
        let mut ids: HashMap<String, usize> = all.iter().cloned().zip(0..).collect();
        let needed: BTreeSet<String> = found.records.keys().map(|key| key.1.clone()).collect();
        for word in &needed {
            if !ids.contains_key(word) {
                ids.insert(word.clone(), all.len());
                all.push(word.clone());
            }
        }
        Self { all, ids, needed }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::testing::Folder;

    const SHAPE: Shape = Shape {
        rights: 3,
        lefts: 2,
    };

    fn line(reading: &str, said: &str, surface: &str) -> String {
        let mut fields = ["*"; 29];
        (fields[0], fields[1], fields[6], fields[7]) = ("名詞", "普通名詞", reading, surface);
        (fields[8], fields[9], fields[20]) = (surface, said, reading);
        fields.join(",") + "\0"
    }

    fn dictionary(left: u16) -> Vec<u8> {
        let lines = [line("キョウ", "キョー", "今日"), line("エー", "エー", "Ａ")];
        let mut bytes = Vec::new();
        let size = lines.concat().len() as u32;
        for number in [0, 102, 0, 2, 3, 2, 0, 32, size, 0] {
            bytes.extend(u32::to_le_bytes(number));
        }
        bytes.extend(b"UTF-8");
        bytes.resize(HEADER, 0);
        for (left, cost, offset) in [(left, 700_u16, 0), (1, 1400, lines[0].len() as u32)] {
            for half in [left, 2, 0, cost] {
                bytes.extend(half.to_le_bytes());
            }
            bytes.extend(offset.to_le_bytes());
            bytes.extend([0; 4]);
        }
        bytes.extend(lines.concat().as_bytes());
        bytes
    }

    #[test]
    fn a_dictionary_is_built_from_archives() {
        let folder = Folder::new();
        let raw = "build/data/raw";
        let matrix: Vec<u8> = [3_u16, 2, 0, 700, 1400, 2100, 2800, 3500]
            .iter()
            .flat_map(|n| n.to_le_bytes())
            .collect();
        folder.write("u/sys.dic", dictionary(1));
        folder.write("u/matrix.bin", &matrix);
        folder.write("u/README.md", "made up");
        folder.write("u/license/BSD", "a notice");
        folder.write("n/NWJC-surface-1gram.txt", "今日\t100\nＡ\t2\nA\t200\n");
        files::create_directory(&folder.path(raw)).unwrap();
        let mut sources = serde_json::Map::new();
        for (name, from) in [("dictionary", "u"), ("frequency", "n")] {
            let file = folder.path(&format!("{raw}/{name}.zip"));
            let mut zip = std::process::Command::new("zip");
            zip.args(["-qr"])
                .arg(&file)
                .arg(".")
                .current_dir(folder.path(from));
            files::succeed(&mut zip).unwrap();
            sources.insert(
                name.into(),
                json!({
                    "file": format!("{name}.zip"), "sha256": files::sha256(&file).unwrap(),
                    "license": "none", "credit": "nobody", "notice_url": "https://example.invalid",
                }),
            );
        }
        folder.write("Data/sources.lock.json", Value::from(sources).to_string());
        folder.write("before.json", r#"["","今日","unused","A"]"#);
        let (output, before) = (folder.path("out"), folder.path("before.json"));
        make(folder.root(), &output, Some(&before)).unwrap();
        assert!(!folder.path("out.part").exists());
        let words = folder.read("out/vocabulary.json");
        assert_eq!(words, "[\"\", \"今日\", \"unused\", \"A\", \"Ａ\"]\n");
        assert_eq!(folder.read("out/Licenses/UniDic-BSD"), "a notice");
        let manifest = json::read(&folder.path("out/manifest.json")).unwrap();
        assert_eq!(manifest["counts"]["left_contexts"], 2);
        assert_eq!(manifest["counts"]["right_contexts"], 3);
        assert_eq!(manifest["artifacts"].as_object().unwrap().len(), 5);
        let mut sqlite = std::process::Command::new("/usr/bin/sqlite3");
        sqlite.arg(output.join("lexicon.sqlite3"));
        let rows = files::output(sqlite.arg("SELECT * FROM lexicon")).unwrap();
        let rows: Vec<&str> = rows.lines().collect();
        assert_eq!(rows.len(), 3);
        assert!(rows[0].starts_with("えー|A|1|2|2.0|0.014") && rows[0].ends_with("|3"));
        assert!(rows[1].starts_with("えー|Ａ|1|2|2.0|4.2") && rows[1].ends_with("|4"));
        assert_eq!(rows[2], "きょう|今日|1|2|1.0|0.0|1");
        assert!(make(folder.root(), &output, None).is_err());
        // An archive that is not the one that is recorded.
        folder.write("build/data/raw/dictionary.zip", "x");
        assert!(make(folder.root(), &folder.path("other"), None).is_err());
    }

    #[test]
    fn python_counts_more_as_space_than_rust() {
        assert!(is_space('\u{1f}') && is_space('\u{3000}') && !is_space('-'));
    }

    #[test]
    fn contexts_must_be_on_the_right_side_of_the_matrix() {
        assert!(Found::read(&dictionary(1), &SHAPE).is_ok());
        let wrong = Found::read(&dictionary(2), &SHAPE).map(|_| ()).unwrap_err();
        assert!(wrong.message.contains("Invalid context"));
        assert!(Found::read(&dictionary(1)[..90], &SHAPE).is_err());
    }
}
