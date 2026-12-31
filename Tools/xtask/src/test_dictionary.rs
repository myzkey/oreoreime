//! A dictionary and models of a few made-up entries, for tests on any system. No
//! licensed data is needed, and nothing here says how good conversion is.
use crate::failure::Result;
use crate::files;
use crate::options::Options;
use std::collections::BTreeMap;
use std::path::Path;

const WORDS: [(&str, &str, f64); 17] = [
    ("きょう", "今日", 1.0),
    ("きょう", "京", 4.0),
    ("きょう", "教", 5.0),
    ("は", "は", 0.1),
    ("は", "葉", 3.0),
    ("は", "歯", 3.5),
    ("あめ", "雨", 1.0),
    ("あめ", "飴", 2.0),
    ("です", "です", 0.2),
    ("ほし", "星", 1.0),
    ("かんじ", "漢字", 1.0),
    ("かんじ", "感じ", 1.2),
    // Of two characters, as macOS writes file names.
    ("か\u{3099}", "が", 0.5),
    ("あ", "亜", 6.0),
    ("め", "目", 2.5),
    ("き", "木", 2.0),
    ("き", "𠮷", 7.0),
];

pub fn run(arguments: &[String]) -> Result<()> {
    let options = Options::parse(arguments, &[], &[], 1)?;
    make(Path::new(&options.rest[0]))
}

pub fn make(directory: &Path) -> Result<()> {
    if directory.symlink_metadata().is_ok() {
        return Err(format!("{}: exists already", directory.display()).into());
    }
    files::create_directory(directory)?;
    files::write(
        &directory.join("manifest.json"),
        "{\"external_engine_assets_used\": false}",
    )?;
    files::write(&directory.join("matrix.bin"), matrix())?;
    sqlite::make(&directory.join("lexicon.sqlite3"), &lexicon())?;
    files::write(&directory.join("context.bin"), characters())?;
    files::write(&directory.join("words.bin"), counts())
}

fn matrix() -> Vec<u8> {
    [2_u16, 2, 0, 350, 700, 140]
        .iter()
        .flat_map(|number| number.to_le_bytes())
        .collect()
}

fn lexicon() -> String {
    let rows: Vec<String> = WORDS
        .iter()
        .enumerate()
        .map(|(number, (reading, surface, cost))| {
            let (side, id) = (number % 2, number + 1);
            format!("('{reading}','{surface}',{side},{side},{cost:?},0.0,{id})")
        })
        .collect();
    format!(
        "BEGIN; CREATE TABLE lexicon(reading TEXT,surface TEXT,left_id INT,right_id INT,lexical REAL,prior REAL,word_id INT,\
         PRIMARY KEY(reading,surface,left_id,right_id)) WITHOUT ROWID; INSERT INTO lexicon VALUES{}; COMMIT;",
        rows.join(",")
    )
}

/// Costs of characters, of pairs and of triples; 0 is the end of the text.
fn characters() -> Vec<u8> {
    let key = |text: &str| text.chars().fold(0_u64, |key, c| key << 21 | u64::from(c));
    let mut single = BTreeMap::from([(0, 2.0_f32)]);
    for (number, character) in "雨はの今日です".chars().enumerate() {
        single.insert(u64::from(character), 3.0 + number as f32 / 4.0);
    }
    let pairs = [("今日", 0.3), ("日は", 0.8), ("は雨", 1.5)].map(|(text, cost)| (key(text), cost));
    let tables = [single, pairs.into(), BTreeMap::from([(key("今日は"), 0.4)])];
    let mut bytes = b"ORELM3\0\0".to_vec();
    for table in &tables {
        bytes.extend((table.len() as u32).to_le_bytes());
    }
    bytes.extend(9.0_f64.to_le_bytes());
    for (key, cost) in tables.iter().flatten() {
        bytes.extend(key.to_le_bytes());
        bytes.extend(cost.to_le_bytes());
    }
    bytes
}

/// How often each word was seen, and how often two together: 今日 and 雨.
fn counts() -> Vec<u8> {
    let rain = WORDS.iter().position(|word| word.1 == "雨");
    let rain = rain.expect("雨 is in the list") as u64 + 1;
    let mut bytes = b"OREWORD5".to_vec();
    let mut add = |number: u32| bytes.extend(number.to_le_bytes());
    add(WORDS.len() as u32 + 1);
    add(1);
    add(0);
    (0..WORDS.len() as u32).for_each(|number| add(50 + number));
    bytes.extend((1 << 32 | rain).to_le_bytes());
    bytes.extend(30_u32.to_le_bytes());
    bytes
}

/// The one call that is needed of the SQLite that these systems bring with them.
#[cfg(any(target_os = "macos", windows))]
mod sqlite {
    use crate::failure::{Failure, Result};
    use crate::files;
    use std::ffi::{c_char, c_int, c_void, CString};
    use std::path::Path;
    use std::ptr::{null, null_mut};

    #[cfg_attr(windows, link(name = "winsqlite3"))]
    #[cfg_attr(not(windows), link(name = "sqlite3"))]
    extern "C" {
        fn sqlite3_open(path: *const c_char, database: *mut *mut c_void) -> c_int;
        fn sqlite3_close(database: *mut c_void) -> c_int;
        fn sqlite3_exec(
            database: *mut c_void,
            sql: *const c_char,
            row: *const c_void,
            context: *mut c_void,
            message: *mut *mut c_char,
        ) -> c_int;
    }

    /// Runs the statements on a new database.
    pub fn make(path: &Path, sql: &str) -> Result<()> {
        let text = |text: String| CString::new(text).map_err(|e| Failure::from(e.to_string()));
        let (name, sql) = (text(files::path_text(path)?)?, text(sql.into())?);
        let mut database = null_mut();
        // SAFETY: both texts end with a zero and outlive the calls, and what was
        // opened is closed once, whether opening it succeeded or not.
        let codes = unsafe {
            let opened = sqlite3_open(name.as_ptr(), &mut database);
            let done = match opened {
                0 => sqlite3_exec(database, sql.as_ptr(), null(), null_mut(), null_mut()),
                _ => 0,
            };
            [opened, done, sqlite3_close(database)]
        };
        if codes == [0; 3] {
            Ok(())
        } else {
            Err(format!("{}: SQLite failed: {codes:?}", path.display()).into())
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod sqlite {
    pub fn make(_: &std::path::Path, _: &str) -> crate::failure::Result<()> {
        Err("The test dictionary is made only on macOS and Windows".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_models_have_the_sizes_that_they_name() {
        assert_eq!(matrix().len(), 4 + 4 * 2);
        assert_eq!(characters().len(), 8 + 3 * 4 + 8 + (8 + 3 + 1) * 12);
        assert_eq!(counts().len(), 16 + 18 * 4 + 12);
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_dictionary_is_made_once() {
        let folder = crate::testing::Folder::new();
        let path = folder.path("a/b");
        make(&path).unwrap();
        assert!(files::read_bytes(&path.join("lexicon.sqlite3"))
            .unwrap()
            .starts_with(b"SQLite format 3\0"));
        assert!(make(&path).is_err());
        assert!(sqlite::make(&path.join("none/a"), "").is_err());
        assert!(sqlite::make(&path.join("a"), "nonsense").is_err());
    }
}
