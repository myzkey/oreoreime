//! Original serial lattice search, as a library: `main.rs` offers it on the
//! command line and `ffi.rs` to other languages. Licensed lexical/connection data are input
//! files; no external kana-kanji conversion implementation is linked or called.
mod arrange;
mod cli;
mod corrections;
/// For `Packages/Trainer`; the app does not use it.
pub mod development;
mod dictionary;
mod emoji;
mod engine;
mod everyday;
mod explain;
mod fast_hash;
mod ffi;
mod finish;
mod inference;
mod kana;
mod language_model;
mod lattice;
mod local_costs;
mod mapped;
mod models;
/// Also for the development tools (`Packages/IMEQuality`).
pub mod morphology;
mod names;
mod options;
mod patchwork;
mod phrases;
mod proper_nouns;
mod protocol;
mod python;
mod rarity;
mod readings;
mod reference;
mod search;
mod search_bench;
mod sqlite;
mod symbols;
mod validity;
/// The whole conversion, with ranking.
pub mod worker;
pub use cli::run;
use dictionary::*;
use engine::*;
pub use inference::sha256;
use lattice::*;
use models::*;

#[cfg(test)]
mod tests;
