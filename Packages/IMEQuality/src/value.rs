//! JSON as Python's `json` reads and writes it: the keys keep their order, whole
//! numbers stay apart from others, and the same content gives the same bytes. The
//! measurements, baselines and reports of the Python `ime-quality` are named by
//! the hash of such bytes, so they stay what they were.
use oreoreime_core::sha256;
use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use std::fmt::{self, Write};

#[derive(Clone, Debug)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    List(Vec<Value>),
    Map(Map),
}

/// Few keys each, so they are looked for one by one.
#[derive(Clone, Debug, Default)]
pub struct Map(pub Vec<(String, Value)>);

static NOTHING: Value = Value::Null;

thread_local! {
    /// Whether a map that was read had the same name twice.
    static TWICE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Value {
    pub fn map() -> Self {
        Self::Map(Map::default())
    }

    pub fn as_map(&self) -> Option<&Map> {
        match self {
            Self::Map(map) => Some(map),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[Value]> {
        match self {
            Self::List(list) => Some(list),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(number) => Some(*number),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Int(number) => Some(*number as f64),
            Self::Float(number) => Some(*number),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        self.as_map().and_then(|map| map.get(name))
    }

    /// The items of a list, and none of anything else.
    pub fn items(&self) -> std::slice::Iter<'_, Value> {
        self.as_list().unwrap_or_default().iter()
    }

    /// The pairs of a map, and none of anything else.
    pub fn pairs(&self) -> std::slice::Iter<'_, (String, Value)> {
        self.as_map().map_or(&[][..], |map| map.0.as_slice()).iter()
    }

    /// Puts a value under a name, in the place of one that is there.
    pub fn set(&mut self, name: &str, value: impl Into<Value>) {
        if !matches!(self, Self::Map(_)) {
            *self = Self::map();
        }
        if let Self::Map(map) = self {
            map.set(name, value);
        }
    }

    /// All of `other` after what is here, as `|=` does it.
    pub fn merge(&mut self, other: &Value) {
        for (name, value) in other.pairs() {
            self.set(name, value.clone());
        }
    }

    pub fn without(&self, names: &[&str]) -> Value {
        let kept = self
            .pairs()
            .filter(|(name, _)| !names.contains(&name.as_str()));
        Value::Map(Map(kept.cloned().collect()))
    }

    pub fn parse(bytes: &[u8]) -> std::result::Result<Self, String> {
        // The message of serde may quote the data, so only the place is told.
        serde_json::from_slice(bytes)
            .map_err(|e| format!("line {}, column {}", e.line(), e.column()))
    }

    /// As `parse`, but a name that comes twice in a map is an error.
    pub fn parse_unique(bytes: &[u8]) -> std::result::Result<Self, String> {
        TWICE.set(false);
        let value = Self::parse(bytes)?;
        if TWICE.get() {
            return Err("a field is given twice".into());
        }
        Ok(value)
    }

    /// Keys in order, nothing between them: what is hashed. As `model.canonical`.
    pub fn canonical(&self) -> String {
        let mut text = String::new();
        self.write(
            &mut text,
            &Style {
                sorted: true,
                item: ",",
                key: ":",
                indent: None,
            },
            0,
        );
        text
    }

    /// As `json.dumps(value, ensure_ascii=False)`.
    pub fn line(&self) -> String {
        let mut text = String::new();
        self.write(
            &mut text,
            &Style {
                sorted: false,
                item: ", ",
                key: ": ",
                indent: None,
            },
            0,
        );
        text
    }

    /// As `json.dumps(value, ensure_ascii=False, indent=indent)`.
    pub fn pretty(&self, indent: usize) -> String {
        let mut text = String::new();
        self.write(
            &mut text,
            &Style {
                sorted: false,
                item: ",",
                key: ": ",
                indent: Some(indent),
            },
            0,
        );
        text
    }

    /// As `pretty`, with the keys in order.
    pub fn sorted(&self, indent: usize) -> String {
        let mut text = String::new();
        self.write(
            &mut text,
            &Style {
                sorted: true,
                item: ",",
                key: ": ",
                indent: Some(indent),
            },
            0,
        );
        text
    }

    pub fn digest(&self) -> String {
        sha256::hex(self.canonical().as_bytes())
    }

    fn write(&self, text: &mut String, style: &Style, depth: usize) {
        match self {
            Self::Null => text.push_str("null"),
            Self::Bool(value) => text.push_str(if *value { "true" } else { "false" }),
            Self::Int(number) => _ = write!(text, "{number}"),
            Self::Float(number) => text.push_str(&float(*number)),
            Self::Text(value) => quoted(text, value),
            Self::List(list) => {
                style.around(text, depth, ('[', ']'), list.iter(), |text, value| {
                    value.write(text, style, depth + 1);
                });
            }
            Self::Map(map) => {
                let mut pairs: Vec<_> = map.0.iter().collect();
                if style.sorted {
                    pairs.sort_by(|one, other| one.0.cmp(&other.0));
                }
                style.around(
                    text,
                    depth,
                    ('{', '}'),
                    pairs.into_iter(),
                    |text, (name, value)| {
                        quoted(text, name);
                        text.push_str(style.key);
                        value.write(text, style, depth + 1);
                    },
                );
            }
        }
    }
}

struct Style {
    sorted: bool,
    item: &'static str,
    key: &'static str,
    indent: Option<usize>,
}

impl Style {
    fn around<T>(
        &self,
        text: &mut String,
        depth: usize,
        (open, close): (char, char),
        items: impl ExactSizeIterator<Item = T>,
        mut each: impl FnMut(&mut String, T),
    ) {
        let empty = items.len() == 0;
        let newline = |text: &mut String, depth: usize| {
            if let Some(indent) = self.indent {
                text.push('\n');
                text.extend(std::iter::repeat_n(' ', indent * depth));
            }
        };
        text.push(open);
        for (at, item) in items.enumerate() {
            if at > 0 {
                text.push_str(self.item);
            }
            newline(text, depth + 1);
            each(text, item);
        }
        if !empty {
            newline(text, depth);
        }
        text.push(close);
    }
}

fn quoted(text: &mut String, value: &str) {
    text.push('"');
    for c in value.chars() {
        match c {
            '"' => text.push_str("\\\""),
            '\\' => text.push_str("\\\\"),
            '\n' => text.push_str("\\n"),
            '\r' => text.push_str("\\r"),
            '\t' => text.push_str("\\t"),
            '\u{8}' => text.push_str("\\b"),
            '\u{c}' => text.push_str("\\f"),
            c if c < ' ' => _ = write!(text, "\\u{:04x}", u32::from(c)),
            c => text.push(c),
        }
    }
    text.push('"');
}

/// As `repr` writes it: the fewest digits that give the same number back, and an
/// exponent below 0.0001 and from 1e16.
pub fn float(number: f64) -> String {
    if !number.is_finite() {
        let name = if number.is_nan() { "NaN" } else { "Infinity" };
        return if number < 0.0 {
            format!("-{name}")
        } else {
            name.into()
        };
    }
    let short = format!("{number:e}");
    let (digits, exponent) = short.split_once('e').unwrap_or((&short, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if number != 0.0 && !(-4..16).contains(&exponent) {
        let sign = if exponent < 0 { '-' } else { '+' };
        return format!("{digits}e{sign}{:02}", exponent.abs());
    }
    let whole = format!("{number}");
    if whole.contains('.') {
        whole
    } else {
        whole + ".0"
    }
}

impl Map {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0
            .iter()
            .find(|(other, _)| other == name)
            .map(|(_, value)| value)
    }

    pub fn set(&mut self, name: &str, value: impl Into<Value>) {
        match self.0.iter_mut().find(|(other, _)| other == name) {
            Some((_, old)) => *old = value.into(),
            None => self.0.push((name.into(), value.into())),
        }
    }
}

/// What is not there is null, as it is where `dict.get` is used.
impl std::ops::Index<&str> for Value {
    type Output = Value;
    fn index(&self, name: &str) -> &Value {
        self.get(name).unwrap_or(&NOTHING)
    }
}

/// Maps are alike whatever the order of their keys, and 1 is 1.0.
impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Null, Self::Null) => true,
            (Self::Bool(one), Self::Bool(other)) => one == other,
            (Self::Text(one), Self::Text(other)) => one == other,
            (Self::List(one), Self::List(other)) => one == other,
            (Self::Map(one), Self::Map(other)) => {
                one.0.len() == other.0.len()
                    && one
                        .0
                        .iter()
                        .all(|(name, value)| other.get(name) == Some(value))
            }
            (Self::Int(one), Self::Int(other)) => one == other,
            _ => {
                matches!((self.as_f64(), other.as_f64()), (Some(one), Some(other)) if one == other)
            }
        }
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for Value {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<usize> for Value {
    fn from(value: usize) -> Self {
        Self::Int(value as i64)
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::Text(value.into())
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<&String> for Value {
    fn from(value: &String) -> Self {
        Self::Text(value.clone())
    }
}

impl From<&Value> for Value {
    fn from(value: &Value) -> Self {
        value.clone()
    }
}

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::Null, Into::into)
    }
}

impl<T: Into<Value>> From<Vec<T>> for Value {
    fn from(value: Vec<T>) -> Self {
        value.into_iter().collect()
    }
}

impl<T: Into<Value>> FromIterator<T> for Value {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        Self::List(items.into_iter().map(Into::into).collect())
    }
}

