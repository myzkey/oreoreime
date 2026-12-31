//! JSON as the tools write it: always the same bytes for the same content.
use crate::error::{Error, Result};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{ser::PrettyFormatter, Serializer, Value};
use std::path::Path;

/// Keys in order, nothing between them: what is hashed. As `model.canonical`.
pub fn canonical(value: &impl Serialize) -> Result<String> {
    // `Value` keeps its keys sorted.
    let value = serde_json::to_value(value).map_err(bad)?;
    Ok(value.to_string())
}

/// Keys in order, indented by one: what people read. As Python's
/// `json.dumps(value, ensure_ascii=False, indent=1, sort_keys=True)`.
pub fn pretty(value: &impl Serialize) -> Result<String> {
    let value: Value = serde_json::to_value(value).map_err(bad)?;
    let mut bytes = Vec::new();
    let mut writer = Serializer::with_formatter(&mut bytes, PrettyFormatter::with_indent(b" "));
    value.serialize(&mut writer).map_err(bad)?;
    bytes.push(b'\n');
    String::from_utf8(bytes).map_err(|e| Error::Unusable(e.to_string()))
}

pub fn read<T: DeserializeOwned>(path: &Path) -> Result<T> {
    parse(&crate::paths::read(path)?, &path.display().to_string())
}

pub fn parse<T: DeserializeOwned>(bytes: &[u8], name: &str) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|e| {
        // The message of serde may quote the data, so only the place is told.
        Error::Refused(format!(
            "{name}: not as expected (line {}, column {})",
            e.line(),
            e.column()
        ))
    })
}

fn bad(e: serde_json::Error) -> Error {
    Error::Unusable(e.to_string())
}
