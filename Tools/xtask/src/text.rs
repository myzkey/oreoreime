//! Small readings of text that several checks share.

/// Lines as YAML, Swift and pip see them. A lone carriage return ends a line for
/// them too, so it must not hide what follows it from a check.
pub fn lines(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(end) = rest.find(is_line_end) {
        found.push(&rest[..end]);
        let after = &rest[end..];
        let length = if after.starts_with("\r\n") {
            2
        } else {
            after.chars().next().map_or(0, char::len_utf8)
        };
        rest = &after[length..];
    }
    if !rest.is_empty() {
        found.push(rest);
    }
    found
}

fn is_line_end(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{1c}'..='\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// Lowercase hexadecimal of exactly this length.
pub fn is_hex(text: &str, length: usize) -> bool {
    text.len() == length && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `['a', 'b']`
pub fn quoted<S: AsRef<str>>(names: impl IntoIterator<Item = S>) -> String {
    let names: Vec<String> = names
        .into_iter()
        .map(|name| format!("'{}'", name.as_ref()))
        .collect();
    format!("[{}]", names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_end_counts() {
        assert_eq!(
            lines("a\nb\r\nc\rd\u{2028}e\n\nf"),
            ["a", "b", "c", "d", "e", "", "f"]
        );
        assert_eq!(lines("a\n"), ["a"]);
        assert!(lines("").is_empty());
    }

    #[test]
    fn hexadecimal_is_lowercase_and_of_one_length() {
        assert!(is_hex("0af", 3));
        for wrong in ["0aF", "0a", "0afg", "0a ", "あ"] {
            assert!(!is_hex(wrong, 3), "{wrong}");
        }
        assert_eq!(hex(&[0, 171]), "00ab");
        assert_eq!(quoted(["a", "b"]), "['a', 'b']");
    }
}
