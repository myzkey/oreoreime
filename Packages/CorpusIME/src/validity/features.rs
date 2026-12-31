//! The 25 numbers that a candidate is judged by, as `describe` and `features`
//! of `validity.py` give them, down to the order in which floats are added.
use super::{lexicon::Lexicon, Result};
use crate::morphology::{Analyser, Lattice};

pub const COUNT: usize = 25;
/// The order of the weights. What comes before `rank` describes one spelling.
pub const NAMES: [&str; COUNT] = [
    "tokens",
    "unk",
    "single",
    "kata",
    "minlog",
    "meanlog",
    "pairs",
    "npairs",
    "readok",
    "trans",
    "len",
    "kanji",
    "kana",
    "ascii",
    "rank",
    "logrank",
    "first",
    "d_minlog",
    "d_meanlog",
    "d_pairs",
    "d_npairs",
    "d_trans",
    "d_single",
    "d_unk",
    "d_tokens",
];
const OWN: usize = 14;
/// Where the numbers of `d_minlog` to `d_tokens` are among the first ones.
const COMPARED: [usize; 8] = [4, 5, 6, 7, 9, 2, 1, 0];
/// UniDic's `kana`: the word in katakana, as it is typed.
const SAID: usize = 20;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Hiragana,
    Katakana,
    Kanji,
    Ascii,
    Other,
}

fn kind(c: char) -> Kind {
    match c {
        '\u{3041}'..='\u{309f}' => Kind::Hiragana,
        '\u{30a0}'..='\u{30ff}' => Kind::Katakana,
        '\u{4e00}'..='\u{9fff}' | '々' => Kind::Kanji,
        _ if c.is_ascii() => Kind::Ascii,
        _ => Kind::Other,
    }
}

/// Whether it has a character of Japanese; what has none is offered on purpose.
pub fn japanese(surface: &str) -> bool {
    surface
        .chars()
        .any(|c| matches!(kind(c), Kind::Hiragana | Kind::Katakana | Kind::Kanji))
}

fn shifted(c: char, by: i32) -> char {
    char::from_u32((c as i32 + by) as u32).unwrap_or(c)
}

pub fn hiragana(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'ァ'..='ヶ' => shifted(c, -96),
            _ => c,
        })
        .collect()
}

pub fn katakana(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'ぁ'..='ゖ' => shifted(c, 96),
            _ => c,
        })
        .collect()
}

/// The reading without the letters at its end that are still being typed.
/// Python's `$` also matches before a line break that ends the text.
pub fn typed(reading: &str) -> String {
    let (line, end) = match reading.strip_suffix('\n') {
        Some(line) => (line, "\n"),
        None => (reading, ""),
    };
    format!(
        "{}{end}",
        line.trim_end_matches(|c: char| c.is_ascii_alphabetic())
    )
}

/// Python's `sum` of floats, which since 3.12 carries what each addition loses.
fn sum(values: &[f64]) -> f64 {
    let (mut total, mut lost) = (0.0f64, 0.0f64);
    for value in values {
        let next = total + value;
        lost += if total.abs() >= value.abs() {
            (total - next) + value
        } else {
            (value - next) + total
        };
        total = next;
    }
    total + lost
}

/// What one spelling is like, by itself.
pub struct Description([f64; OWN]);

/// What `validity.py` calls `tagger` and `words`, with room to work in.
pub struct Tools {
    pub analyser: Analyser,
    pub lattice: Lattice,
    pub lexicon: Lexicon,
}

