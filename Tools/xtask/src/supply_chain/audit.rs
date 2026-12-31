//! Known vulnerabilities of the pinned versions, from osv.dev.
use super::pins::{self, EXCEPTIONS, WORKSPACES};
use crate::date::Date;
use crate::failure::{Failure, Result};
use crate::json;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Asks with a body, or for what an address holds.
type Ask<'a> = &'a dyn Fn(&str, Option<&Value>) -> Result<Value>;

/// Only names and versions of public packages are sent.
pub fn audit(root: &Path, ask: Ask, today: Date) -> Result<Vec<String>> {
    let (mut problems, known) = pins::exceptions(root, today)?;
    // Name for the report, and ecosystem and name for osv.dev.
    let mut packages: Vec<(String, String, String, String)> = Vec::new();
    for workspace in &WORKSPACES {
        for found in pins::crates(root, workspace.lock)? {
            let system = "crates.io".to_string();
            let package = (
                system.clone(),
                found.name.clone(),
                found.version,
                found.name,
            );
            if !packages.contains(&package) {
                packages.push(package);
            }
        }
    }
    for found in pins::wheels(root)? {
        packages.push(("PyPI".into(), found.name.clone(), found.version, found.name));
    }
    for found in pins::swift_packages(root)? {
        let version = found.release()?.to_string();
        let address = found.short().to_string();
        packages.push(("Swift".into(), found.name, version, address));
    }
    let queries: Vec<Value> = packages
        .iter()
        .map(|(system, _, version, name)| {
            let system = if system == "Swift" {
                "SwiftURL"
            } else {
                system
            };
            json!({"package": {"ecosystem": system, "name": name}, "version": version})
        })
        .collect();
    let answer = ask(
        "https://api.osv.dev/v1/querybatch",
        Some(&json!({ "queries": queries })),
    )?;
    let answers = json::list(&answer, "results")?;
    if answers.len() != packages.len() {
        return Err("osv.dev did not answer for every package".into());
    }
    let mut used = BTreeSet::new();
    for ((system, name, version, _), answer) in packages.iter().zip(answers) {
        if json::says(answer.get("next_page_token")) {
            problems.push(format!(
                "{system} {name} {version}: more reports than fit in one answer"
            ));
        }
        let reports = match answer.get("vulns") {
            None => &Vec::new(),
            Some(_) => json::list(answer, "vulns")?,
        };
        for report in reports {
            let id = json::text(report, "id")?;
            let detail = ask(
                &format!("https://api.osv.dev/v1/vulns/{}", in_address(id)),
                None,
            )?;
            if json::says(detail.get("withdrawn")) {
                continue;
            }
            let aliases = detail["aliases"].as_array().into_iter().flatten();
            let accepted: BTreeSet<&str> = aliases
                .filter_map(Value::as_str)
                .chain([id])
                .filter(|name| known.contains_key(*name))
                .collect();
            if let Some(first) = accepted.first() {
                println!("Accepted until {}: {name} {version} {id}", known[*first]);
                used.extend(accepted.iter().map(|name| name.to_string()));
                continue;
            }
            let severity = detail["database_specific"]["severity"]
                .as_str()
                .unwrap_or("severity unknown");
            let summary = detail["summary"].as_str().unwrap_or_default();
            problems.push(format!(
                "{system} {name} {version}: {id} ({severity}) {summary}"
            ));
        }
    }
    for id in known.keys().filter(|id| !used.contains(*id)) {
        problems.push(format!("{EXCEPTIONS}: {id} is not needed any more"));
    }
    println!("{} packages looked up", packages.len());
    Ok(problems)
}

fn in_address(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// With the curl of the system, which checks certificates; without the user's
/// configuration of it, and without following an answer elsewhere.
pub fn ask(url: &str, body: Option<&Value>) -> Result<Value> {
    let mut command = Command::new("curl");
    command.args([
        "--disable",
        "--silent",
        "--show-error",
        "--fail",
        "--globoff",
    ]);
    command.args(["--proto", "=https", "--max-time", "30"]);
    command.args(["--header", "Content-Type: application/json"]);
    if body.is_some() {
        command.args(["--data-binary", "@-"]);
    }
    let mut running = command
        .args(["--url", url])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| Failure::from(format!("curl: {error}")))?;
    if let Some(mut input) = running.stdin.take() {
        if let Some(body) = body {
            input.write_all(body.to_string().as_bytes())?;
        }
    }
    let done = running.wait_with_output()?;
    if !done.status.success() {
        return Err(format!("{url}: no answer").into());
    }
    serde_json::from_slice(&done.stdout).map_err(|error| format!("{url}: {error}").into())
}

