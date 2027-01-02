//! `ime-quality-rs`: the quality tools; docs/quality-tool.md. A library too, so that
//! `Packages/Trainer` reads sentences, files and numbers by chance as they do.
#[doc(hidden)]
pub mod arguments;
pub mod bzip2;
mod candidate;
mod child;
mod classify;
mod collect;
mod commands;
#[doc(hidden)]
pub mod dataset;
mod diagnose;
pub mod error;
mod evaluate;
mod explain;
mod export;
mod filter;
mod fingerprints;
mod gate;
mod generate;
pub mod gzip;
pub mod hash;
mod importers;
mod json;
mod keys;
mod lexicon;
mod mixed_latin;
mod name_list;
mod names;
mod negative_holdout;
mod new_names;
mod order;
#[doc(hidden)]
pub mod parquet;
pub mod paths;
mod probe;
mod proper_noun_entries;
pub mod random;
mod report;
mod review;
mod runtime;
mod sample;
pub mod sentences;
mod sqlite;
#[doc(hidden)]
pub mod stats;
mod store;
mod table;
mod today;
mod validate;
pub mod value;

/// Runs a command, and says with which code the program ends.
pub fn run(words: &[String]) -> i32 {
    let done = match words.split_first() {
        Some((first, rest)) if first == "dataset" => dataset::run(rest),
        _ => commands::run(words),
    };
    match done {
        Ok(true) => 0,
        // Something was found, as `validate` says it.
        Ok(false) => 1,
        Err(error) => {
            eprintln!("ime-quality: {error}");
            error.exit_code()
        }
    }
}
