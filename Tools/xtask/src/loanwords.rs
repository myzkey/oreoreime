//! Makes Data/loanwords.tsv: a reading, then the English words it stands for.
//!
//! UniDic, which the conversion dictionary is built from, records the origin of a
//! loanword (「ヨット-yacht」). Only its words that are English are kept: those in
//! the word list of macOS, in EXTRA, or made of two words of the list. Shortened
//! words (「バスケ」), which do not sound like the whole word, are left out, and so
//! are the names in Data/names.tsv.
//!
//!   cargo xtask prepare-engine-data --download-only
//!   cargo xtask generate-loanwords
use crate::failure::Result;
use crate::options::Options;
use crate::{csv, files, json, kana, zip};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use unicode_normalization::UnicodeNormalization;

const OUTPUT: &str = "Data/loanwords.tsv";
/// Webster's Second, 1934; in the public domain.
const WORDS: &str = "/usr/share/dict/words";
const WORDS_SHA256: &str = "be41ad97963bf8dabedd5871d5d691596175269d540956b0f9965a885c2bbab9";
const MOST: usize = 3;
/// Everyday words younger than the list.
const EXTRA: &str = "\
    aerobics airbag analog animator app audio avatar badminton barcode biotechnology blog blogger \
    bootcamp browser byte cafe camcorder cardigan catalog checklist cinema cliche condom cookie \
    coordinate coordinator cosplay cursor customize cyber database debug decor defragment demo \
    desktop digital disco dopamine download email encoder escalator ethnic extranet facsimile fax \
    firewall flowchart fondue frisbee gigabyte graffiti guerrilla hardcover hologram homepage \
    hyperlink hypertext icon info infographic internet interface intranet jogging juicer karaoke \
    kilobyte kilogram kiosk laptop laser latte leggings malware marshmallow megabyte microprocessor \
    middleware miniskirt modem mozzarella multimedia nanotechnology notebook nylon okay online \
    orientation outsourcing paparazzi pasta percussion pheromone phishing photogenic pilates pixel \
    pizza planning podcast polyester polyurethane programming prosthesis psycho radar refactoring \
    renewable retro robot router salsa scanner screenshot seafood server skateboard skiwear \
    smartphone smog snowboard software sonar spaghetti spyware standby startup stroller stylist \
    sunscreen supercomputer superstar synthesizer telework television trendy triathlon t-shirt \
    unisex update upload vegan video videotape vinyl wearable webcam website widget wiki windsurfing \
    workflow workshop workspace workstation yogurt zombie";
/// Short words that often begin or end a longer one.
const SHORT: &str = "\
    air big box bus car day eye hot ice key low men non off out pay pop sea set sun tea top way web";
/// In the word list, but not what the Japanese word comes from or means.
const DROP: &str = "\
    arbeit kop pao sel ransel these spectre lie norma gom pek capa carta dollar's fuck shit onanie \
    rape niger nigger negro negroid bitch faggot whore das decke gris gras";
/// Letters that are not heard come first.
const CONSONANTS: [(&str, &str); 34] = [
    ("igh", "i"),
    ("ffet", "f"),
    ("quet", "k"),
    ("debut", "db"),
    ("cht", "t"),
    ("tch", "c"),
    ("dge", "j"),
    ("sch", "sk"),
    ("sce", "s"),
    ("sci", "s"),
    ("stle", "sl"),
    ("sten", "sn"),
    ("psy", "s"),
    ("kn", "n"),
    ("gn", "n"),
    ("wr", "r"),
    ("rh", "r"),
    ("bt", "t"),
    ("mb", "m"),
    ("alk", "k"),
    ("alm", "m"),
    ("alf", "f"),
    ("ould", "d"),
    ("ck", "k"),
    ("ch", "c"),
    ("sh", "s"),
    ("th", "s"),
    ("ph", "h"),
    ("wh", "w"),
    ("gh", "g"),
    ("tion", "sn"),
    ("sion", "sn"),
    ("x", "ks"),
    ("q", "k"),
];
const SAME: [&str; 11] = [
    "kcg", "scztj", "tdc", "bvp", "hfw", "lr", "mn", "jgdz", "fp", "wv", "yj",
];
const KANA: &str = "カキクケコガギグゲゴサシスセソザジズゼゾタチツテトダヂヅデドナニヌネノハヒフヘホバビブベボパピプペポマミムメモラリルレロンヴ";
const SOUNDS: &str = "kkkkkgggggssssszjzzztctttdjzddnnnnnhhfhhbbbbbpppppmmmmmrrrrrnv";

