//! Comma-separated values: fields may be in double quotes, where two of them are one.
use crate::failure::Result;

pub fn rows(text: &str) -> Result<Vec<Vec<String>>> {
    let (mut rows, mut row, mut field) = (Vec::new(), Vec::new(), String::new());
    let mut quoted = false;
    let mut characters = text.chars().peekable();
    while let Some(c) = characters.next() {
        match c {
            '"' if quoted && characters.peek() == Some(&'"') => {
                characters.next();
                field.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if field.is_empty() => quoted = true,
            _ if quoted => field.push(c),
            ',' => row.push(std::mem::take(&mut field)),
            '\r' if characters.peek() == Some(&'\n') => {}
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            _ => field.push(c),
        }
    }
    if quoted {
        return Err("A quote is not closed".into());
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::rows;

    #[test]
    fn quotes_hold_commas_and_line_ends() {
        assert_eq!(
            rows("a,\"b,\"\"c\"\"\n\",\r\n1,か\n").unwrap(),
            [vec!["a", "b,\"c\"\n", ""], vec!["1", "か"]]
        );
        assert_eq!(rows("a,").unwrap(), [["a", ""]]);
        assert!(rows("").unwrap().is_empty());
        assert!(rows("a,\"b").is_err());
    }
}
