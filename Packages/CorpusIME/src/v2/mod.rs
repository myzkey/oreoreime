//! CorpusIME v2: the skeleton of a second engine beside v1, chosen explicitly
//! and v1 by default. See `docs/corpus-ime-v2.md` for the design.
//!
//! Dependencies point one way only:
//!
//! ```text
//! request, candidate      data contracts, nothing of the engine
//!        ^
//! stages                  InputAnalyzer .. Selector, InferenceBackend: traits
//!        ^
//! adapter                 v1 behind the Decoder contract, and the switch
//!        ^
//! protocol, cli, ffi      ask for v1 or v2
//! ```
//!
//! Nothing below `adapter` knows of `Engine`, the OS or a file. Until a stage
//! of its own replaces it, v2 decodes with v1's search, so both answer alike.
pub mod adapter;
#[allow(dead_code)]
pub mod analysis;
// The contracts are more than v1 behind the adapter needs: the later stages
// (#78 to #85) fill them in. Their tests use all of them already.
#[allow(dead_code)]
pub mod candidate;
// The cost contract of #79: the search does not weigh by it yet; its tests and
// the adapter's use it.
#[allow(dead_code)]
pub mod cost;
#[allow(dead_code)]
pub mod generators;
pub mod ranking;
#[allow(dead_code)]
pub mod request;
#[allow(dead_code)]
pub mod slips;
#[allow(dead_code)]
pub mod stages;

pub use adapter::{search, typos, Route};
pub use request::Fields;

use serde::{Deserialize, Serialize};

/// The version of the contract between the protocol and an engine. A request
/// may name it; one it does not know is refused rather than guessed at.
pub const ADAPTER_VERSION: u32 = 1;

/// How v2 decodes: with v1's own search over v1's edges, or with v1's search
/// over v2's typed lattice; and whether borrowed words that the analysis
/// suspects are offered to the search, or kept for analysis only; and whether
/// words one typing slip away are offered too (off unless asked for).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub lattice: bool,
    pub loanwords: candidate::Offer,
    pub corrections: bool,
    /// What a corrected word costs more than the word typed right, in units of
    /// the lexical cost (`--v2-correction-cost`, `slips::SLIP_COST` unless given).
    /// It is the weight of the cost contract's `corrections` over that of
    /// `lexical`.
    pub correction_cost: f64,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            lattice: true,
            loanwords: candidate::Offer::Analysis,
            corrections: false,
            correction_cost: slips::SLIP_COST,
        }
    }
}
impl Settings {
    /// From `--v2-decoder v1|lattice`, `--v2-loanwords analysis|always` and
    /// `--v2-corrections off|on` with `--v2-correction-cost C`.
    pub fn from_args(args: &[String]) -> Result<Self, String> {
        let mut settings = Self::default();
        match crate::options::argument(args, "--v2-decoder").as_deref() {
            None => {}
            Some("lattice") => settings.lattice = true,
            Some("v1") => settings.lattice = false,
            Some(_) => return Err("Invalid v2 decoder".into()),
        }
        match crate::options::argument(args, "--v2-loanwords").as_deref() {
            None => {}
            Some("analysis") => settings.loanwords = candidate::Offer::Analysis,
            Some("always") => settings.loanwords = candidate::Offer::Always,
            Some(_) => return Err("Invalid v2 loanwords".into()),
        }
        match crate::options::argument(args, "--v2-corrections").as_deref() {
            None | Some("off") => settings.corrections = false,
            Some("on") => settings.corrections = true,
            Some(_) => return Err("Invalid v2 corrections".into()),
        }
        if let Some(given) = crate::options::argument(args, "--v2-correction-cost") {
            match given.parse::<f64>() {
                Ok(cost) if (0.0..=100.0).contains(&cost) => settings.correction_cost = cost,
                _ => return Err("Invalid v2 correction cost".into()),
            }
        }
        Ok(settings)
    }
}

/// Which engine answers. v1 unless the request, or the engine's settings, say v2.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineChoice {
    #[default]
    V1,
    V2,
}
impl EngineChoice {
    pub fn name(self) -> &'static str {
        match self {
            Self::V1 => "v1",
            Self::V2 => "v2",
        }
    }
    /// From `--engine v1|v2` in the settings; v1 without it.
    pub fn from_args(args: &[String]) -> Result<Self, String> {
        match crate::options::argument(args, "--engine").as_deref() {
            None | Some("v1") => Ok(Self::V1),
            Some("v2") => Ok(Self::V2),
            Some(_) => Err("Invalid engine".into()),
        }
    }
}

/// Why v2 did not answer. Only `Cancelled` is passed on as it is; the others
/// are answered by v1 instead.
#[derive(Clone, Debug, PartialEq)]
pub enum V2Error {
    /// The request does not meet the contract of `ConversionRequest`.
    Invalid(&'static str),
    /// A contract between stages was broken, such as a span off a boundary.
    Contract(&'static str),
    /// The budget of the request ran out.
    Timeout,
    /// The request was given up. Not a failure, and not answered by v1 either.
    Cancelled,
    /// A stage failed, with what it said.
    Stage(String),
}
impl V2Error {
    /// What a fallback is noted as. Short and never with the input in it.
    pub fn reason(&self) -> &'static str {
        match self {
            Self::Invalid(_) => "invalid",
            Self::Contract(_) => "contract",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::Stage(_) => "error",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }
    #[test]
    fn the_stages_know_nothing_of_the_engine() {
        for (name, text) in [
            ("request", include_str!("request.rs")),
            ("candidate", include_str!("candidate.rs")),
            ("stages", include_str!("stages.rs")),
            ("analysis", include_str!("analysis.rs")),
            ("generators", include_str!("generators.rs")),
            ("slips", include_str!("slips.rs")),
            ("ranking", include_str!("ranking.rs")),
        ] {
            for word in ["Engine", "std::fs", "std::path", "crate::"] {
                let code = text.split("#[cfg(test)]").next().unwrap();
                assert!(!code.contains(word), "{name} uses {word}");
            }
        }
    }
    #[test]
    fn v1_is_chosen_unless_v2_is_asked_for() {
        assert_eq!(EngineChoice::default(), EngineChoice::V1);
        assert_eq!(
            EngineChoice::from_args(&args(&["--dictionary", "x"])),
            Ok(EngineChoice::V1)
        );
        assert_eq!(
            EngineChoice::from_args(&args(&["--engine", "v1"])),
            Ok(EngineChoice::V1)
        );
        assert_eq!(
            EngineChoice::from_args(&args(&["--engine", "v2"])),
            Ok(EngineChoice::V2)
        );
        assert!(EngineChoice::from_args(&args(&["--engine", "v3"])).is_err());
        assert!(EngineChoice::from_args(&args(&["--engine"])).is_ok());
        let parsed: EngineChoice = serde_json::from_str("\"v2\"").unwrap();
        assert_eq!(parsed, EngineChoice::V2);
        assert!(serde_json::from_str::<EngineChoice>("\"V2\"").is_err());
    }
}
