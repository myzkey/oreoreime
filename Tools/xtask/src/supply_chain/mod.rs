//! What OreoreIME takes from others: packages, actions, dictionaries, models.
//! See docs/supply-chain.md.
mod assets;
mod audit;
mod check;
mod pins;
mod sbom;
mod workflow;

pub use assets::UNUSED;
pub use pins::{
    engine_crates, ASSETS, DEVELOPMENT_LICENSES, DEVELOPMENT_LOCKS, ENGINE_LICENSES, ENGINE_LOCK,
};

use crate::date::Date;
use crate::engine::Engine;
use crate::failure::{Failure, Result};
use crate::{files, json};
use std::path::Path;

pub fn run(root: &Path, arguments: &[String]) -> Result<()> {
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let (command, problems) = match arguments[..] {
        ["check"] => {
            let mut problems = check::check(root, Date::today())?;
            problems.extend(check::unknown_locks(&files::of_repository(root)?));
            ("check", problems)
        }
        ["audit"] => ("audit", audit::audit(root, &audit::ask, Date::today())?),
        ["assets"] => ("assets", assets::compare(root, Engine::chosen(None, false)?)?),
        ["assets", "--engine", name] => {
            let engine = Engine::chosen(Some(name), false)?;
            ("assets", assets::compare(root, engine)?)
        }
        ["assets", "--record"] => {
            assets::record(root)?;
            ("assets", Vec::new())
        }
        ["sbom", output] if !output.starts_with('-') => {
            write_sbom(root, output, Engine::chosen(None, false)?)?;
            ("sbom", Vec::new())
        }
        ["sbom", output, "--lattice"] => {
            write_sbom(root, output, Engine::Lattice)?;
            ("sbom", Vec::new())
        }
        ["sbom", output, "--engine", name] => {
            write_sbom(root, output, Engine::chosen(Some(name), false)?)?;
            ("sbom", Vec::new())
        }
        _ => {
            return Err(Failure::usage(
                "Usage: cargo xtask supply-chain check | audit | assets [--record | --engine NAME] | sbom OUTPUT [--lattice | --engine NAME]",
            ))
        }
    };
    if !problems.is_empty() {
        return Err(problems.join("\n").into());
    }
    println!("Supply chain {command}: passed");
    Ok(())
}

fn write_sbom(root: &Path, output: &str, engine: Engine) -> Result<()> {
    let list = sbom::sbom(root, engine)?;
    files::write(Path::new(output), json::indented(&list, 1))
}
