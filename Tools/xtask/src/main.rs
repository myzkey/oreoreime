//! The checks and build steps that the scripts, CI and developers run.
mod architecture;
mod benchmarks;
mod date;
mod engine;
mod engines;
mod exclusions;
mod failure;
mod files;
mod json;
mod licenses;
mod options;
mod python_files;
mod sparkle;
mod supply_chain;
#[cfg(test)]
mod testing;
mod text;
mod updates;

use failure::{Failure, Result};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
Usage: cargo xtask COMMAND

Checks
  supply-chain check                    what is written down is complete and pinned; needs no network
  supply-chain audit                    ask osv.dev for known vulnerabilities of the pinned versions
  supply-chain assets [--record | --engine python|rust]
                                        compare the dictionaries and models with Data/engine-assets.lock.json
  check-architecture                    dependencies and imports of the Swift targets
  check-python-files                    the Python files that are left are those in Tools/xtask/python-files.txt
  compare-benchmarks REPORT [--baseline REPORT] [--budgets FILE] [--set NAME]
                                        exit code 1: slower or larger; 2: measured under other conditions
  compare-engines REFERENCE CANDIDATE [--benchmark FILE] [--sets NAMES] [--most N] [--jobs N] [--output FILE]
                                        the answers of two EngineRuntime.json, by hand (docs/rust-worker.md)

Made from the repository
  generate-default-exclusions [--check | --render]
                                        the Swift file of the exclusions; --render: from standard input to output
  collect-licenses                      the texts of the application and the updater
  collect-rust-licenses [--development] [--output NEW_DIRECTORY]

Steps of Scripts/build.sh
  configure-engine [--engine python|rust | --lattice] [--python FILE] [--output DIRECTORY]
                                        python, the default, or rust (docs/rust-worker.md); --lattice: the search alone
  embed-engine APP                      the configuration of build/engine, for the engine inside of the app
  configure-update-bundle APP           public update configuration; UPDATE_FEED_URL, UPDATE_PUBLIC_KEY_FILE
  embed-sparkle APP                     the updater, signed with SIGNING_IDENTITY
  supply-chain sbom OUTPUT [--engine python|rust | --lattice]
                                        a CycloneDX list of everything in a build";

fn run(arguments: &[String]) -> Result<()> {
    let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).canonicalize()?;
    let Some((command, rest)) = arguments.split_first() else {
        return Err(Failure::usage(USAGE));
    };
    match command.as_str() {
        "supply-chain" => supply_chain::run(&root, rest),
        "check-architecture" => architecture::run(&root, rest),
        "check-python-files" => python_files::run(&root, rest),
        "compare-benchmarks" => benchmarks::run(rest),
        "compare-engines" => engines::run(&root, rest),
        "generate-default-exclusions" => exclusions::run(&root, rest),
        "collect-licenses" => licenses::collect(&root, rest),
        "collect-rust-licenses" => licenses::collect_rust(&root, rest),
        "configure-engine" => engine::configure(&root, rest),
        "embed-engine" => engine::embed(&root, rest),
        "configure-update-bundle" => updates::run(&root, rest),
        "embed-sparkle" => sparkle::run(&root, rest),
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        other => Err(Failure::usage(format!(
            "Unknown command: {other}\n\n{USAGE}"
        ))),
    }
}

fn main() -> ExitCode {
    let arguments: Option<Vec<String>> = std::env::args_os()
        .skip(1)
        .map(|argument| argument.into_string().ok())
        .collect();
    let outcome = match arguments {
        Some(arguments) => run(&arguments),
        None => Err(Failure::usage("Arguments have to be UTF-8")),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            if !failure.message.is_empty() {
                eprintln!("{}", failure.message);
            }
            ExitCode::from(failure.code)
        }
    }
}