pub fn run(root: &Path, arguments: &[String]) -> Result<()> {
    Options::parse(arguments, &[], &[], 0)?;
    let sources = json::read(&root.join("Data/sources.lock.json"))?;
    let source = &sources["dictionary"];
    let archive = root
        .join("build/data/raw")
        .join(json::text(source, "file")?);
    if files::sha256(&archive)? != json::text(source, "sha256")? {
        return Err(format!(
            "{}: not the archive in sources.lock.json",
            archive.display()
        )
        .into());
    }
    if files::sha256(Path::new(WORDS))? != WORDS_SHA256 {
        return Err(format!("{WORDS} has changed; review the result before accepting it").into());
    }
    let words = files::read(Path::new(WORDS))?;
    let english = English::new(words.split_whitespace());
    let list = files::read(&root.join("Data/names.tsv"))?;
    let names = names(&list);
    let result = table(
        &features(&zip::read(&archive, "sys.dic")?)?,
        &english,
        &names,
    )?;
    let count = result.lines().count();
    if count < 10_000 {
        return Err("Too few words; the format may have changed".into());
    }
    files::write(&root.join(OUTPUT), &result)?;
    println!("{OUTPUT}: {count} readings, {} bytes", result.len());
    Ok(())
}

/// The names of each reading, in lowercase.
fn names(text: &str) -> HashMap<&str, HashSet<String>> {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('\t'))
        .map(|(reading, names)| (reading, names.split('\t').map(str::to_lowercase).collect()))
        .collect()
}

/// The features of the words that may be loanwords, and their costs.
fn features(dictionary: &[u8]) -> Result<Vec<(Vec<String>, i16)>> {
    const CUT: &str = "The dictionary is cut short";
    let number = |at: usize| -> Result<usize> {
        let bytes = dictionary.get(at..at + 4).ok_or(CUT)?;
        Ok(u32::from_le_bytes(bytes.try_into().expect("four bytes")) as usize)
    };
    if number(4)? != 102
        || !dictionary
            .get(40..72)
            .is_some_and(|c| c.starts_with(b"UTF-8"))
    {
        return Err("Unsupported dictionary format".into());
    }
    let entries = 72 + number(24)?;
    let texts = entries + number(28)?;
    let mut found = Vec::new();
    for entry in (entries..).step_by(16).take(number(12)?) {
        let cost = dictionary.get(entry + 6..entry + 8).ok_or(CUT)?;
        let cost = i16::from_le_bytes(cost.try_into().expect("two bytes"));
        let text = dictionary.get(texts + number(entry + 8)?..).ok_or(CUT)?;
        let line = text.split(|byte| *byte == 0).next().unwrap_or_default();
        let line = std::str::from_utf8(line).map_err(|error| error.to_string())?;
        if line.contains('外') {
            found.extend(csv::rows(line)?.pop().map(|fields| (fields, cost)));
        }
    }
    Ok(found)
}

fn table(
    features: &[(Vec<String>, i16)],
    english: &English,
    names: &HashMap<&str, HashSet<String>>,
) -> Result<String> {
    let pattern = |text: &str| Regex::new(text).expect("a valid pattern");
    let (note, spelled) = (pattern("[（(].*"), pattern(r"^[A-Za-z][A-Za-z' \-]*$"));
    // Sorted by bytes, which is how the table is searched.
    let mut found: BTreeMap<String, BTreeMap<String, i16>> = BTreeMap::new();
    for (fields, cost) in features {
        let field = |number: usize| -> Result<&str> {
            let field = fields.get(number).map(String::as_str);
            field.ok_or_else(|| format!("Too few features: {fields:?}").into())
        };
        // 語種 is 外 for loanwords; proper nouns are left to Data/names.tsv.
        if field(12)? != "外" || field(1)? == "固有名詞" {
            continue;
        }
        let Some((kana, origin)) = field(7)?.split_once('-') else {
            continue;
        };
        let origin: String = note.replace(origin, "").nfkc().collect();
        let origin = origin.trim();
        if !spelled.is_match(origin) {
            continue;
        }
        let words: Option<Vec<String>> = origin.split(' ').map(|w| english.compound(w)).collect();
        let Some(word) = words.map(|words| words.join(" ")) else {
            continue;
        };
        for reading in BTreeSet::from([kana, field(20)?]) {
            if !(reading == kana || is_variant(reading, kana)) || !sounds_alike(reading, &word) {
                continue;
            }
            let reading = kana::hiragana(reading.nfc());
            let is_name = |names: &HashSet<String>| names.contains(&word.to_lowercase());
            if reading.chars().count() < 2
                || !kana::is_reading(&reading)
                || names.get(reading.as_str()).is_some_and(is_name)
            {
                continue;
            }
            let least = found.entry(reading).or_default();
            let least = least.entry(word.clone()).or_insert(*cost);
            *least = (*least).min(*cost);
        }
    }
    let mut lines = String::new();
    for (reading, spellings) in found {
        let mut spellings: Vec<_> = spellings
            .into_iter()
            .map(|(word, cost)| (cost, word))
            .collect();
        spellings.sort();
        lines += &reading;
        for (_, word) in spellings.iter().take(MOST) {
            lines.push('\t');
            lines += word;
        }
        lines.push('\n');
    }
    Ok(lines)
}

