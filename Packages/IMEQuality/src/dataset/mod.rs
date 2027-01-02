//! `ime-quality-rs dataset`: the evaluation sets (#136). See docs/quality-datasets.md.
mod build;
mod check;
mod derive;
mod item;
pub mod ledger;
mod overlap;
mod plan;
pub mod reading;
mod sources;
pub mod text;
mod trained;
mod wiki;

use crate::{
    arguments::Arguments,
    error::{refused, Error, Result},
    json,
    order::Order,
    paths, today,
};
use build::{Places, MANIFEST, SETS};
use item::Item;
use ledger::{Ledger, Set};
use oreoreime_core::sha256;
use plan::Collection;
use serde_json::Value;
use std::path::PathBuf;

/// What help says after the commands.
const OPTIONS: &str = "  --collection NAME datasets (default), or validity-next: new text for the
                    adoption of the new validity judge, apart from all of datasets
  --data DIR        what stands for build/ (default: build)
  --output DIR      the folder of the sets (default: quality/datasets in --data,
                    quality/validity-next-datasets for validity-next)
  --dictionary DIR  UniDic (default: data/engine/orthography in --data)
  --count N         how many to show (sample; default: 100)
  --draw NAME       another name draws another sample";

/// A command of `dataset`: its name, its line in help, the options it knows (each
/// with a value), and what it does. The one table for both help and what is run.
struct Command {
    name: &'static str,
    help: &'static str,
    options: &'static [&'static str],
    run: fn(&Call) -> Result<bool>,
}

const COMMANDS: &[Command] = &[
    Command {
        name: "steps",
        help: "dataset steps                          how the corpora are downloaded, as shell commands",
        options: &["collection"],
        run: |call| {
            let sources = plan::sources(&call.root, call.collection.sources)?.sources;
            println!("{}", steps(&sources));
            Ok(true)
        },
    },
    Command {
        name: "build",
        help: "dataset build  --corpora DIR           import, leave out, join, divide and draw the sets",
        options: &["collection", "data", "output", "dictionary", "corpora"],
        run: |call| {
            let corpora = PathBuf::from(call.arguments.need("corpora")?);
            let places = call.places(corpora);
            let made = build::run(&places, &mut call.reader()?, &call.output, &|m| {
                eprintln!("{m}")
            })?;
            println!("{}", summary(&made));
            Ok(true)
        },
    },
    Command {
        name: "check",
        help: "dataset check                          look at the finished sets again: overlap, form, hashes",
        options: &["collection", "data", "output", "dictionary"],
        run: |call| {
            let check::Found { problems, notes } = call.checked()?;
            notes.iter().for_each(|note| println!("{note}"));
            problems.iter().for_each(|problem| println!("{problem}"));
            if problems.is_empty() {
                println!("the sets are apart from each other and from all that existed");
            }
            Ok(problems.is_empty())
        },
    },
    Command {
        name: "summary",
        help: "dataset summary                        counts by set, category and source",
        options: &["collection", "data", "output"],
        run: |call| {
            println!("{}", summary(&call.manifest()?));
            Ok(true)
        },
    },
    Command {
        name: "sample",
        help: "dataset sample --set NAME --source ID  inputs to judge the readings by; never of a holdout",
        options: &["collection", "data", "output", "set", "source", "count", "draw"],
        run: |call| {
            println!("{}", sample(call)?);
            Ok(true)
        },
    },
    Command {
        name: "readings",
        help: "dataset readings --corpora DIR         how often the dictionary reads otherwise than people",
        options: &["collection", "data", "dictionary", "corpora"],
        run: |call| {
            let corpora = PathBuf::from(call.arguments.need("corpora")?);
            let mut reader = call.reader()?;
            for source in plan::sources(&call.root, call.collection.sources)?
                .sources
                .iter()
                .filter(|s| s.format == "ruby")
            {
                let records = sources::read(source, &call.root, &corpora)?;
                let found = check::readings(records.iter(), &mut reader)?;
                println!("{}: {found:?}", source.id);
            }
            Ok(true)
        },
    },
    Command {
        name: "record",
        help: "dataset record                         put the manifest and the hashes into the repository",
        options: &["collection", "data", "output", "dictionary"],
        run: |call| record(call).map(|()| true),
    },
    Command {
        name: "uses",
        help: "dataset uses                           which set was used when, for what, at which commit",
        options: &[],
        run: |call| {
            println!("{}", Ledger::read(&call.root)?.describe());
            Ok(true)
        },
    },
    Command {
        name: "use",
        help: "dataset use    --set NAME --purpose WHY [--by WHO]   note that a set is opened, or refuse",
        options: &["collection", "data", "output", "set", "purpose", "by"],
        run: |call| {
            let (mut ledger, hash) = (Ledger::read(&call.root)?, call.hash()?);
            let by = call.arguments.get("by").unwrap_or("ime-quality-rs");
            ledger.open(
                &hash,
                &today::commit(&call.root)?,
                call.arguments.need("purpose")?,
                by,
            )?;
            ledger.write(&call.root).map(|()| true)
        },
    },
    Command {
        name: "finish",
        help: "dataset finish --set NAME              note that the result of that use is known",
        options: &["collection", "data", "output", "set"],
        run: |call| {
            let mut ledger = Ledger::read(&call.root)?;
            ledger.finish(&call.hash()?)?;
            ledger.write(&call.root).map(|()| true)
        },
    },
    Command {
        name: "move",
        help: "dataset move   --sha256 HASH --reason WHY            make a spent set one for development",
        options: &["sha256", "reason"],
        run: |call| {
            let mut ledger = Ledger::read(&call.root)?;
            ledger.move_to_development(
                call.arguments.need("sha256")?,
                call.arguments.need("reason")?,
            )?;
            ledger.write(&call.root).map(|()| true)
        },
    },
];

