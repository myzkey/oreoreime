//! `oreoreime-trainer COMMAND --name value ...`; see `docs/trainer.md`.
use oreoreime_trainer::{validity_v1, Result};

const HELP: &str = "Usage: oreoreime-trainer COMMAND --name value ...

  validity-v1   the weights of Data/candidate-validity.json, as train_validity.py
                fits them, and whether they are the same";

fn run(words: &[String]) -> Result<()> {
    match words.split_first() {
        Some((command, rest)) if command == "validity-v1" => validity_v1::run(rest),
        _ => Err(HELP.into()),
    }
}

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    if let Err(error) = run(&words) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
