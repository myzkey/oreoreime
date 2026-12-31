//! Hiragana, as the tables of the app have their readings.

/// Katakana as hiragana; everything else stays.
pub fn hiragana(text: impl IntoIterator<Item = char>) -> String {
    text.into_iter()
        .map(|c| match c {
            'ァ'..='ヶ' => char::from_u32(u32::from(c) - 0x60).unwrap_or(c),
            _ => c,
        })
        .collect()
}

/// Hiragana and long vowels only, and at least one.
pub fn is_reading(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| matches!(c, 'ぁ'..='ゖ' | 'ー'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn katakana_becomes_hiragana() {
        assert_eq!(hiragana("ァヴヶーカa漢".chars()), "ぁゔゖーかa漢");
        assert!(is_reading("ぁゖー"));
        for wrong in ["", "カ", "a", "か ", "ゝ"] {
            assert!(!is_reading(wrong), "{wrong}");
        }
    }
}
