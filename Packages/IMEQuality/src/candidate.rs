//! Words shared by every part: what a candidate is and what may be said of it.
use crate::{
    error::{refused, Error, Result},
    value::Value,
};
use unicode_normalization::UnicodeNormalization;

pub const LABELS: [&str; 6] = [
    "valid",
    "valid_variant",
    "invalid",
    "low_quality",
    "context_dependent",
    "unknown",
];
/// Labels that could take a candidate away from someone.
pub const NEGATIVE: [&str; 2] = ["invalid", "low_quality"];
// As in Tools/QualityProbe/Observation/Messages.swift.
pub const STAGES: [&str; 4] = ["decoder", "ranked", "presented", "corrected"];
pub const MODES: [&str; 4] = ["diagnostic", "suggestion", "conversion", "handover"];
pub const SPLITS: [&str; 3] = ["train", "development", "holdout"];
pub const DECISIONS: [&str; 4] = ["approved", "rejected", "abstained", "withdrawn"];
/// How far a negative label reaches. None: not decided, so it is applied nowhere.
pub const SCOPES: [&str; 3] = ["everywhere", "suggestions", "ranking"];
pub const FINGERPRINTS: [&str; 7] = [
    "engine",
    "model",
    "dictionary",
    "profile",
    "commit",
    "input",
    "config",
];
pub const MAX_TEXT: usize = 1_000;
pub const MAX_RECORDS: usize = 1_000_000;

fn kana(c: char, out: &mut String) {
    match c {
        'ヵ' => out.push('か'),
        'ヶ' => out.push('け'),
        'ァ'..='ヴ' | 'ヽ' | 'ヾ' => {
            out.push(char::from_u32(u32::from(c) - 0x60).unwrap_or(c));
        }
        'ヷ' => out.push_str("わ\u{3099}"),
        'ヸ' => out.push_str("ゐ\u{3099}"),
        'ヹ' => out.push_str("ゑ\u{3099}"),
        'ヺ' => out.push_str("を\u{3099}"),
        'ゟ' => out.push_str("より"),
        'ヿ' => out.push_str("こと"),
        '｡'..='ﾟ' => std::iter::once(c).nfkc().for_each(|c| kana(c, out)),
        c => out.push(c),
    }
}

/// As CandidateKey in Domain/Models.swift; both are tested with the same cases.
pub fn normalized_reading(value: &str) -> String {
    let mut found = String::with_capacity(value.len());
    value.nfc().for_each(|c| kana(c, &mut found));
    found.nfc().collect()
}

/// A single line as it was written; nothing is repaired silently.
pub fn checked<'a>(value: &'a str, field: &str) -> Result<&'a str> {
    if value.is_empty() {
        return refused(format!("{field}: empty"));
    }
    checked_or_empty(value, field)
}

pub fn checked_or_empty<'a>(value: &'a str, field: &str) -> Result<&'a str> {
    if value.chars().count() > MAX_TEXT {
        return refused(format!("{field}: longer than {MAX_TEXT} characters"));
    }
    // Line breaks and control characters; joiners in emoji are fine.
    let bad = |c: &char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    match value.chars().find(bad) {
        Some(c) => refused(format!("{field}: contains U+{:04X}", u32::from(c))),
        None => Ok(value),
    }
}

/// The text under this name, as `checked` has it.
pub fn text<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    match value {
        Value::Text(text) => checked(text, field),
        _ => refused(format!("{field}: not a text")),
    }
}

pub fn number(value: i64, field: &str, low: i64, high: i64) -> Result<i64> {
    if (low..=high).contains(&value) {
        return Ok(value);
    }
    refused(format!("{field}: not a whole number from {low} to {high}"))
}

pub fn choice<'a>(value: &'a str, field: &str, choices: &[&str]) -> Result<&'a str> {
    if choices.contains(&value) {
        return Ok(value);
    }
    refused(format!(
        "{field}: '{value}' is none of {}",
        choices.join(", ")
    ))
}

pub type Key = (String, String);

/// The basic unit. NFC only: NFKC would make different spellings the same.
pub fn key(reading: &str, surface: &str) -> Result<Key> {
    Ok((
        normalized_reading(checked(reading, "reading")?),
        checked(surface, "surface")?.nfc().collect(),
    ))
}

/// Whether a rule for parts of words takes this candidate away, as
/// DefaultCandidateExclusions in the app does.
pub fn excluded(rule: &Key, reading: &str, surface: &str) -> bool {
    let literal = normalized_reading(&rule.1);
    if literal != rule.0 && reading.contains(&literal) {
        return false;
    }
    reading.contains(&rule.0) && surface.contains(&rule.1)
}

/// The message of an error, for those that say more about where it was.
pub fn within(place: &str, error: Error) -> Error {
    match error {
        Error::Refused(message) => Error::Refused(format!("{place}: {message}")),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readings_are_normalized_as_in_the_app() {
        let cases = include_bytes!("../../../Tests/Fixtures/reading-normalization.json");
        for case in Value::parse(cases).unwrap().items() {
            let [before, after] = [0, 1].map(|at| case.as_list().unwrap()[at].as_str().unwrap());
            assert_eq!(normalized_reading(before), after);
        }
    }

    #[test]
    fn spellings_stay_different() {
        assert_ne!(key("えー", "Ａ").unwrap(), key("えー", "A").unwrap());
        assert_eq!(key("ガ", "か\u{3099}").unwrap(), ("が".into(), "が".into()));
    }

    #[test]
    fn unusable_text_is_refused() {
        let long = "あ".repeat(1001);
        for value in ["", "a\nb", "a\tb", "a\u{2028}b", "\u{7f}", long.as_str()] {
            assert!(key("あ", value).is_err(), "{value:?}");
        }
        assert!(text(&Value::Null, "x").is_err() && text(&Value::Int(3), "x").is_err());
        let family = "👨\u{200d}👩";
        assert_eq!(key("かぞく", family).unwrap().1, family);
    }

    #[test]
    fn exclusions_match_as_in_the_app() {
        let broad = ("でーた".to_owned(), "デー他".to_owned());
        assert!(excluded(&broad, "でーたを", "デー他を"));
        assert!(!excluded(&broad, "でーたにでー他", "データにデー他"));
    }
}