/// Of pairs, a map; a name that comes twice keeps its place and has the last value.
impl<T: Into<Value>> FromIterator<(String, T)> for Map {
    fn from_iter<I: IntoIterator<Item = (String, T)>>(pairs: I) -> Self {
        let mut map = Map::default();
        for (name, value) in pairs {
            map.set(&name, value);
        }
        map
    }
}

impl From<Map> for Value {
    fn from(map: Map) -> Self {
        Self::Map(map)
    }
}

/// `object! { "name": value, … }`
#[macro_export]
macro_rules! object {
    ($($name:literal : $value:expr),* $(,)?) => {
        $crate::value::Value::Map($crate::value::Map(vec![$(($name.to_string(), $crate::value::Value::from($value))),*]))
    };
}

impl<'de> Deserialize<'de> for Value {
    fn deserialize<D: Deserializer<'de>>(source: D) -> std::result::Result<Self, D::Error> {
        struct Any;
        impl<'de> Visitor<'de> for Any {
            type Value = Value;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("JSON")
            }
            fn visit_unit<E>(self) -> std::result::Result<Value, E> {
                Ok(Value::Null)
            }
            fn visit_bool<E>(self, value: bool) -> std::result::Result<Value, E> {
                Ok(Value::Bool(value))
            }
            fn visit_i64<E>(self, value: i64) -> std::result::Result<Value, E> {
                Ok(Value::Int(value))
            }
            fn visit_u64<E: serde::de::Error>(self, value: u64) -> std::result::Result<Value, E> {
                i64::try_from(value)
                    .map(Value::Int)
                    .map_err(|_| E::custom("too large a number"))
            }
            fn visit_f64<E>(self, value: f64) -> std::result::Result<Value, E> {
                Ok(Value::Float(value))
            }
            fn visit_str<E>(self, value: &str) -> std::result::Result<Value, E> {
                Ok(Value::Text(value.into()))
            }
            fn visit_string<E>(self, value: String) -> std::result::Result<Value, E> {
                Ok(Value::Text(value))
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut items: A,
            ) -> std::result::Result<Value, A::Error> {
                let mut list = Vec::new();
                while let Some(item) = items.next_element()? {
                    list.push(item);
                }
                Ok(Value::List(list))
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut pairs: A,
            ) -> std::result::Result<Value, A::Error> {
                // Large maps are read too, so the places of the names are kept meanwhile.
                let mut map: Vec<(String, Value)> = Vec::new();
                let mut places = std::collections::HashMap::new();
                while let Some((name, value)) = pairs.next_entry::<String, Value>()? {
                    match places.get(&name) {
                        Some(&place) => {
                            let place: usize = place;
                            TWICE.set(true);
                            map[place].1 = value;
                        }
                        None => {
                            places.insert(name.clone(), map.len());
                            map.push((name, value));
                        }
                    }
                }
                Ok(Value::Map(Map(map)))
            }
        }
        source.deserialize_any(Any)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_written_as_python_writes_them() {
        // repr() of each, by Python 3.14.
        for (number, text) in [
            (0.0, "0.0"),
            (-0.0, "-0.0"),
            (1.0, "1.0"),
            (0.1, "0.1"),
            (1e-4, "0.0001"),
            (1e-5, "1e-05"),
            (1.5e-7, "1.5e-07"),
            (1e15, "1000000000000000.0"),
            (1e16, "1e+16"),
            (1.234_567_890_123_456_8e17, "1.2345678901234568e+17"),
            (1.0 / 3.0, "0.3333333333333333"),
            (5e-324, "5e-324"),
            (1.797_693_134_862_315_7e308, "1.7976931348623157e+308"),
        ] {
            assert_eq!(float(number), text);
        }
    }

    #[test]
    fn what_is_read_is_written_again() {
        let text =
            r#"{"b": [1, 1.0, 2.5e-07, null, true], "a": {"い": "\n\u001f\"\\/"}, "empty": {}}"#;
        let value = Value::parse(text.as_bytes()).unwrap();
        assert_eq!(value.line(), text);
        assert_eq!(
            value.canonical(),
            r#"{"a":{"い":"\n\u001f\"\\/"},"b":[1,1.0,2.5e-07,null,true],"empty":{}}"#
        );
        assert_eq!(
            object! {"a": vec![1usize], "b": Value::map(), "c": Vec::<i64>::new()}.pretty(1),
            "{\n \"a\": [\n  1\n ],\n \"b\": {},\n \"c\": []\n}"
        );
        // Read to the last digit: serde alone is off by one here.
        assert_eq!(
            Value::parse(b"2.638344616030823e-256").unwrap().line(),
            "2.638344616030823e-256"
        );
    }

    #[test]
    fn a_name_that_comes_twice_has_the_last_value() {
        let value = Value::parse(br#"{"a": 1, "b": 2, "a": 3}"#).unwrap();
        assert_eq!(value.line(), r#"{"a": 3, "b": 2}"#);
        assert_eq!(value, object! {"b": 2.0, "a": 3usize});
        assert!(value != object! {"a": 3usize});
        assert!(Value::parse_unique(br#"[{"a": 1, "a": 3}]"#).is_err());
        assert!(Value::parse_unique(br#"[{"a": 1}, {"a": 3}]"#).is_ok());
        assert!(Value::parse(b"{").is_err() && Value::parse(b"NaN").is_err());
    }
}
