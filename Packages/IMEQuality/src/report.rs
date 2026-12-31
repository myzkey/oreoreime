//! Puts measurements into words: for the terminal and as a page.
use crate::{
    evaluate::{mode_name, SEEN_BY_PEOPLE, SHOWN, SIDES},
    value::Value,
};

const STYLE: &str = include_str!("report.css");

const NAMES: [(&str, &str); 14] = [
    ("top1", "Right answer first"),
    ("recall@8", "Right answer in the first 8"),
    ("recall@100", "Right answer in the list (at most 100)"),
    ("invalid@1", "First one wrong, of those known"),
    ("invalid@8", "Wrong in the first 8, of those known"),
    ("invalid_hit@8", "Inputs with a wrong one in the first 8"),
    ("coverage@8", "Known in the first 8"),
    ("invalid@100", "Wrong in the first 100, of those known"),
    (
        "invalid_hit@100",
        "Inputs with a wrong one in the first 100",
    ),
    ("coverage@100", "Known in the first 100"),
    ("false_rejection", "Right ones taken away by the app"),
    ("empty", "No candidates"),
    ("short", "Fewer than 8 candidates"),
    ("errors", "Errors"),
];
/// What is shown for each category.
const BY_CATEGORY: [&str; 10] = [
    "top1",
    "recall@8",
    "invalid@8",
    "invalid_hit@8",
    "coverage@8",
    "invalid@100",
    "invalid_hit@100",
    "false_rejection",
    "empty",
    "short",
];
const DIFFERENCES: [(&str, &str); 8] = [
    ("wrong_again", "Known to be wrong, and now in the first 8"),
    ("right_lost", "Right, and not in the list any more"),
    ("no_candidates", "No candidates any more"),
    ("right_lower", "Right answer further down"),
    ("right_higher", "Right answer further up"),
    ("wrong_gone", "Known to be wrong, and gone from the first 8"),
    ("moved_up", "Moved up in place of a wrong one"),
    (
        "unknown_new",
        "New in the first 8, and nobody has judged it",
    ),
];
const TITLES: [(&str, &str); 2] = [("open", "train and development"), ("holdout", "held out")];

pub fn percent(share: f64) -> String {
    format!("{:.1}%", share * 100.0)
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// As Python's `str`: for what may be a text or a number.
fn plain(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        Value::Null => "None".into(),
        other => other.line(),
    }
}

fn listed(value: &Value) -> String {
    value.items().map(text).collect::<Vec<_>>().join(", ")
}

fn rate(value: &Value) -> String {
    if value.is_null() {
        return "-".into();
    }
    let share = value["rate"].as_f64().map_or("   -  ".into(), percent);
    let mut found = format!("{share:>6} {}/{}", value["part"].line(), value["of"].line());
    if let Some(unknown) = value["unknown"].as_int().filter(|unknown| *unknown != 0) {
        found += &format!(" +{unknown}?");
    }
    found
}

fn time(value: &Value) -> String {
    value
        .as_f64()
        .map_or("-".into(), |time| format!("{time:.1} ms"))
}

fn around(run: &Value) -> String {
    let pairs = run["environment"].pairs();
    let found: Vec<String> = pairs
        .map(|(name, value)| format!("{name} {}", plain(value)))
        .collect();
    if found.is_empty() {
        return "environment not recorded".into();
    }
    found.join(", ")
}

fn place(mode: &str) -> String {
    format!("{mode}/{SHOWN}")
}

/// What was measured of all inputs of a side in one mode, if anything was.
fn all<'a>(side: &'a Value, mode: &str) -> Option<&'a Value> {
    side["places"][place(mode).as_str()].get("all")
}

fn modes_of(side: &Value) -> Vec<&'static str> {
    SEEN_BY_PEOPLE
        .into_iter()
        .filter(|mode| all(side, mode).is_some())
        .collect()
}

fn percentiles(times: &Value) -> String {
    format!(
        "{} first requests when loaded: p50 {}, p95 {}, longest {}",
        times["requests"].line(),
        time(&times["p50"]),
        time(&times["p95"]),
        time(&times["max"])
    )
}