/// What help says of `dataset`, and what wrong use of it is told.
pub fn help() -> String {
    let commands: Vec<&str> = COMMANDS.iter().map(|command| command.help).collect();
    format!("{}\n\n{OPTIONS}", commands.join("\n"))
}

struct Call {
    collection: Collection,
    arguments: Arguments,
    root: PathBuf,
    data: PathBuf,
    output: PathBuf,
}

impl Call {
    fn reader(&self) -> Result<reading::Reader> {
        let given = self.arguments.path("dictionary");
        reading::Reader::open(&given.unwrap_or_else(|| self.data.join("data/engine/orthography")))
    }

    fn places(&self, corpora: PathBuf) -> Places {
        Places {
            collection: self.collection,
            root: self.root.clone(),
            data: self.data.clone(),
            corpora,
        }
    }

    fn checked(&self) -> Result<check::Found> {
        check::run(
            &self.places(PathBuf::new()),
            &mut self.reader()?,
            &self.output,
        )
    }

    fn manifest(&self) -> Result<Value> {
        json::read(&self.output.join(MANIFEST))
    }

    /// The hash of a set by its name in the manifest.
    fn hash(&self) -> Result<String> {
        let name = self.arguments.need("set")?;
        let manifest = self.manifest()?;
        let found = manifest["sets"][name]["sha256"].as_str();
        found.map_or_else(
            || refused(format!("{name}: no such set")),
            |hash| Ok(hash.to_owned()),
        )
    }
}

/// Runs a command; false if it found something wrong. An option that the command
/// does not use is refused.
pub fn run(words: &[String]) -> Result<bool> {
    let (name, rest) = words.split_first().ok_or_else(|| Error::Usage(help()))?;
    let command = COMMANDS
        .iter()
        .find(|command| command.name == name)
        .ok_or_else(|| Error::Usage(help()))?;
    let arguments = Arguments::parse(rest, command.options)?;
    let root = paths::root()?;
    let collection = Collection::named(arguments.get("collection").unwrap_or("datasets"))?;
    let data = arguments.path("data").unwrap_or_else(|| root.join("build"));
    let output = arguments
        .path("output")
        .unwrap_or_else(|| data.join(collection.folder));
    let call = Call {
        collection,
        arguments,
        root,
        data,
        output,
    };
    (command.run)(&call)
}

