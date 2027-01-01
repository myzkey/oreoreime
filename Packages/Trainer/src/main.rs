//! `oreoreime-trainer COMMAND --name value ...`; see `docs/trainer.md`.
use oreoreime_trainer::{
    character, cost_weights, everyday, held_lexicon, lists, local_costs_commands, long_weights,
    preference, preference_compare, texts, validity_compare, validity_next, validity_v1, Result,
};

const HELP: &str = "Usage: oreoreime-trainer COMMAND --name value ...

  character-model  the character transformer of train.py, on the CPU
  everyday-models  build/data/engine/everyday: the models with Tatoeba added
  texts         sentences to train the next judge with
  lists         what the engine finds for each reading
  lexicon       a lexicon without the pairs of words that were found once
  validity-next the next judge
  validity-compare  the next judge against v1's, and its thresholds
  preference    which candidate fits best
  preference-compare  lists with preference against those without
  long-weights  the weights that rank long readings
  cost-pools, cost-fit, cost-unseen
                the weights of the cost contract of v2, by three losses compared
  local-costs-sentences, local-costs-pools, local-costs-fit
                corrections to what single words cost
  validity-v1   the weights of Data/candidate-validity.json, as train_validity.py
                fits them, and whether they are the same";

fn run(words: &[String]) -> Result<()> {
    match words.split_first() {
        Some((command, rest)) if command == "validity-v1" => validity_v1::run(rest),
        Some((command, rest)) if command == "validity-next" => validity_next::run(rest),
        Some((command, rest)) if command == "validity-compare" => validity_compare::run(rest),
        Some((command, rest)) if command == "preference" => preference::run(rest),
        Some((command, rest)) if command == "preference-compare" => preference_compare::run(rest),
        Some((command, rest)) if command == "lexicon" => held_lexicon::run(rest),
        Some((command, rest)) if command == "character-model" => character::run(rest),
        Some((command, rest)) if command == "everyday-models" => everyday::run(rest),
        Some((command, rest)) if command == "texts" => texts::run(rest),
        Some((command, rest)) if command == "lists" => lists::run(rest),
        Some((command, rest)) if command == "long-weights" => long_weights::run(rest),
        Some((command, rest)) if command == "cost-pools" => cost_weights::pools(rest),
        Some((command, rest)) if command == "cost-fit" => cost_weights::learn(rest),
        Some((command, rest)) if command == "cost-unseen" => cost_weights::unseen(rest),
        Some((command, rest)) if command == "local-costs-sentences" => {
            local_costs_commands::sentences(rest)
        }
        Some((command, rest)) if command == "local-costs-pools" => {
            local_costs_commands::pools(rest)
        }
        Some((command, rest)) if command == "local-costs-fit" => local_costs_commands::learn(rest),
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