pub fn lines(value: &Value, measured: &Value) -> Vec<String> {
    let run = &value["run"];
    let mut found = vec![format!(
        "{}, {} ({}), measurement {}",
        text(&value["dataset"]["name"]),
        text(&run["id"]),
        text(&run["status"]),
        &text(&value["id"])[..12]
    )];
    for (side, title) in TITLES {
        let part = &measured[side];
        let modes = modes_of(part);
        let (inputs, failed) = (part["inputs"].line(), part["failed"].line());
        let head: String = modes
            .iter()
            .map(|mode| format!("{:>28}", mode_name(mode)))
            .collect();
        found.extend([
            String::new(),
            format!("{title}: {inputs} inputs, {failed} failed"),
            format!("  {:44}{head}", ""),
        ]);
        for (name, words) in NAMES {
            let of = |mode: &&str| all(part, mode).map_or(&Value::Null, |all| &all[name]);
            let cells: String = modes
                .iter()
                .map(|mode| format!("{:>28}", rate(of(mode))))
                .collect();
            found.push(format!("  {words:44}{cells}"));
        }
        found.push(format!("  engine, {}", percentiles(&part["milliseconds"])));
    }
    found.extend([
        String::new(),
        "+n?: so many more that nobody has judged; they are in no rate".into(),
        around(run),
    ]);
    found
}

/// The same change in several modes is one line.
struct Change<'a> {
    row: &'a Value,
    modes: Vec<&'a str>,
}

impl Change<'_> {
    fn when(&self) -> String {
        if self.modes.len() == SEEN_BY_PEOPLE.len() {
            return "always".into();
        }
        self.modes.join(" / ")
    }

    fn at(&self, name: &str, nowhere: &str) -> String {
        let rank = self.row[name].as_int().filter(|rank| *rank != 0);
        rank.map_or(nowhere.into(), |rank| rank.to_string())
    }
}

fn together(rows: &Value) -> Vec<Change<'_>> {
    let mut found: Vec<Change> = Vec::new();
    let mut places = std::collections::HashMap::new();
    for row in rows.items() {
        let key = ["id", "surface", "before", "after"].map(|name| row[name].line());
        let place = *places.entry(key).or_insert(found.len());
        if place == found.len() {
            found.push(Change {
                row,
                modes: Vec::new(),
            });
        }
        found[place].modes.push(mode_name(text(&row["mode"])));
    }
    found
}

pub fn comparison(result: &Value, show: usize) -> Vec<String> {
    let under = &result["conditions"];
    let or_nothing = |value: &Value| Some(listed(value)).filter(|names| !names.is_empty());
    let mut found = vec![
        format!(
            "Baseline {} → {}",
            text(&result["baseline"]["run"]["id"]),
            text(&result["measured"]["run"]["id"])
        ),
        format!(
            "Changed: {}",
            or_nothing(&under["changed"]).unwrap_or("nothing".into())
        ),
    ];
    if under["labels_changed"].as_bool() == Some(true) {
        found.push("Labels were added or taken back since; both are judged by those of now".into());
    }
    let times = or_nothing(&under["times_differ_by"]);
    if let Some(names) = &times {
        found.push(format!(
            "Times cannot be compared: another or unknown {names}"
        ));
    }
    for (side, title) in TITLES {
        let [one, other] = ["baseline", "measured"].map(|of| &result[of]["metrics"][side]);
        for mode in SEEN_BY_PEOPLE {
            let (Some(before), Some(after)) = (all(one, mode), all(other, mode)) else {
                continue;
            };
            let changed: Vec<String> = NAMES
                .iter()
                .filter(|(name, _)| before[*name] != after[*name])
                .map(|(name, words)| {
                    let (before, after) = (rate(&before[*name]), rate(&after[*name]));
                    format!("  {words:44}{before:>26} →{after:>26}")
                })
                .collect();
            found.push(String::new());
            found.push(format!(
                "{title}, {}: {} of {} rates changed",
                mode_name(mode),
                changed.len(),
                NAMES.len()
            ));
            found.extend(changed);
        }
        if times.is_none() {
            let of = |name: &str| {
                let [one, other] = [one, other].map(|side| time(&side["milliseconds"][name]));
                format!("{name} {one} → {other}")
            };
            found.push(format!("  {title}, engine: {}, {}", of("p50"), of("p95")));
        }
    }
    for (name, words) in DIFFERENCES {
        let rows = together(&result["differences"][name]);
        let hidden = result["held_out"][name].as_int().unwrap_or(0);
        if rows.is_empty() && hidden == 0 {
            continue;
        }
        let more = if hidden == 0 {
            String::new()
        } else {
            format!(", and {hidden} held out")
        };
        found.extend([String::new(), format!("{words}: {}{more}", rows.len())]);
        found.extend(rows.iter().take(show).map(|change| {
            format!(
                "  {} → {}  {} → {}  ({})",
                text(&change.row["reading"]),
                text(&change.row["surface"]),
                change.at("before", "-"),
                change.at("after", "-"),
                change.when()
            )
        }));
        if rows.len() > show {
            let left = rows.len() - show;
            found.push(format!("  and {left} more; all of them are in the report"));
        }
    }
    found.push(String::new());
    let reasons = result["regressions"].items();
    found.extend(
        reasons
            .clone()
            .map(|reason| format!("Worse: {}", text(reason))),
    );
    found.push(if result["passed"].as_bool() == Some(true) {
        "No regression".into()
    } else {
        format!("{} regressions", reasons.len())
    });
    found
}

