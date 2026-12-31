//! Pull requests of strangers run the workflows, so these may neither write nor
//! know a secret.
use crate::text::lines;
use regex::Regex;

pub fn problems(text: &str) -> Vec<String> {
    let pattern = |text: &str| Regex::new(text).expect("a valid pattern");
    let (uses, pinned) = (
        pattern(r"^\s*(?:- )?uses:\s*(\S+)"),
        pattern("@[0-9a-f]{40}$"),
    );
    let mut problems = Vec::new();
    let code: Vec<&str> = lines(text)
        .into_iter()
        .map(|line| line.split(" #").next().unwrap_or_default().trim_end())
        .collect();
    for line in &code {
        if let Some(action) = uses.captures(line).map(|found| found[1].to_string()) {
            if !action.starts_with("./") && !pinned.is_match(&action) {
                problems.push(format!("{action} is not pinned to a commit"));
            }
        }
    }
    let code = code.join("\n");
    for forbidden in [
        "pull_request_target",
        "workflow_run",
        "secrets.",
        "secrets[",
        "write-all",
    ] {
        if code.contains(forbidden) {
            problems.push(format!("uses {forbidden}"));
        }
    }
    // Only what is merged may publish the site, and nothing else may be written.
    let published = !code.contains("pull_request")
        && pattern(r"(?m)^on:\n  push:\n    branches: \[main\]$").is_match(&code);
    let writes_more = pattern(r#"([\w-]*)["']?\s*:\s*["']?write\b"#)
        .captures_iter(&code)
        .any(|found| !(published && matches!(&found[1], "pages" | "id-token")));
    if !pattern(r"(?m)^permissions:\n  contents: read$").is_match(&code) || writes_more {
        problems.push("has more than permission to read".into());
    }
    if code.matches("actions/checkout@").count()
        != code.matches("persist-credentials: false").count()
    {
        problems.push("leaves the token in the checkout".into());
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::problems;

    fn workflow() -> String {
        format!("permissions:\n  contents: read\njobs:\n  a:\n    steps:\n      - uses: actions/checkout@{} # v4\n        with:\n          persist-credentials: false\n", "a".repeat(40))
    }

    #[test]
    fn workflows_may_only_read() {
        let good = workflow();
        assert!(problems(&good).is_empty());
        let commit = format!("@{}", "a".repeat(40));
        for (old, new) in [
            (commit.as_str(), "@v4"),
            (&commit, "@v4 #@aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
            ("contents: read", "contents: write"),
            ("contents: read", "contents: read\n  issues: 'write'"),
            ("permissions:\n  contents: read\n", ""),
            ("permissions:", "permissions: write-all\nother:"),
            ("permissions:", "on: pull_request_target\npermissions:"),
            ("permissions:", "on: workflow_run\npermissions:"),
            ("jobs:", "env:\n  KEY: ${{ secrets.KEY }}\njobs:"),
            ("jobs:", "env:\n  KEY: ${{ secrets['KEY'] }}\njobs:"),
            ("          persist-credentials: false\n", ""),
            (
                "    steps:",
                "    permissions:\n      id-token: write\n    steps:",
            ),
            // YAML ends a line at a lone carriage return, too.
            (
                "    steps:\n",
                "    steps:\n      - run: a\r      - uses: other/action@v1\n",
            ),
        ] {
            assert!(good.contains(old), "{old}");
            assert!(!problems(&good.replace(old, new)).is_empty(), "{new}");
        }
        let comment = good.replace("jobs:", "jobs: # without secrets.KEY");
        assert!(problems(&comment).is_empty());
    }

    #[test]
    fn only_what_is_merged_may_publish_the_site() {
        let site = format!(
            "on:\n  push:\n    branches: [main]\n{}",
            workflow().replace(
                "    steps:",
                "    permissions:\n      pages: write\n      id-token: write\n    steps:"
            )
        );
        assert!(problems(&site).is_empty());
        for (old, new) in [
            ("pages: write", "contents: write"),
            ("pages: write", "packages: write"),
            ("[main]", "['**']"),
            ("    branches: [main]\n", ""),
            ("on:\n", "on:\n  pull_request:\n"),
            ("pages: write", "\"contents\": \"write\""),
        ] {
            assert!(site.contains(old), "{old}");
            assert!(!problems(&site.replace(old, new)).is_empty(), "{new}");
        }
    }
}