pub fn describe(tools: &mut Tools, reading: &str, surface: &str) -> Result<Description> {
    let tokens = tools.analyser.analyse(surface, &mut tools.lattice)?;
    let (mut ids, mut said) = (Vec::with_capacity(tokens.len()), String::new());
    let (mut unknown, mut single, mut kata) = (0, 0, 0);
    for token in &tokens {
        let piece = &surface[token.start..token.end];
        let id = tools.lexicon.known(piece);
        ids.push(id);
        unknown += usize::from(token.unknown || id == 0);
        kata += usize::from(piece.chars().all(|c| kind(c) == Kind::Katakana));
        let mut characters = piece.chars();
        let alone = characters.next().filter(|_| characters.next().is_none());
        single += usize::from(alone.is_some_and(|c| kind(c) == Kind::Kanji));
        let features = tools.analyser.features(token)?;
        said += match features.get(SAID).map(String::as_str) {
            None | Some("*" | "") => piece,
            Some(reading) => reading,
        };
    }
    let logs: Vec<f64> = ids.iter().map(|id| tools.lexicon.log(*id)).collect();
    let both: Vec<bool> = ids
        .windows(2)
        .filter(|two| two[0] != 0 && two[1] != 0)
        .map(|two| tools.lexicon.pair(two[0], two[1]))
        .collect();
    let paired = both.iter().filter(|found| **found).count();
    let said = hiragana(&said);
    let kinds: Vec<Kind> = surface.chars().map(kind).collect();
    let share = |wanted: Kind| {
        kinds.iter().filter(|kind| **kind == wanted).count() as f64 / kinds.len().max(1) as f64
    };
    let or = |empty: bool, otherwise: f64, value: f64| if empty { otherwise } else { value };
    Ok(Description([
        tokens.len() as f64,
        unknown as f64,
        single as f64,
        kata as f64,
        or(
            logs.is_empty(),
            0.0,
            logs.iter().copied().fold(f64::INFINITY, f64::min),
        ),
        or(logs.is_empty(), 0.0, sum(&logs) / logs.len() as f64),
        or(both.is_empty(), 1.0, paired as f64 / both.len() as f64),
        (both.len() - paired) as f64,
        f64::from(said == typed(reading) || said == reading),
        kinds.windows(2).filter(|two| two[0] != two[1]).count() as f64,
        kinds.len() as f64,
        share(Kind::Kanji),
        share(Kind::Hiragana),
        f64::from(surface.is_ascii()),
    ]))
}

/// A spelling at `rank`, counted from 1, held against the first candidate.
pub fn features(own: &Description, rank: usize, first: &Description) -> [f64; COUNT] {
    let mut values = [0.0; COUNT];
    values[..OWN].copy_from_slice(&own.0);
    values[OWN] = rank as f64;
    values[OWN + 1] = (rank as f64).ln();
    values[OWN + 2] = f64::from(rank == 1);
    for (value, of) in values[OWN + 3..].iter_mut().zip(COMPARED) {
        *value = own.0[of] - first.0[of];
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_still_being_typed_are_left_out() {
        for (reading, wanted) in [
            ("", ""),
            ("かんじ", "かんじ"),
            ("かんj", "かん"),
            ("abc", ""),
            ("aかb1", "aかb1"),
            ("かA\n", "か\n"),
            ("かA\n\n", "かA\n\n"),
            ("かｋ", "かｋ"),
        ] {
            assert_eq!(typed(reading), wanted, "{reading:?}");
        }
    }

    #[test]
    fn kana_is_folded_only_where_both_have_it() {
        assert_eq!(hiragana("ァアヴヵヶヷー゛ヽ漢a"), "ぁあゔゕゖヷー゛ヽ漢a");
        assert_eq!(katakana("ぁあゔゕゖ゛ゝ漢a"), "ァアヴヵヶ゛ゝ漢a");
    }

    #[test]
    fn kinds_have_the_edges_of_the_ranges() {
        for (c, wanted) in [
            ('\u{3040}', false),
            ('\u{3041}', true),
            ('\u{309f}', true),
            ('\u{30a0}', true),
            ('\u{30ff}', true),
            ('\u{3100}', false),
            ('\u{4dff}', false),
            ('\u{4e00}', true),
            ('\u{9fff}', true),
            ('\u{a000}', false),
            ('々', true),
            ('〆', false),
            ('𠮷', false),
            ('ｱ', false),
            ('a', false),
        ] {
            assert_eq!(japanese(&c.to_string()), wanted, "{c}");
        }
        assert!(!japanese(""));
    }

    #[test]
    fn floats_are_added_as_python_adds_them() {
        assert_eq!(sum(&[]), 0.0);
        assert_eq!(sum(&[0.1; 10]), 1.0);
        assert_eq!(sum(&[1.0, 1e100, 1.0, -1e100]), 2.0);
    }
}
