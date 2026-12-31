//! Goes on with a comparison whose drawn candidates are labelled, by a model as a rule.
use super::{
    conditions::{adoption, decide, passed, ADOPTION},
    file, new,
    purpose::{audit, audit_manifest, draw_audit, invalid, purpose, Page, AUDITED},
    read_labels, text, PAGES_FORMAT,
};
use crate::{
    error::{about, refused, Error, Result},
    object, paths,
    sample::{self, Row},
    value::Value,
};
use std::path::Path;

const LARGEST: u64 = 1 << 28;

/// First without `answers`: draws what a person has to judge again, and says nothing of
/// how the engines do. Then with it, filled in. The conditions, the pages and the labels
/// have to be the same all along. `by` says which model made the labels.
pub fn judged(
    root: &Path,
    folder: &Path,
    labels: &Path,
    by: &str,
    answers: Option<&Path>,
) -> Result<Value> {
    if by.trim().is_empty() {
        return refused("say who made the labels: the model and its version");
    }
    let title = folder.file_name().unwrap_or_default().display().to_string();
    let read = |name: &str| -> Result<Value> {
        let bytes = paths::limited(root, &folder.join(name), LARGEST)?;
        Value::parse(&bytes)
            .map_err(|_| Error::Refused(format!("{title}: not a comparison to go on with")))
    };
    let mut report = read("report.json")?;
    let conditions = file(&root.join(ADOPTION))?;
    if text(&report["manifest"]["rules"]["sha256"]) != conditions {
        return refused(format!(
            "{title}: it was judged by other conditions than those of today"
        ));
    }
    let measured = text(&report["releasePages"]).to_owned();
    let place = folder.join("release-pages.json");
    if measured.is_empty() || !place.is_file() || file(&place)? != measured {
        return refused(format!(
            "{title}: no release holdout was measured, or its pages were changed"
        ));
    }
    let kept = read("release-pages.json")?;
    let pages: Option<Vec<Page>> = kept["pages"].items().map(Page::of).collect();
    let pages = pages.filter(|pages| !pages.is_empty() && text(&kept["format"]) == PAGES_FORMAT);
    let Some(pages) = pages else {
        return refused(format!("{title}: pages of another version"));
    };
    let rules = adoption(root, &root.join(ADOPTION))?;
    let known = read_labels(root, labels)?;
    let drawn = draw_audit(&pages, &known, &rules);
    let sha256 = file(labels)?;
    let manifest = audit_manifest(&drawn, &measured, &sha256, by, &conditions);
    let name = format!("audit-{}", &sha256[..12]);
    let beside = format!("{name}.json");
    let (mut found, mut checked) = (None, None);
    match answers {
        None => {
            if folder.join(&beside).exists() {
                return refused(format!(
                    "{name}.tsv is drawn already; give it filled in with --audit"
                ));
            }
            let rows: Vec<Row> = drawn.0.iter().cloned().map(Row::open).collect();
            let table = folder.join(format!("{name}.tsv"));
            new(root, &table, &sample::text(&rows))?;
            new(root, &folder.join(&beside), &(manifest.pretty(1) + "\n"))?;
        }
        Some(answers) => {
            if !folder.join(&beside).is_file() {
                return refused(format!("{beside}: the audit of these labels was not drawn here; leave --audit out first"));
            }
            if read(&beside)? != manifest {
                return refused(format!(
                    "{beside}: drawn from other pages, labels or conditions, or changed since"
                ));
            }
            let answers = read_labels(root, answers)?;
            checked = Some(audit(&pages, &known, &answers, &rules)?);
            found = Some(invalid(&pages, &known, &rules));
        }
    }
    let reason = format!("a person has to judge {name}.tsv: --audit FILE");
    let fresh = purpose(found.as_ref(), &rules, &reason, checked.as_ref());
    let mut all: Vec<Value> = report["conditions"].items().cloned().collect();
    for one in &fresh {
        let own = all.iter_mut().find(|other| other["name"] == one["name"]);
        match own {
            Some(own) => *own = one.clone(),
            None => {
                let name = text(&one["name"]);
                return refused(format!("{title}: it knows nothing of {name}"));
            }
        }
    }
    let file_name = |path: &Path| path.file_name().unwrap_or_default().display().to_string();
    report.set(
        "labels",
        object! {"file": file_name(labels), "sha256": &sha256, "by": by},
    );
    report.merge(&decide(all, &rules));
    let (Some(mut checked), Some(answers)) = (checked, answers) else {
        return Ok(report);
    };
    // Each set of labels that was tried is in the report, so that trying many shows.
    let mut tried = Vec::new();
    for entry in std::fs::read_dir(folder).map_err(about(folder))? {
        let name = entry.map_err(about(folder))?.file_name();
        let name = name.to_string_lossy().into_owned();
        if name.starts_with("audit-") && name.ends_with(".json") {
            tried.push(name);
        }
    }
    tried.sort_unstable();
    let audited = file(answers)?;
    checked.set("file", file_name(answers));
    checked.set("sha256", &audited);
    checked.set("drawnHere", tried);
    report.set("audit", checked);
    if fresh
        .iter()
        .any(|one| text(&one["name"]) == AUDITED && passed(one))
    {
        report.set("invalid", found);
    }
    let name = format!("report-judged-{}-{}.json", &sha256[..12], &audited[..12]);
    new(root, &folder.join(name), &(report.pretty(1) + "\n"))?;
    Ok(report)
}