#[cfg(test)]
mod tests {
    use super::super::check::tests::{accept, copy, today};
    use super::*;

    /// One made-up report for numpy, with some fields changed.
    fn answers(changes: Value) -> impl Fn(&str, Option<&Value>) -> Result<Value> {
        move |url, body| {
            let Some(body) = body else {
                assert!(url.ends_with("/GHSA-1"));
                let mut detail = json!({"aliases": ["CVE-1"], "summary": "made up", "database_specific": {"severity": "HIGH"}});
                for (field, value) in changes.as_object().unwrap() {
                    detail[field] = value.clone();
                }
                return Ok(detail);
            };
            let results: Vec<Value> = json::list(body, "queries")?
                .iter()
                .map(|query| {
                    // Nothing but public names and versions leaves this computer.
                    let fields: Vec<&String> = query.as_object().unwrap().keys().collect();
                    assert_eq!(fields, ["package", "version"]);
                    let fields: Vec<&String> =
                        query["package"].as_object().unwrap().keys().collect();
                    assert_eq!(fields, ["ecosystem", "name"]);
                    match query["package"]["name"].as_str() {
                        Some("numpy") => json!({"vulns": [{"id": "GHSA-1"}]}),
                        _ => json!({}),
                    }
                })
                .collect();
            Ok(json!({ "results": results }))
        }
    }

    #[test]
    fn known_vulnerabilities_are_reported_unless_accepted() {
        let folder = copy();
        let found = |changes| audit(folder.root(), &answers(changes), today()).unwrap();
        let reported = found(json!({}));
        assert_eq!(reported.len(), 1);
        assert!(reported[0].contains("HIGH"));
        assert!(found(json!({"withdrawn": "2026-01-01"})).is_empty());
        accept(&folder, &[]);
        assert!(found(json!({})).is_empty());
        assert_eq!(found(json!({"aliases": []})).len(), 2);
        accept(&folder, &[("id", "GHSA-1")]);
        assert!(found(json!({"aliases": []})).is_empty());
        accept(&folder, &[("until", "2026-12-29")]);
        assert_eq!(found(json!({})).len(), 2);
        accept(&folder, &[("id", "CVE-2")]);
        assert_eq!(found(json!({})).len(), 2);
    }

    #[test]
    fn an_incomplete_answer_is_no_pass() {
        let folder = copy();
        let audit = |ask: Ask| audit(folder.root(), ask, today());
        assert!(audit(&|_, _| Ok(json!({"results": []}))).is_err());
        assert!(audit(&|_, _| Ok(json!({}))).is_err());
        assert!(audit(&|_, _| Err("no network".into())).is_err());
        let cut = |_: &str, body: Option<&Value>| {
            let count = json::list(body.unwrap(), "queries")?.len();
            Ok(json!({"results": vec![json!({"next_page_token": "x"}); count]}))
        };
        assert!(!audit(&cut).unwrap().is_empty());
    }

    #[test]
    fn both_programs_in_rust_are_looked_up_once_each() {
        let folder = copy();
        let names = std::cell::RefCell::new(Vec::new());
        let ask = |_: &str, body: Option<&Value>| {
            let queries = json::list(body.unwrap(), "queries")?;
            names
                .borrow_mut()
                .extend(queries.iter().map(Value::to_string));
            Ok(json!({"results": vec![json!({}); queries.len()]}))
        };
        assert!(audit(folder.root(), &ask, today()).unwrap().is_empty());
        let names = names.into_inner();
        for name in ["\"regex\"", "\"syn\"", "github.com/sparkle-project/Sparkle"] {
            assert!(names.iter().any(|query| query.contains(name)), "{name}");
        }
        let once: BTreeSet<&String> = names.iter().collect();
        assert_eq!(once.len(), names.len());
    }

    #[test]
    fn identifiers_cannot_change_the_address() {
        assert_eq!(in_address("GHSA-1_a.b~"), "GHSA-1_a.b~");
        assert_eq!(in_address("../a?b あ"), "..%2Fa%3Fb%20%E3%81%82");
    }
}