/// 「バツト」 is an old way to write 「バット」, and 「クイーンズ」 is more than a queen.
fn is_variant(reading: &str, kana: &str) -> bool {
    let count = |text: &str, small: char| text.chars().filter(|c| *c == small).count();
    let end = reading.chars().last();
    reading.chars().count() >= 3
        && !"ッャュョ"
            .chars()
            .any(|small| count(reading, small) < count(kana, small))
        && !(end.is_some_and(|end| "ズツス".contains(end)) && kana.chars().last() != end)
}

struct English<'a> {
    listed: HashSet<&'a str>,
    /// Those that are not names, and EXTRA.
    lower: HashSet<&'a str>,
    short: HashSet<&'a str>,
    drop: HashSet<&'a str>,
}

impl<'a> English<'a> {
    fn new(words: impl Iterator<Item = &'a str>) -> Self {
        let listed: HashSet<&str> = words.collect();
        let lower = listed.iter().copied().filter(|word| is_lower(word));
        Self {
            lower: lower.chain(EXTRA.split_whitespace()).collect(),
            short: SHORT.split_whitespace().collect(),
            drop: DROP.split_whitespace().collect(),
            listed,
        }
    }

    /// Whether it is in the list, maybe with an ending.
    fn is_simple(&self, word: &str) -> bool {
        let known = |word: &str| self.lower.contains(word);
        known(word)
            || ["s", "es", "ed", "ing", "er"]
                .iter()
                .filter_map(|end| word.strip_suffix(end))
                .any(|stem| known(stem) || known(&format!("{stem}e")))
    }

    /// The word as it is written in English; None when it is not English.
    fn spelling(&self, word: &str) -> Option<String> {
        let lower = word.to_lowercase();
        if self.drop.contains(lower.as_str()) {
            return None;
        }
        if self.is_simple(&lower) {
            return Some(lower);
        }
        // Sunday, American
        if self.listed.contains(word) {
            return Some(word.into());
        }
        let is_half =
            |half: &str| self.lower.contains(half) && (half.len() > 3 || self.short.contains(half));
        let joined = is_lower(word)
            && (3..word.len().saturating_sub(2))
                .any(|cut| is_half(&word[..cut]) && is_half(&word[cut..]));
        joined.then(|| word.into())
    }

    fn compound(&self, word: &str) -> Option<String> {
        if word.contains('-') {
            let english = word.split('-').all(|part| self.spelling(part).is_some());
            return english.then(|| word.to_lowercase());
        }
        self.spelling(word)
    }
}

fn is_lower(word: &str) -> bool {
    word.chars().any(char::is_lowercase) && !word.chars().any(char::is_uppercase)
}

fn spoken(kana: &str) -> Vec<char> {
    let sound = |c| {
        KANA.chars()
            .zip(SOUNDS.chars())
            .find(|(kana, _)| *kana == c)
    };
    kana.chars()
        .filter_map(|c| sound(c).map(|(_, sound)| sound))
        .collect()
}

/// The consonants of a word that are heard.
fn written(word: &str) -> Vec<char> {
    let mut word = word.to_lowercase();
    word.retain(|c| c.is_ascii_lowercase());
    for (letters, sound) in CONSONANTS {
        word = word.replace(letters, sound);
    }
    let mut heard: Vec<char> = word.chars().filter(|c| !"aeiouyw".contains(*c)).collect();
    heard.dedup();
    heard
}

