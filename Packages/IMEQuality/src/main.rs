//! `ime-quality-rs`: the quality tools; docs/quality-tool.md.
mod ab;
mod arguments;
mod bzip2;
mod candidate;
mod child;
mod classify;
mod collect;
mod commands;
mod dataset;
mod diagnose;
mod error;
mod evaluate;
mod explain;
mod export;
mod filter;
mod fingerprints;
mod gate;
mod generate;
mod gzip;
mod hash;
mod importers;
mod json;
mod keys;
mod lexicon;
mod order;
mod parquet;
mod paths;
mod probe;
mod random;
mod report;
mod review;
mod runtime;
mod sample;
mod sentences;
mod sqlite;
mod stats;
mod store;
mod table;
mod today;
mod validate;
mod value;

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let done = match words.split_first() {
        Some((first, rest)) if first == "dataset" => dataset::run(rest),
        _ => commands::run(&words),
    };
    std::process::exit(match done {
        Ok(true) => 0,
        // Something was found, as `validate` says it.
        Ok(false) => 1,
        Err(error) => {
            eprintln!("ime-quality: {error}");
            error.exit_code()
        }
    });
}