// As a page --------------------------------------------------------------

/// As Python's `html.escape`.
fn escape(text: &str) -> String {
    let mut found = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => found.push_str("&amp;"),
            '<' => found.push_str("&lt;"),
            '>' => found.push_str("&gt;"),
            '"' => found.push_str("&quot;"),
            '\'' => found.push_str("&#x27;"),
            c => found.push(c),
        }
    }
    found
}

/// The cells are markup already.
fn table(head: &[&str], rows: impl IntoIterator<Item = Vec<String>>, kind: &str) -> String {
    let head: String = head
        .iter()
        .map(|name| format!("<th>{}</th>", escape(name)))
        .collect();
    let row = |cells: Vec<String>| {
        let cells: String = cells
            .iter()
            .map(|cell| format!("<td>{cell}</td>"))
            .collect();
        format!("<tr>{cells}</tr>")
    };
    let rows: String = rows.into_iter().map(row).collect();
    format!("<div class=\"w\"><table class=\"{kind}\"><thead><tr>{head}</tr></thead><tbody>{rows}</tbody></table></div>")
}

fn cell(value: &Value) -> String {
    if value.is_null() {
        return "–".into();
    }
    let unknown = value["unknown"].as_int().filter(|unknown| *unknown != 0);
    let unknown = unknown.map_or(String::new(), |unknown| format!(", {unknown} unknown"));
    let share = value["rate"].as_f64().map_or("–".into(), percent);
    let (part, of) = (value["part"].line(), value["of"].line());
    format!("{share}<br><small>{part} of {of}{unknown}</small>")
}

fn measured_part(value: &Value, side: &str, title: &str) -> String {
    let part = &value[side];
    let mut places: Vec<String> = modes_of(part).into_iter().map(place).collect();
    let others = part["places"].pairs().map(|(name, _)| name.clone());
    places.extend(others.filter(|name| !name.ends_with(SHOWN)));
    let names: Vec<String> = places
        .iter()
        .filter_map(|place| place.split_once('/'))
        .map(|(mode, stage)| format!("{}, {stage}", mode_name(mode)))
        .collect();
    let mut head = vec![""];
    head.extend(names.iter().map(String::as_str));
    let rows = NAMES.iter().map(|(name, words)| {
        let cells = places
            .iter()
            .map(|place| cell(&part["places"][place.as_str()]["all"][*name]));
        std::iter::once(escape(words)).chain(cells).collect()
    });
    let mut found = format!(
        "<h2>{}</h2><p>{} inputs, {} failed.</p>{}",
        escape(title),
        part["inputs"].line(),
        part["failed"].line(),
        table(&head, rows, "")
    );
    let conversion = place("conversion");
    let main = places
        .iter()
        .find(|name| **name == conversion)
        .or(places.first());
    if let Some(main) = main {
        let words = |name: &str| {
            let found = NAMES.iter().find(|(other, _)| *other == name);
            found.map_or("", |(_, words)| *words)
        };
        let mut head = vec!["", "Inputs"];
        head.extend(BY_CATEGORY.map(words));
        let rows = part["places"][main.as_str()].pairs().map(|(group, rates)| {
            let cells = BY_CATEGORY.iter().map(|name| cell(&rates[*name]));
            [escape(group), rates["requests"].line()]
                .into_iter()
                .chain(cells)
                .collect()
        });
        let mode = main.split('/').next().unwrap_or_default();
        found += &format!(
            "<h3>By category: {}</h3>{}",
            escape(mode_name(mode)),
            table(&head, rows, "")
        );
    }
    found + &format!("<p>Engine, {}.</p>", percentiles(&part["milliseconds"]))
}

