//! Tables of text, divided as Python's `csv` does it.

/// The rows. A field in quotes may hold anything; two quotes stand for one. With
/// `strict`, quotes that end in the middle of a field or never are an error.
pub fn rows(text: &str, delimiter: char, strict: bool) -> Result<Vec<Vec<String>>, String> {
    let mut found = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    // Whether something of this row was seen, and whether it is inside of quotes.
    let (mut begun, mut quoted) = (false, false);
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        if quoted {
            if c != '"' {
                field.push(c);
            } else if rest.peek() == Some(&'"') {
                rest.next();
                field.push('"');
            } else {
                quoted = false;
                let ends = rest
                    .peek()
                    .is_none_or(|next| *next == delimiter || matches!(next, '\n' | '\r'));
                if strict && !ends {
                    return Err(format!(
                        "'{}' expected after '\"'",
                        delimiter.escape_default()
                    ));
                }
            }
        } else if c == delimiter {
            row.push(std::mem::take(&mut field));
            begun = true;
        } else if c == '\n' || c == '\r' {
            if c == '\r' && rest.peek() == Some(&'\n') {
                rest.next();
            }
            if begun {
                row.push(std::mem::take(&mut field));
            }
            found.push(std::mem::take(&mut row));
            begun = false;
        } else {
            quoted = c == '"' && field.is_empty();
            begun = true;
            if !quoted {
                field.push(c);
            }
        }
    }
    if quoted && strict {
        return Err("unexpected end of data".into());
    }
    if begun {
        row.push(field);
        found.push(row);
    }
    Ok(found)
}

/// One row and its end. A field is put in quotes only when it has to be.
pub fn line<'a>(fields: impl IntoIterator<Item = &'a str>, delimiter: char) -> String {
    let quoted = |field: &str| {
        let plain = !field.contains([delimiter, '"', '\n', '\r']);
        if plain {
            field.to_owned()
        } else {
            format!("\"{}\"", field.replace('"', "\"\""))
        }
    };
    let fields: Vec<String> = fields.into_iter().map(quoted).collect();
    fields.join(&delimiter.to_string()) + "\n"
}

#[cfg(test)]
mod tests {
    use super::{line, rows};

    #[test]
    fn what_is_written_is_read_again() {
        let fields = ["a", "b\t\"c\"", "", "d\ne"];
        let text = line(fields, '\t');
        assert_eq!(text, "a\t\"b\t\"\"c\"\"\"\t\t\"d\ne\"\n");
        assert_eq!(rows(&text, '\t', true).unwrap(), [fields]);
    }

    #[test]
    fn fields_are_found_as_python_finds_them() {
        let found = rows("a\t\"b\t\"\"c\"\r\n\nd\t\n\te", '\t', true).unwrap();
        let wanted: [&[&str]; 4] = [&["a", "b\t\"c"], &[], &["d", ""], &["", "e"]];
        assert_eq!(found, wanted);
        assert!(rows("\"a\"b\t", '\t', true).is_err() && rows("\"a", '\t', true).is_err());
        assert_eq!(rows("\"a\"b", '\t', false).unwrap(), [["ab"]]);
        assert_eq!(rows("a\"b", '\t', true).unwrap(), [["a\"b"]]);
    }
}
