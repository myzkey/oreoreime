//! `ime-quality-rs`: the quality tools in Rust. They take over from the Python
//! `ime-quality` one command after another; the evaluation sets are the first.
mod arguments;
mod dataset;
mod error;
mod json;
mod order;
mod parquet;
mod paths;
mod today;

use error::Error;

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let done = match words.split_first() {
        Some((first, rest)) if first == "dataset" => dataset::run(rest),
        _ => Err(Error::Usage(dataset::HELP.into())),
    };
    std::process::exit(match done {
        Ok(true) => 0,
        // Something was found, as `validate` of the Python tool says it.
        Ok(false) => 1,
        Err(error) => {
            eprintln!("{error}");
            error.exit_code()
        }
    });
}
