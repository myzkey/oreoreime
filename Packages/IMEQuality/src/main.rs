//! `ime-quality-rs`: the quality tools in Rust. They take over from the Python
//! `ime-quality` one command after another; docs/quality-tool.md says which has what.
mod arguments;
mod candidate;
mod collect;
mod commands;
mod dataset;
mod error;
mod evaluate;
mod gate;
mod generate;
mod gzip;
mod hash;
mod importers;
mod json;
mod keys;
mod order;
mod parquet;
mod paths;
mod probe;
mod report;
mod sqlite;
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
        // Something was found, as `validate` of the Python tool says it.
        Ok(false) => 1,
        Err(error) => {
            eprintln!("ime-quality: {error}");
            error.exit_code()
        }
    });
}