/// Shell commands, to be read before they are run. Nothing is downloaded here.
fn steps(sources: &[plan::Source]) -> String {
    let mut text =
        String::from("# In a new, empty folder. Nothing that is downloaded is run.\nset -eu\n");
    for source in sources.iter().filter(|source| !source.own) {
        text += &format!(
            "\n# {} ({}, {})\nmkdir -p {}\n",
            source.name, source.license, source.home, source.id
        );
        let mut last = None;
        for file in &source.files {
            let Some(url) = &file.url else { continue };
            let Some(unpack) = &file.unpack else {
                text += &format!("curl -fsSL -o {} '{url}'\n", file.file);
                text += &format!("echo '{}  {}' | shasum -a 256 -c\n", file.sha256, file.file);
                continue;
            };
            if last != Some(url) {
                let hash = file.download_sha256.as_deref().unwrap_or_default();
                text += &format!("curl -fsSL -o {}/download '{url}'\n", source.id);
                text += &format!("echo '{hash}  {}/download' | shasum -a 256 -c\n", source.id);
                last = Some(url);
            }
            text += &format!("(cd {} && {unpack})\n", source.id);
        }
    }
    text.trim_end().to_owned()
}

fn summary(manifest: &Value) -> String {
    let mut lines = Vec::new();
    let count = |value: &Value| value.as_u64().unwrap_or(0);
    let list = |value: &Value| -> String {
        let pairs = value.as_object().into_iter().flatten();
        pairs
            .map(|(name, n)| format!("{name} {n}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    for (set, _) in SETS {
        let about = &manifest["sets"][set];
        lines.push(format!(
            "{set}: {} inputs, {} families",
            count(&about["inputs"]),
            count(&about["families"])
        ));
        for (category, part) in about["categories"].as_object().into_iter().flatten() {
            // What a model wrote is counted apart, always.
            lines.push(format!(
                "  {category:13} {:6} inputs {:6} families  written by: {}; from: {}",
                count(&part["inputs"]),
                count(&part["families"]),
                list(&part["written_by"]),
                list(&part["sources"])
            ));
            // Meeting talk and mail that a model wrote are not the same thing.
            for (writer, own) in part["by_writer"].as_object().into_iter().flatten() {
                if category == "business" {
                    lines.push(format!(
                        "    written by {writer:7} {:6} inputs {:6} families",
                        count(&own["inputs"]),
                        count(&own["families"])
                    ));
                }
            }
        }
    }
    for source in manifest["sources"].as_array().into_iter().flatten() {
        lines.push(format!(
            "{} ({}): {} sentences, {} candidates; left out: {}",
            source["id"].as_str().unwrap_or("?"),
            source["license"].as_str().unwrap_or("?"),
            count(&source["sentences"]),
            count(&source["candidates"]),
            list(&source["left_out"])
        ));
    }
    lines.join("\n")
}

/// Inputs of a source as the dictionary read them, to count wrong readings.
fn sample(call: &Call) -> Result<String> {
    let (set, source) = (call.arguments.need("set")?, call.arguments.need("source")?);
    if !matches!(set, "development" | "inspected") {
        return refused(format!("{set}: not to be looked at"));
    }
    let file = SETS
        .iter()
        .find(|(name, _)| *name == set)
        .map_or("", |(_, file)| file);
    let mut items: Vec<Item> = json::read(&call.output.join(file))?;
    items.retain(|item| item.source == source && item.from.is_none());
    let draw = call.arguments.get("draw").unwrap_or("sample");
    Order::new(136, build::DRAWING).sort(draw, &mut items, |item| &item.id);
    items.truncate(call.arguments.number("count", 100)?);
    let lines = items
        .iter()
        .map(|item| format!("{}\t{}\t{}", item.id, item.surface, item.reading));
    Ok(lines.collect::<Vec<_>>().join("\n"))
}

fn record(call: &Call) -> Result<()> {
    let problems = call.checked()?.problems;
    if !problems.is_empty() {
        return refused(format!("not recorded: {}", problems.join("; ")));
    }
    let manifest = call.manifest()?;
    let mut ledger = Ledger::read(&call.root)?;
    let named = |file: &str| format!("{}/{file}", call.collection.name);
    for (_, file) in SETS {
        ledger.replace_unused(&named(file));
    }
    for (role, file) in SETS {
        let about = &manifest["sets"][role];
        let bytes = paths::read(&call.output.join(file))?;
        let hash = sha256::hex(&bytes);
        if about["sha256"] != hash {
            return refused(format!("{file} is not the one of the manifest"));
        }
        let inputs = about["inputs"].as_u64().unwrap_or(0) as usize;
        // A collection need not have every kind of set.
        if role == "inspected" || inputs == 0 {
            continue;
        }
        let name = named(file);
        ledger.add(
            hash,
            Set {
                name,
                role: role.into(),
                inputs,
                made: today::date(),
                moved: None,
            },
        )?;
    }
    paths::write(
        &call.root,
        &call.root.join(call.collection.kept),
        json::pretty(&manifest)?.as_bytes(),
        &[call.collection.kept],
    )?;
    ledger.write(&call.root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn the_steps_check_what_they_download() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for collection in plan::COLLECTIONS {
            let all = plan::sources(&root, collection.sources).unwrap().sources;
            let text = steps(&all);
            assert_eq!(
                text.matches("curl ").count(),
                text.matches("shasum -a 256 -c").count()
            );
            assert!(all
                .iter()
                .filter(|s| !s.own)
                .all(|s| text.contains(&format!("mkdir -p {}\n", s.id))));
        }
    }

    #[test]
    fn help_lists_every_command() {
        let help = help();
        for (at, command) in COMMANDS.iter().enumerate() {
            assert!(command
                .help
                .starts_with(&format!("dataset {} ", command.name)));
            assert!(help.contains(command.help), "{}", command.name);
            assert!(COMMANDS[at + 1..]
                .iter()
                .all(|other| other.name != command.name));
        }
        let Err(Error::Usage(told)) = run(&["nothing".to_owned()]) else {
            panic!("a command that is not there");
        };
        assert_eq!(told, help);
    }

    /// Also an option that another command of `dataset` knows.
    #[test]
    fn every_command_refuses_what_it_does_not_know() {
        let words = |line: &str| -> Vec<String> { line.split(' ').map(str::to_owned).collect() };
        let all = [
            "corpora",
            "set",
            "source",
            "sha256",
            "collection",
            "json",
            "database",
        ];
        for command in COMMANDS {
            let unknown = all.iter().filter(|name| !command.options.contains(name));
            for name in unknown.chain(&["no-such-option"]) {
                let line = format!("{} --{name} x", command.name);
                let Err(Error::Usage(message)) = run(&words(&line)) else {
                    panic!("{line}");
                };
                assert!(message.contains("not known here"), "{line}: {message}");
            }
        }
    }

    #[test]
    fn the_collections_keep_apart() {
        let all = plan::COLLECTIONS;
        for (at, one) in all.iter().enumerate() {
            for other in &all[at + 1..] {
                let files = |c: &Collection| [c.name, c.sources, c.plan, c.kept, c.folder];
                assert!(files(one).iter().all(|file| !files(other).contains(file)));
            }
            assert_eq!(Collection::named(one.name).unwrap(), *one);
        }
        assert!(Collection::named("nothing").is_err());
    }
}
