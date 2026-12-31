//! JSON in the forms that the files of the repository and the app have had so
//! far, so that a change of tools changes no file. Keys keep their order.
use crate::failure::{Failure, Result};
use crate::files;
use serde_json::ser::{Formatter, PrettyFormatter, Serializer};
use serde_json::Value;
use std::io::{self, Write};
use std::path::Path;

pub fn read(path: &Path) -> Result<Value> {
    serde_json::from_str(&files::read(path)?)
        .map_err(|error| Failure::from(format!("{}: {error}", path.display())))
}

/// One value per line, with a line end after the last.
pub fn indented(value: &Value, width: usize) -> String {
    let spaces = " ".repeat(width);
    written(value, PrettyFormatter::with_indent(spaces.as_bytes())) + "\n"
}

/// All in one line, with a line end.
pub fn one_line(value: &Value) -> String {
    written(value, OneLine) + "\n"
}

/// Whatever is not ASCII as `\u` escapes; it occurs only inside of strings.
pub fn ascii(json: String) -> String {
    let mut found = String::with_capacity(json.len());
    for c in json.chars() {
        if c == '\n' || (' '..='~').contains(&c) {
            found.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                found.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    found
}

fn written(value: &Value, formatter: impl Formatter) -> String {
    let mut bytes = Vec::new();
    serde_core::Serialize::serialize(
        value,
        &mut Serializer::with_formatter(&mut bytes, formatter),
    )
    .expect("a JSON value can be written to memory");
    String::from_utf8(bytes).expect("JSON is UTF-8")
}

struct OneLine;

impl Formatter for OneLine {
    fn begin_array_value<W: ?Sized + Write>(&mut self, out: &mut W, first: bool) -> io::Result<()> {
        out.write_all(if first { b"" } else { b", " })
    }

    fn begin_object_key<W: ?Sized + Write>(&mut self, out: &mut W, first: bool) -> io::Result<()> {
        out.write_all(if first { b"" } else { b", " })
    }

    fn begin_object_value<W: ?Sized + Write>(&mut self, out: &mut W) -> io::Result<()> {
        out.write_all(b": ")
    }
}

/// Whether a field says something: not absent, null, false, zero or empty.
pub fn says(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(yes)) => *yes,
        Some(Value::Number(number)) => number.as_f64() != Some(0.0),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(fields)) => !fields.is_empty(),
    }
}

/// The text of a field, or an error that names it.
pub fn text<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value[field]
        .as_str()
        .ok_or_else(|| Failure::from(format!("No text in the field {field}")))
}

pub fn list<'a>(value: &'a Value, field: &str) -> Result<&'a Vec<Value>> {
    value[field]
        .as_array()
        .ok_or_else(|| Failure::from(format!("No list in the field {field}")))
}

pub fn object(value: &Value) -> Result<&serde_json::Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| Failure::from("Not a JSON object"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn files_keep_their_form() {
        let value = json!({"z": [1, 0.5, []], "a": {"b": "か😀\u{7f}\n"}, "e": {}});
        assert_eq!(
            one_line(&value),
            "{\"z\": [1, 0.5, []], \"a\": {\"b\": \"か😀\u{7f}\\n\"}, \"e\": {}}\n"
        );
        assert_eq!(
            ascii(indented(&value, 1)),
            "{\n \"z\": [\n  1,\n  0.5,\n  []\n ],\n \"a\": {\n  \"b\": \"\\u304b\\ud83d\\ude00\\u007f\\n\"\n },\n \"e\": {}\n}\n"
        );
    }

    #[test]
    fn empty_fields_say_nothing() {
        let value = json!({"a": "", "b": null, "c": 0, "d": "x", "e": 1});
        let names: Vec<_> = ["a", "b", "c", "d", "e", "f"]
            .into_iter()
            .filter(|name| says(value.get(name)))
            .collect();
        assert_eq!(names, ["d", "e"]);
    }
}