/// Whether nearly every consonant of the spelling is heard in the kana.
fn sounds_alike(kana: &str, word: &str) -> bool {
    let (a, b) = (spoken(kana), written(word));
    if a.is_empty() || b.is_empty() {
        return a.len() + b.len() <= 1;
    }
    let mut row = vec![0; b.len() + 1];
    for x in &a {
        let previous = row.clone();
        for (i, y) in b.iter().enumerate() {
            let same = x == y
                || SAME
                    .iter()
                    .any(|group| group.contains(*x) && group.contains(*y));
            row[i + 1] = previous[i + 1]
                .max(row[i])
                .max(previous[i] + usize::from(same));
        }
    }
    let heard = row[b.len()];
    // An r after a vowel is long in Japanese, so it is not missed.
    let silent = b.iter().filter(|c| **c == 'r').count();
    let unheard = b.len() - heard - silent.min(b.len() - heard);
    unheard <= b.len() / 4 && a.len() - heard <= (a.len() / 3).max(1) && heard > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "yacht bat boat queen foot ball Sunday bus stop box arbeit bake like";

    fn feature(kana: &str, origin: &str, reading: &str, kind: &str) -> Vec<String> {
        let mut fields = vec!["*".to_string(); 29];
        fields[1] = kind.into();
        fields[7] = format!("{kana}-{origin}");
        fields[12] = "外".into();
        fields[20] = reading.into();
        fields
    }

    #[test]
    fn only_english_is_a_spelling() {
        let english = English::new(LIST.split(' '));
        for (word, expected) in [
            ("Yacht", Some("yacht")),
            ("bats", Some("bats")),
            ("baking", Some("baking")),
            ("Sunday", Some("Sunday")),
            ("sunday", None),
            ("football", Some("football")),
            ("Football", None),
            ("busstop", Some("busstop")),
            ("batball", None),
            ("arbeit", None),
            ("Blog", Some("blog")),
            ("bus-stop", Some("bus-stop")),
            ("bus-arbeit", None),
            ("", None),
        ] {
            assert_eq!(english.compound(word).as_deref(), expected, "{word}");
        }
    }

    #[test]
    fn a_shortened_word_does_not_sound_like_the_whole() {
        for (kana, word) in [
            ("ヨット", "yacht"),
            ("ナイフ", "knife"),
            ("カー", "car"),
            ("アイ", "eye"),
        ] {
            assert!(sounds_alike(kana, word), "{word}");
        }
        for (kana, word) in [("バスケ", "basketball"), ("アイ", "love"), ("ラブ", "eye")] {
            assert!(!sounds_alike(kana, word), "{word}");
        }
    }

    #[test]
    fn the_table_has_readings_in_order_and_the_likeliest_words_first() {
        let features = [
            (feature("ヨット", "yacht（英）", "ヨット", "普通名詞"), 5),
            (feature("バット", "bat", "バツト", "普通名詞"), 5),
            (feature("バット", "bat", "バット", "普通名詞"), 9),
            (feature("バット", "boat", "バット", "普通名詞"), 7),
            (feature("クイーン", "queen", "クイーンズ", "普通名詞"), 5),
            (feature("サンデー", "Sunday", "サンデー", "固有名詞"), 5),
            (feature("ボックス", "box", "ボックス", "普通名詞"), 5),
        ];
        let english = English::new(LIST.split(' '));
        let names = names("# note\nぼっくす\tBox\tX\n");
        assert_eq!(
            table(&features, &english, &names).unwrap(),
            "くいーん\tqueen\nばっと\tbat\tboat\nよっと\tyacht\n"
        );
        let short = [(vec!["外".to_string()], 0)];
        assert!(table(&short, &english, &names).is_err());
    }

    #[test]
    fn a_damaged_dictionary_is_an_error() {
        let line = "a,外\0".as_bytes();
        let mut good = vec![0; 72];
        for (at, value) in [(4, 102), (12, 1), (28, 16)] {
            good[at..at + 4].copy_from_slice(&u32::to_le_bytes(value));
        }
        good[40..45].copy_from_slice(b"UTF-8");
        good.extend([0, 0, 0, 0, 0, 0, 0xfe, 0xff, 0, 0, 0, 0, 0, 0, 0, 0]);
        good.extend(line);
        assert_eq!(
            features(&good).unwrap(),
            [(vec!["a".to_string(), "外".to_string()], -2)]
        );
        assert!(features(&good[..80]).is_err());
        assert!(features(&good[..20]).is_err());
        good[4] = 1;
        assert!(features(&good).is_err());
    }
}
