//! What `manifest.json` records of the files beside it: each file is hashed from
//! the bytes that are then used, so none is read twice.
use super::{matrix, read_small, MorphologyError, Result};
use crate::inference::sha256;
use serde_json::Value;
use std::path::Path;

pub struct Recorded(Value);

impl Recorded {
    pub fn read(directory: &Path) -> Result<Self> {
        let bytes = read_small(directory, "manifest.json")?;
        serde_json::from_slice(&bytes)
            .map(Self)
            .map_err(|_| MorphologyError::Corrupt("manifest.json: not JSON".into()))
    }

    /// Whether the folder was made without files of another conversion engine.
    pub fn independent(&self) -> bool {
        self.0["external_engine_assets_used"] == Value::Bool(false)
    }

    fn digest(&self, name: &str) -> Result<&str> {
        let digest = self.0["artifacts"][name]["sha256"].as_str();
        digest.ok_or_else(|| MorphologyError::Corrupt(format!("manifest.json: no {name}")))
    }

    /// Whether both folders have the same connection costs.
    pub fn same_matrix(&self, other: &Self) -> Result<bool> {
        Ok(self.digest(matrix::NAME)? == other.digest(matrix::NAME)?)
    }

    pub fn check(&self, name: &str, bytes: &[u8]) -> Result<()> {
        if self.digest(name)? == sha256::hex(bytes) {
            Ok(())
        } else {
            Err(MorphologyError::Mismatch(format!(
                "{name} is not the one in manifest.json"
            )))
        }
    }
}
