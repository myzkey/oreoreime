//! What Python does that the stages moved from it rely on for the same answers.

/// `sum` of floats, which since 3.12 carries what each addition loses.
pub fn sum(values: impl IntoIterator<Item = f64>) -> f64 {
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
    // Nothing can be said of what an infinite total lost.
    if lost.is_finite() {
        total + lost
    } else {
        total
    }
}

/// `round(value, 4)`.
pub fn rounded(value: f64) -> f64 {
    format!("{value:.4}").parse().unwrap_or(value)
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kana_is_folded_only_where_both_have_it() {
        assert_eq!(hiragana("ァアヴヵヶヷー゛ヽ漢a"), "ぁあゔゕゖヷー゛ヽ漢a");
        assert_eq!(katakana("ぁあゔゕゖ゛ゝ漢a"), "ァアヴヵヶ゛ゝ漢a");
    }
    #[test]
    fn floats_are_added_as_python_adds_them() {
        assert_eq!(sum([]), 0.0);
        assert_eq!(sum([0.1; 10]), 1.0);
        assert_eq!(sum([1.0, 1e100, 1.0, -1e100]), 2.0);
        assert_eq!(sum([1.0, f64::INFINITY, 1.0]), f64::INFINITY);
        assert!(sum([f64::INFINITY, f64::NEG_INFINITY]).is_nan());
    }
    #[test]
    fn halves_are_rounded_by_what_the_float_is() {
        // Exactly between: to even. Not quite between: to the nearer one.
        assert_eq!(rounded(0.03125), 0.0312);
        assert_eq!(rounded(0.09375), 0.0938);
        assert_eq!(rounded(0.00015), 0.0001);
        assert_eq!(rounded(0.99999), 1.0);
    }
}
