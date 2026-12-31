//! Where a spelling that is wanted for a made-up reading is lost: not made of the words
//! of the dictionary, left out by the search, put further down by the ranking, or taken
//! away by the app. Keeps nothing.
use crate::{
    child::{Lines, Silence},
    error::{refused, unusable, Error, Result},
    object,
    probe::{Answers, Typed},
    runtime::Runtime,
    store::fault,
    value::{Map, Value},
};
use std::{collections::BTreeSet, process::Command};
use unicode_normalization::UnicodeNormalization;

/// What each place means, for people.
fn meaning(place: &str) -> &'static str {
    match place {
        "not-made" => "not made of the words of the dictionary, nor of the reading itself",
        "not-searched" => "the search gave up, so where it is lost is not known",
        "search" => "left out by the search, or by a rule of the search",
        "ranking" => "put below what is asked for by the ranking",
        "app" => "taken away by the app: an exclusion, a rule or the length of the list",
        _ => "shown",
    }
}

/// The search program alone, with a trace, asked for one thing.
pub fn search(runtime: &Runtime, request: &Value, seconds: f64) -> Result<Value> {
    let mut command = Command::new(&runtime.search);
    command
        .args(runtime.search_arguments()?)
        .arg("--trace")
        .env_clear()
        .env("PATH", "/usr/bin:/bin");
    let failed = |why: String| Error::Unusable(format!("the search did not answer: {why}"));
    let mut lines = Lines::start(&mut command).map_err(|e| failed(e.to_string()))?;
    lines.send(request);
    let answer = lines.answer(seconds).map_err(|silence| match silence {
        Silence::Late => failed(format!("not within {seconds} seconds")),
        Silence::Ended => Error::Unusable("the search gave no answer".into()),
    })?;
    let answer = Value::parse(&answer)
        .map_err(|e| Error::Unusable(format!("the search answered no JSON: {e}")))?;
    if let Some(error) = fault(&answer) {
        return unusable(format!("the search: {error}"));
    }
    if answer["explanation"].as_map().is_none() {
        return unusable("the search does not explain; build it again");
    }
    Ok(answer)
}

/// For each way of asking, where the spelling is, or where it was lost.
fn places(made: &Value, observations: &Value, surface: &str) -> Value {
    let text = |value: &Value, name: &str| value[name].as_str().unwrap_or_default().to_owned();
    let list = |mode: &str, stage: &str| {
        let own = |o: &&Value| text(o, "mode") == mode && text(o, "stage") == stage;
        observations
            .items()
            .filter(|o| fault(o).is_none())
            .rfind(own)
    };
    let rank = |mode: &str, stage: &str| {
        let mut candidates = list(mode, stage)?["candidates"].items();
        let at = candidates.position(|c| c["surface"].as_str() == Some(surface))?;
        Some(at + 1)
    };
    let yes = |name: &str| made[name].as_bool() == Some(true);
    let modes: BTreeSet<String> = observations.items().map(|o| text(o, "mode")).collect();
    let mut found = Map::default();
    for mode in &modes {
        let Some(presented) = list(mode, "presented") else {
            continue;
        };
        let (shown, ranked) = (rank(mode, "presented"), rank(mode, "ranked"));
        let place = if shown.is_some() {
            "shown"
        } else if !yes("madeWithEveryHomophone") {
            "not-made"
        } else if !yes("searched") {
            "not-searched"
        } else if made["rank"].is_null() && rank("diagnostic", "decoder").is_none() {
            "search"
        } else if ranked.is_none() {
            "ranking"
        } else {
            "app"
        };
        found.set(
            mode,
            object! {
                "place": place, "rank": shown, "ranked": ranked, "searched": &made["rank"],
                "of": presented["candidates"].items().len(),
            },
        );
    }
    found.into()
}

pub fn explain(
    reading: &str,
    surface: &str,
    search: impl FnOnce(&Value) -> Result<Value>,
    probe: impl FnOnce() -> Result<Box<dyn Answers>>,
) -> Result<Value> {
    let surface: String = surface.trim().nfc().collect();
    if reading.trim().is_empty() || surface.is_empty() || surface.chars().count() > 512 {
        return refused("give a reading and the spelling that is wanted for it");
    }
    let request = object! {"reading": reading, "limit": 100usize, "explain": &surface};
    let made = search(&request)?["explanation"].clone();
    let modes = crate::candidate::MODES;
    let answer = probe()?.ask("explain", Typed::Reading(reading), &modes, 100)?;
    if let Some(error) = fault(&answer) {
        return refused(error);
    }
    let modes = places(&made, &answer["observations"], &surface);
    Ok(object! {"reading": &answer["reading"], "surface": surface, "made": made, "modes": modes})
}