fn compared(result: &Value) -> String {
    let under = &result["conditions"];
    let mut found = if result["passed"].as_bool() == Some(true) {
        "<p class=\"good\">No regression</p>".into()
    } else {
        let reasons = result["regressions"].items().map(text);
        let reasons = reasons.map(|reason| format!("<li class=\"bad\">{}</li>", escape(reason)));
        format!("<ul>{}</ul>", reasons.collect::<String>())
    };
    let changed = Some(listed(&under["changed"])).filter(|names| !names.is_empty());
    found += &format!(
        "<p>Compared with {}. Changed: {}.",
        escape(text(&result["baseline"]["run"]["id"])),
        escape(&changed.unwrap_or("nothing".into()))
    );
    if under["labels_changed"].as_bool() == Some(true) {
        found += " Labels changed since, and both are judged by those of now.";
    }
    let times = listed(&under["times_differ_by"]);
    if !times.is_empty() {
        found += &format!(
            " Times cannot be compared: another or unknown {}.",
            escape(&times)
        );
    }
    found += "</p>";
    for (side, words) in TITLES {
        let [one, other] = ["baseline", "measured"].map(|of| &result[of]["metrics"][side]);
        for mode in SEEN_BY_PEOPLE {
            let (Some(before), Some(after)) = (all(one, mode), all(other, mode)) else {
                continue;
            };
            let rows = NAMES.iter().map(|(name, words)| {
                vec![escape(words), cell(&before[*name]), cell(&after[*name])]
            });
            found += &format!(
                "<h2>Before and after: {}, {words}</h2>{}",
                escape(mode_name(mode)),
                table(&["", "Before", "After"], rows, "")
            );
        }
    }
    for (name, words) in DIFFERENCES {
        let rows = together(&result["differences"][name]);
        let hidden = result["held_out"][name].as_int().unwrap_or(0);
        if rows.is_empty() && hidden == 0 {
            continue;
        }
        found += &format!("<h2>{}: {}</h2>", escape(words), rows.len());
        if hidden != 0 {
            found += &format!(
                "<p>{hidden} more are held out, and not shown so that nobody chooses by them.</p>"
            );
        }
        if !rows.is_empty() {
            let head = ["Reading", "Candidate", "When", "Before", "After"];
            let rows = rows.iter().map(|change| {
                vec![
                    escape(text(&change.row["reading"])),
                    escape(text(&change.row["surface"])),
                    escape(&change.when()),
                    change.at("before", "–"),
                    change.at("after", "–"),
                ]
            });
            found += &table(&head, rows, "t");
        }
    }
    found
}

pub fn page(value: &Value, measured: &Value, result: Option<&Value>) -> String {
    let title = escape(&format!(
        "Candidates of {}",
        text(&value["dataset"]["name"])
    ));
    let run = &value["run"];
    let mut body = format!(
        "<h1>{title}</h1><p class=\"s\">{}, {}, {}. {}.</p>",
        escape(text(&run["id"])),
        escape(text(&run["status"])),
        escape(text(&run["created"])),
        escape(&around(run))
    );
    body += &result.map(compared).unwrap_or_default();
    let titles = [
        "Train and development",
        "Held out: only for the last comparison",
    ];
    for (side, title) in SIDES.iter().zip(titles) {
        body += &measured_part(measured, side, title);
    }
    body += "<h2>How to read this</h2><p>A rate is only about what is known. Candidates that nobody has judged are counted as unknown and are in no rate, so a low share of wrong ones with many unknown says little. \
             An input that failed or had no candidates counts as one without its right answer. What people see (shown) ends after some thirty candidates; the engine alone was asked for up to a hundred.</p>\
             <h2>Made with</h2>";
    let prints = value["fingerprints"]
        .pairs()
        .map(|(name, hash)| (name.as_str(), hash));
    let more = [
        ("inputs", &value["dataset"]["inputs_sha256"]),
        ("measurement", &value["id"]),
    ];
    let rows = prints
        .chain(more)
        .map(|(name, hash)| vec![escape(name), format!("<code>{}</code>", escape(text(hash)))]);
    body += &table(&["Part", "SHA-256"], rows, "t");
    format!("<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{title}</title><style>{STYLE}</style></head><body>{body}</body></html>\n")
}
