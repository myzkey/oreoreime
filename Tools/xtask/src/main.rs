//! The checks and build steps that the scripts, CI and developers run.
mod architecture;
mod benchmarks;
mod csv;
mod date;
mod emoji;
mod engine;
mod engine_data;
mod engines;
mod exclusions;
mod failure;
mod files;
mod ime_fixture;
mod input_sources;
#[cfg(unix)]
mod install;
#[cfg(unix)]
mod installed;
mod json;
mod kana;
mod licenses;
mod loanwords;
mod options;
mod plist;
mod portable;
mod postal_codes;
#[cfg(any(target_os = "macos", windows))]
mod prepare_dictionary;
mod python_files;
mod retention;
mod sparkle;
#[cfg(any(target_os = "macos", windows))]
mod sqlite;
mod supply_chain;
mod test_dictionary;
#[cfg(test)]
mod testing;
mod text;
mod ui;
#[cfg(unix)]
mod uninstall;
mod update_packaging;
mod updates;
mod word_frequency;
mod zip;

use failure::{Failure, Result};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
Usage: cargo xtask COMMAND

Checks
  supply-chain check                    what is written down is complete and pinned; needs no network
  supply-chain audit                    ask osv.dev for known vulnerabilities of the pinned versions
  supply-chain assets [--record | --engine rust]
                                        compare the dictionaries and models with Data/engine-assets.lock.json
  check-architecture                    dependencies and imports of the Swift targets
  check-python-files                    no Python, but what is still listed in Tools/xtask/python-files.txt
  compare-benchmarks REPORT [--baseline REPORT] [--budgets FILE] [--set NAME]
                                        exit code 1: slower or larger; 2: measured under other conditions
  compare-engines REFERENCE CANDIDATE [--benchmark FILE] [--sets NAMES] [--most N] [--jobs N] [--output FILE]
                                        the answers of two EngineRuntime.json, by hand (docs/rust-worker.md)
  check-retention REFERENCE CANDIDATE [--jobs N] [--output FILE]
                                        whether \"retention\": \"reserved\" may be the default (docs/rust-arrange.md)

Made from the repository
  generate-default-exclusions [--check | --render]
                                        the Swift file of the exclusions; --render: from standard input to output
  collect-licenses                      the texts of the application and the updater
  collect-rust-licenses [--development] [--output NEW_DIRECTORY]

Data of the app and the engine, from the sources in Data/sources.lock.json
  prepare-engine-data [--wikipedia] [--download-only]
                                        fetch the sources, and build the dictionary
  prepare-dictionary --output NEW_DIRECTORY [--seed-vocabulary FILE]
                                        only the dictionary; the numbers of the words in FILE stay
  generate-word-frequency               build/data/engine/frequency, after the dictionary
  generate-emoji --annotations FILE --emoji-test FILE --unidic DIRECTORY [--report FILE]
  generate-loanwords
  generate-postal-codes --archive FILE [--update-lock]

Steps of Scripts/build.sh
  configure-engine [--engine rust | --lattice] [--output DIRECTORY]
                                        the worker in Rust (docs/rust-worker.md); --lattice: the search alone
  embed-engine APP [--bundle-data]      the configuration of build/engine, for the engine inside of the app;
                                        --bundle-data: with its dictionaries and models, for release builds
  configure-update-bundle APP           public update configuration; UPDATE_FEED_URL, UPDATE_PUBLIC_KEY_FILE
  embed-sparkle APP                     the updater, signed with SIGNING_IDENTITY
  supply-chain sbom OUTPUT [--engine rust | --lattice]
                                        a CycloneDX list of everything in a build

Steps of Scripts/install.sh
  install-transaction begin STAGED DESTINATION BACKUP RECORD
  install-transaction rollback | commit RECORD
                                        exchange the installed app, or put the old one back
  check-saved-input-source APP          exit code 3: the input menu still has names of an old version;
                                        4: the input source was not added yet

Steps of Scripts/uninstall.sh
  uninstall-files [--dry-run] [--delete-data]
                                        remove the installed app; with --delete-data what it saved, too

Tests
  test-update-packaging                 sign updates with throwaway keys and refuse changed ones
  test-portable-core [macos | ios-simulator | windows] [--record]
                                        the engine in another process and in this one, against
                                        Tests/Fixtures/portable-candidates.json
  build-core-library macos | ios | ios-simulator | windows | xcframework
                                        the engine as a library, into build/portable
  make-test-dictionary NEW_DIRECTORY    a few made-up words
  check-ui-session                      exit code 77: the screen is locked
  serve-ime-fixture [--port PORT]       the pages that the probes in Tools/ type into, for a browser here
  run-test-app APP REPORT               open an app that tests itself, and read its report

Tests of the app installed on this Mac, by hand; without --run they only refuse
  test-install-recovery --run           replace the installed app for a while, make Scripts/install.sh
                                        fail on purpose, and check that the old one is back;
                                        build/qa/install-recovery
  test-installed-engine --run           the engine of the installed app against the conversion and
                                        symbol corpora; build/qa/install-runtime";

fn run(arguments: &[String]) -> Result<()> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = root.ancestors().nth(2).ok_or("Not in the repository")?;
    // On Windows the resolved form of a path is one that Swift does not know.
    let root = if cfg!(windows) {
        root.to_path_buf()
    } else {
        root.canonicalize()?
    };
    let Some((command, rest)) = arguments.split_first() else {
        return Err(Failure::usage(USAGE));
    };
    match command.as_str() {
        "supply-chain" => supply_chain::run(&root, rest),
        "check-architecture" => architecture::run(&root, rest),
        "check-python-files" => python_files::run(&root, rest),
        "compare-benchmarks" => benchmarks::run(rest),
        "compare-engines" => engines::run(&root, rest),
        "check-retention" => retention::run(&root, rest),
        "generate-default-exclusions" => exclusions::run(&root, rest),
        "collect-licenses" => licenses::collect(&root, rest),
        "collect-rust-licenses" => licenses::collect_rust(&root, rest),
        "prepare-engine-data" => engine_data::run(&root, rest),
        #[cfg(any(target_os = "macos", windows))]
        "prepare-dictionary" => prepare_dictionary::run(&root, rest),
        "generate-word-frequency" => word_frequency::run(&root, rest),
        "generate-emoji" => emoji::run(&root, rest),
        "generate-loanwords" => loanwords::run(&root, rest),
        "generate-postal-codes" => postal_codes::run(&root, rest),
        "configure-engine" => engine::configure(&root, rest),
        "embed-engine" => engine::embed(&root, rest),
        "configure-update-bundle" => updates::run(&root, rest),
        "embed-sparkle" => sparkle::run(&root, rest),
        #[cfg(unix)]
        "install-transaction" => install::run(rest),
        "check-saved-input-source" => input_sources::run(rest),
        #[cfg(unix)]
        "uninstall-files" => uninstall::run(rest),
        "test-update-packaging" => update_packaging::run(&root, rest),
        "test-portable-core" => portable::test(&root, rest),
        "build-core-library" => portable::build_library(&root, rest),
        "make-test-dictionary" => test_dictionary::run(rest),
        "check-ui-session" => ui::check_session(&root, rest),
        "serve-ime-fixture" => ime_fixture::run(&root, rest),
        "run-test-app" => ui::run_app(rest),
        #[cfg(unix)]
        "test-install-recovery" => installed::recovery(&root, rest),
        #[cfg(unix)]
        "test-installed-engine" => installed::engine(&root, rest),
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