pub fn describe(found: &Value) -> String {
    let made = &found["made"];
    let text = |value: &Value| {
        value
            .as_str()
            .map_or_else(|| value.line(), |text| text.to_owned())
    };
    let yes = |value: &Value| value.as_bool() == Some(true);
    let mut lines = vec![format!(
        "{} → {}",
        text(&found["reading"]),
        text(&found["surface"])
    )];
    let pieces = made["pieces"].items();
    if pieces.len() > 0 {
        let piece = |piece: &Value| {
            let (surface, reading) = (text(&piece["surface"]), text(&piece["reading"]));
            if yes(&piece["dictionary"]) {
                format!("{surface} ({reading}, {}.)", text(&piece["homophone"]))
            } else {
                format!("{surface} ({reading}, not in the dictionary)")
            }
        };
        let words = pieces.map(piece).collect::<Vec<_>>().join(" | ");
        let only = if yes(&made["made"]) {
            String::new()
        } else {
            let most = text(&made["homophones"]);
            format!("; only with more than {most} homophones")
        };
        lines.push(format!("  made of: {words}{only}"));
    } else {
        lines.push("  made of: nothing that the search has".into());
    }
    let where_found = match (&made["rank"], yes(&made["searched"])) {
        (Value::Null, true) => "not among 100".into(),
        (Value::Null, false) => "gave up".into(),
        (rank, _) => format!("{}. of 100", text(rank)),
    };
    lines.push(format!("  search:  {where_found}"));
    for (mode, item) in found["modes"].pairs() {
        let place = text(&item["place"]);
        let mut line = match place.as_str() {
            "shown" => format!("{}. of {}", text(&item["rank"]), text(&item["of"])),
            other => meaning(other).to_owned(),
        };
        if place == "app" {
            line += &format!(" (ranked {}.)", text(&item["ranked"]));
        }
        lines.push(format!("  {mode:11}{line}"));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(mode: &str, stage: &str, surfaces: &[&str]) -> Value {
        let candidates = surfaces
            .iter()
            .map(|surface| object! {"surface": *surface})
            .collect::<Value>();
        object! {"mode": mode, "stage": stage, "candidates": candidates}
    }

    fn made(change: &Value) -> Value {
        let mut made = object! {
            "made": true, "madeWithEveryHomophone": true, "homophones": Value::Null, "searched": true, "rank": 3usize,
            "pieces": vec![object! {"reading": "そしき", "surface": "祖式", "dictionary": true, "homophone": 3usize, "lexical": 20.0}],
        };
        made.merge(change);
        made
    }

    fn at(change: &Value, observations: Vec<Value>) -> String {
        places(&made(change), &observations.into(), "祖式")["conversion"]["place"]
            .as_str()
            .unwrap()
            .into()
    }

    #[test]
    fn each_place_where_it_is_lost() {
        let (both, one) = (["組織", "祖式"], ["組織"]);
        let decoder = || seen("diagnostic", "decoder", &both);
        let ranked = |list: &[&str]| seen("conversion", "ranked", list);
        let shown = |list: &[&str]| seen("conversion", "presented", list);
        let same = Value::map();
        assert_eq!(
            at(&same, vec![decoder(), ranked(&both), shown(&both)]),
            "shown"
        );
        assert_eq!(
            at(&same, vec![decoder(), ranked(&both), shown(&one)]),
            "app"
        );
        assert_eq!(
            at(&same, vec![decoder(), ranked(&one), shown(&one)]),
            "ranking"
        );
        let mut lost = object! {"rank": Value::Null};
        let without = seen("diagnostic", "decoder", &one);
        assert_eq!(at(&lost, vec![without, shown(&one)]), "search");
        lost.set("searched", false);
        assert_eq!(at(&lost, vec![shown(&one)]), "not-searched");
        lost.set("madeWithEveryHomophone", false);
        assert_eq!(at(&lost, vec![shown(&one)]), "not-made");
        // Shown though the search did not have it: added by the app, as dates are.
        assert_eq!(at(&lost, vec![shown(&both)]), "shown");
    }

    #[test]
    fn a_failed_stage_is_not_taken_for_absence() {
        let mut failed = seen("conversion", "presented", &[]);
        failed.set("error", "timeout");
        let found = places(&made(&Value::map()), &vec![failed].into(), "祖式");
        assert_eq!(found.pairs().len(), 0);
    }

    #[test]
    fn the_description_says_how_it_is_made() {
        let text = |change: &Value| {
            let made = made(change);
            let shown = vec![seen("conversion", "presented", &["組織", "祖式"])];
            let modes = places(&made, &shown.into(), "祖式");
            describe(
                &object! {"reading": "そしき", "surface": "祖式", "made": made, "modes": modes},
            )
        };
        let plain = text(&Value::map());
        assert!(plain.contains("祖式 (そしき, 3.)") && plain.contains("conversion 2. of 2"));
        let more = text(&object! {"made": false, "homophones": 30usize});
        assert!(more.contains("only with more than 30 homophones"));
    }

    #[test]
    fn nothing_to_explain_is_refused() {
        let long = "祖".repeat(513);
        for (reading, surface) in [("", "祖式"), ("そしき", " "), ("そしき", &long)] {
            let found = explain(reading, surface, |_| panic!(), || panic!());
            assert!(matches!(found, Err(Error::Refused(_))));
        }
    }
}
