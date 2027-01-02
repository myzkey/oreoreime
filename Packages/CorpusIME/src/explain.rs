//! Why a spelling is or is not among the candidates: for development only, and
//! only when asked for with a trace. Nothing of it is kept.
//!
//! Besides how the spelling can be made of the words of the dictionary, the
//! search is run once more, held to the spelling: what it costs there, word by
//! word and feature by feature, tells a path that the beam lost from one that
//! scores worse than what the search keeps. Without a diagnosis nothing of it
//! runs; a search only asks whether it is held, and whether its time is up.
use crate::{
    normalize, rendered, search::SearchParams, Engine, Features, Node, Word, CANCELLED, TOO_LARGE,
};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use unicode_normalization::UnicodeNormalization;

/// What each feature of a path is, in the order of `Features`.
pub const FEATURES: [&str; 9] = [
    "lexical",
    "connection",
    "spelling",
    "characters",
    "words",
    "tokens",
    "kanji",
    "unknownKana",
    "content",
];
/// The most a diagnosis may take, unless the request says less.
pub const BUDGET: Duration = Duration::from_secs(20);
/// The beam of a search held to one spelling: few paths are left, so it is wide.
const HELD_BEAM: usize = 8192;

/// State of a diagnosis in the engine. Empty in an ordinary search.
#[derive(Default)]
pub struct Diagnosis {
    /// The spelling looked for, and whether the search is held to it.
    wanted: Option<Vec<char>>,
    held: bool,
    deadline: Option<Instant>,
    /// Where the search reached the end with the spelling, before its rules.
    pub found: Option<Found>,
    /// How the last search was done: with kana runs, with a smaller beam, and
    /// how many paths reached the end before the rules.
    pub unknown_runs: bool,
    pub reduced: bool,
    pub finals: usize,
}
/// A path that spells what is looked for, and which rules of the search kept it.
pub struct Found {
    pub path: Value,
    pub whole_words: bool,
    pub kept: bool,
}
impl Diagnosis {
    pub fn held(&self) -> bool {
        self.held
    }
    pub fn looking(&self) -> bool {
        self.wanted.is_some()
    }
    pub fn overdue(&self) -> bool {
        self.deadline.is_some_and(|d| Instant::now() >= d)
    }
    fn look_for(&mut self, wanted: &[char], held: bool) {
        (self.wanted, self.held, self.found) = (Some(wanted.to_vec()), held, None);
    }
    fn stop_looking(&mut self) -> Option<Found> {
        (self.wanted, self.held) = (None, false);
        self.found.take()
    }
    /// The best path at the end that spells what is looked for.
    pub(crate) fn watched(&self, ids: &[usize], arena: &[Node]) -> Option<usize> {
        let wanted = self.wanted.as_ref()?;
        ids.iter()
            .copied()
            .find(|id| rendered(arena, *id).nfc().eq(wanted.iter().copied()))
    }
    /// How much of the spelling each path before `pos` spells; only when held.
    pub(crate) fn spelled(&self, previous: &[usize], arena: &[Node]) -> Option<Vec<usize>> {
        if !self.held {
            return None;
        }
        Some(
            previous
                .iter()
                .map(|id| rendered(arena, *id).nfc().count())
                .collect(),
        )
    }
    /// Which of those paths may go on with `surface`.
    pub fn allowed(&self, spelled: &[usize], surface: &str, finals: bool) -> Vec<bool> {
        let wanted = self.wanted.as_deref().unwrap_or_default();
        let text: Vec<char> = surface.nfc().collect();
        spelled
            .iter()
            .map(|done| {
                *done <= wanted.len()
                    && wanted[*done..].starts_with(&text)
                    && (!finals || done + text.len() == wanted.len())
            })
            .collect()
    }
}

/// The words of a path: where each reads, how it is made, and what it adds to
/// each feature. The last word also carries the end of the text.
pub(crate) fn path(arena: &[Node], mut id: usize, reading: &[char]) -> Value {
    let (mut pieces, mut end) = (Vec::new(), reading.len());
    while id != 0 {
        let n = &arena[id];
        let start = n.start as usize;
        let added: Vec<f64> = n
            .features
            .iter()
            .zip(arena[n.prev].features)
            .map(|(a, b)| a - b)
            .collect();
        pieces.push(json!({
            "reading": reading[start..end].iter().collect::<String>(),
            "start": start,
            "end": end,
            "surface": &*n.word,
            "origin": match n.structural {
                0 => "dictionary",
                1 if n.word.chars().count() > 1 => "kana-run",
                1 => "kana",
                2 => "as-typed",
                _ => "number",
            },
            "left": n.left,
            "right": n.right,
            "features": added,
        }));
        (end, id) = (start, n.prev);
    }
    pieces.reverse();
    Value::Array(pieces)
}

/// One word of a path: its reading, spelling, left context and how it is made
/// (`Node::structural`).
pub(crate) type PathWord = (String, String, u16, u8);

/// The words of a path in order, shorter than `path`: for every candidate.
pub(crate) fn steps(arena: &[Node], mut id: usize, reading: &[char]) -> Vec<PathWord> {
    let (mut found, mut end) = (Vec::new(), reading.len());
    while id != 0 {
        let n = &arena[id];
        let start = n.start as usize;
        found.push((
            reading[start..end].iter().collect(),
            n.word.to_string(),
            n.left,
            n.structural,
        ));
        (end, id) = (start, n.prev);
    }
    found.reverse();
    found
}

/// Each feature times its weight, by name.
fn contributions(features: &Features, weights: &Features) -> Value {
    FEATURES
        .iter()
        .zip(features.iter().zip(weights))
        .map(|(name, (f, w))| (name.to_string(), json!(f * w)))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// Why a search gave no answer: its time, its room, or something else.
fn limit(engine: &Engine, error: &str) -> String {
    if error == CANCELLED && engine.diagnosis.overdue() {
        "time".into()
    } else if error == TOO_LARGE {
        "nodes".into()
    } else {
        error.into()
    }
}

/// The search held to `wanted`, as the ordinary one was done for this reading.
fn hold(
    engine: &mut Engine,
    input: &str,
    reading: &[char],
    wanted: &[char],
    unknown_runs: bool,
) -> Value {
    let params = SearchParams {
        unknown_runs,
        unknown_threshold: None,
        beam: HELD_BEAM,
        ..engine.params
    };
    engine.diagnosis.look_for(wanted, true);
    let result = engine.candidates_with(input, 100, params);
    let found = engine.diagnosis.stop_looking();
    // As the search weighed it.
    let weighed = SearchParams {
        weights: engine.weights_for(&normalize(input)).0,
        ..params
    };
    let reduced = engine.diagnosis.reduced;
    match (result, found) {
        (Err(e), _) => json!({ "reached": null, "limit": limit(engine, &e) }),
        (Ok(_), Some(mut found)) => {
            joined(engine, reading, &mut found.path);
            // Its own words add up to what it costs, rules or not.
            let mut sum = [0.0; 9];
            for piece in found.path.as_array().into_iter().flatten() {
                let added = piece["features"].as_array().into_iter().flatten();
                for (s, v) in sum.iter_mut().zip(added) {
                    *s += v.as_f64().unwrap_or(0.0);
                }
            }
            json!({
                "reached": true,
                "score": weighed.score(&sum),
                "features": sum,
                "contributions": contributions(&sum, &weighed.weights),
                "path": found.path,
                "reducedBeam": reduced,
            })
        }
        (Ok(_), None) => json!({ "reached": false, "reducedBeam": reduced }),
    }
}

fn is_katakana(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| ('ァ'..='ヺ').contains(&c) || c == 'ー')
}

/// Katakana cut off a borrowed word, as デー of デー多: for each piece of
/// katakana, the borrowed word of the dictionary that it makes with the one or
/// two words after it, or the one before it.
fn joined(engine: &mut Engine, reading: &[char], path: &mut Value) {
    let Some(pieces) = path.as_array_mut() else {
        return;
    };
    let spans: Vec<(usize, usize, String)> = pieces
        .iter()
        .map(|p| {
            let at = |k: &str| p[k].as_u64().unwrap_or(0) as usize;
            (
                at("start"),
                at("end"),
                p["surface"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect();
    for (i, (_, _, surface)) in spans.iter().enumerate() {
        if !is_katakana(surface) || spans.len() < 2 {
            continue;
        }
        let ranges = [(i, i + 1), (i, i + 2), (i.wrapping_sub(1), i)];
        for (from, to) in ranges {
            if from >= spans.len() || to >= spans.len() {
                continue;
            }
            let key: String = reading[spans[from].0..spans[to].1].iter().collect();
            let Ok(found) = engine.db.words(&key) else {
                continue;
            };
            if let Some(word) = found.words.iter().find(|w| is_katakana(&w.surface)) {
                pieces[i]["joins"] = json!(&*word.surface);
                break;
            }
        }
    }
}

/// How `surface` can be made of the words that the search may take for
/// `reading`, with the homophones it takes and with all of them; where the
/// search puts it; and what it and the first candidate cost, held to each.
pub fn explain(
    engine: &mut Engine,
    input: &str,
    surface: &str,
    budget: Option<Duration>,
) -> Result<Value, String> {
    let reading: Vec<char> = normalize(input).chars().collect();
    // As written: the reading is normalized, a spelling only composed.
    let wanted: Vec<char> = surface.nfc().collect();
    if reading.is_empty() || reading.len() > 256 || wanted.is_empty() || wanted.len() > 512 {
        return Err("Invalid input".into());
    }
    let budget = budget.unwrap_or(BUDGET).min(BUDGET);
    let started = Instant::now();
    engine.diagnosis.deadline = Some(started + budget);
    let found = diagnose(engine, input, &reading, &wanted);
    engine.diagnosis = Default::default();
    let mut found = found?;
    found["limits"]["budgetMilliseconds"] = json!(budget.as_millis() as u64);
    found["milliseconds"] = json!(started.elapsed().as_secs_f64() * 1000.0);
    Ok(found)
}

fn diagnose(
    engine: &mut Engine,
    input: &str,
    reading: &[char],
    wanted: &[char],
) -> Result<Value, String> {
    let limited = engine.params.homophones;
    let within = pieces(engine, reading, wanted, limited)?;
    let all = match &within {
        Some(_) => None,
        None => pieces(engine, reading, wanted, usize::MAX)?,
    };
    let text: String = wanted.iter().collect();
    engine.diagnosis.look_for(wanted, false);
    let searched = engine.candidates(input, 100);
    let ended = engine.diagnosis.stop_looking();
    let (unknown_runs, reduced, finals) = (
        engine.diagnosis.unknown_runs,
        engine.diagnosis.reduced,
        engine.diagnosis.finals,
    );
    let (rank, pool, first, stopped) = match &searched {
        Ok((surfaces, alternatives)) => {
            let same = |s: &str| s.nfc().collect::<String>() == text;
            let at = alternatives.iter().position(|a| same(&a.surface));
            let pool = json!({
                "size": alternatives.len(),
                "beforeRules": finals,
                "full": finals >= engine.params.pool,
                "cutoff": alternatives.last().map(|a| a.score),
                "index": at.map(|i| i + 1),
                // Whether it reached the end, and which rules of the search kept it.
                "ended": ended.is_some(),
                "keptByWholeWords": ended.as_ref().map(|f| f.whole_words),
                "keptByLoneKatakana": ended.as_ref().map(|f| f.kept),
                "score": at.map(|i| alternatives[i].score),
            });
            let first = alternatives
                .first()
                .map(|a| (a.surface.nfc().collect::<Vec<char>>(), a.score, a.features));
            (
                surfaces.iter().position(|s| same(s)).map(|r| r + 1),
                pool,
                first,
                None,
            )
        }
        Err(e) => (None, Value::Null, None, Some(limit(engine, e))),
    };
    let weights = engine.weights_for(&normalize(input)).0;
    let path = within.as_ref().or(all.as_ref());
    // Only what can be made at all is held to; the rest is not made.
    let reference = match (path, &stopped) {
        (Some(_), None) => hold(engine, input, reading, wanted, unknown_runs),
        _ => Value::Null,
    };
    let first = match (first, &stopped) {
        (Some((spelled, score, features)), None) => {
            let mut held = hold(engine, input, reading, &spelled, unknown_runs);
            held["surface"] = json!(spelled.iter().collect::<String>());
            // As the search scored it, which a held search must repeat.
            held["searchScore"] = json!(score);
            held["searchFeatures"] = json!(features);
            held
        }
        _ => Value::Null,
    };
    // A spelling not made of the words of its reading may be written for another.
    let elsewhere = if path.is_none() {
        engine.readings(&text, 5).unwrap_or_default()
    } else {
        Vec::new()
    };
    Ok(json!({
        "made": within.is_some(),
        "madeWithEveryHomophone": path.is_some(),
        "homophones": (limited != usize::MAX).then_some(limited),
        "pieces": path.map(|p| describe(engine, reading, p)).transpose()?,
        "searched": searched.is_ok(),
        "stopped": stopped,
        "rank": rank,
        "pool": pool,
        "reference": reference,
        "first": first,
        "readingsOfSurface": elsewhere,
        "features": FEATURES,
        "weights": weights,
        "limits": {
            "beam": engine.params.beam,
            "heldBeam": HELD_BEAM,
            "pool": engine.params.pool,
            "homophones": (limited != usize::MAX).then_some(limited),
            "nodes": engine.nodes,
            "unknownRuns": unknown_runs,
            "reducedBeam": reduced,
        },
    }))
}

/// One way through, with the lowest dictionary cost: (start, end, word).
type Path = Vec<(usize, usize, Word)>;
/// The cheapest way to a state: (cost, start, spelled before, word).
type Step = Option<(f64, usize, usize, Word)>;

pub(crate) fn pieces(
    engine: &mut Engine,
    reading: &[char],
    wanted: &[char],
    homophones: usize,
) -> Result<Option<Path>, String> {
    // best[pos][done]: the cheapest way to read `pos` characters as `done` of the spelling.
    let mut best: Vec<Vec<Step>> = vec![vec![None; wanted.len() + 1]; reading.len() + 1];
    let mut reached = vec![false; reading.len() + 1];
    reached[0] = true;
    let mut cost = vec![vec![f64::INFINITY; wanted.len() + 1]; reading.len() + 1];
    cost[0][0] = 0.0;
    for pos in 0..reading.len() {
        if !reached[pos] {
            continue;
        }
        let params = SearchParams {
            homophones,
            ..engine.params
        };
        let edges = engine.edges(reading, pos, &params)?;
        for done in 0..wanted.len() {
            if !cost[pos][done].is_finite() {
                continue;
            }
            for (end, word) in &edges {
                let text: Vec<char> = word.surface.nfc().collect();
                if wanted[done..].starts_with(&text) && !text.is_empty() {
                    let next = done + text.len();
                    let total = cost[pos][done] + word.lexical;
                    if total < cost[*end][next] {
                        cost[*end][next] = total;
                        best[*end][next] = Some((total, pos, done, word.clone()));
                        reached[*end] = true;
                    }
                }
            }
        }
    }
    let (mut pos, mut done) = (reading.len(), wanted.len());
    if !cost[pos][done].is_finite() {
        return Ok(None);
    }
    let mut path = Vec::new();
    while pos > 0 {
        let (_, start, before, word) = best[pos][done].clone().ok_or("Broken path")?;
        path.push((start, pos, word));
        (pos, done) = (start, before);
    }
    path.reverse();
    Ok(Some(path))
}

fn describe(engine: &mut Engine, reading: &[char], path: &Path) -> Result<Value, String> {
    let mut out = Vec::new();
    for (start, end, word) in path {
        let key: String = reading[*start..*end].iter().collect();
        // Where it stands among the spellings of its reading, as the search takes them.
        let place = if word.word_id == 0 {
            None
        } else {
            let found = engine.db.words(&key)?;
            found
                .words
                .iter()
                .position(|w| w.word_id == word.word_id && w.surface == word.surface)
                .map(|i| i + 1)
        };
        out.push(json!({
            "reading": key,
            "surface": &*word.surface,
            "dictionary": word.word_id != 0,
            "homophone": place,
            "lexical": word.lexical,
        }));
    }
    Ok(Value::Array(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{fixture, weights};

    const WORDS: &str = "INSERT INTO lexicon VALUES('かんじ','漢字',1,1,1,0,1),('かんじ','感じ',1,1,2,0,2),('を','を',1,1,1,0,3),('かく','書く',1,1,1,0,4);";

    #[test]
    fn a_spelling_is_made_of_words_and_found_where_the_search_puts_it() {
        let f = fixture(WORDS);
        let mut e = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let found = explain(&mut e, "かんじをかく", "感じを書く", None).unwrap();
        assert_eq!(
            (found["made"].as_bool(), found["searched"].as_bool()),
            (Some(true), Some(true))
        );
        let pieces = found["pieces"].as_array().unwrap();
        let spelled: Vec<_> = pieces
            .iter()
            .map(|p| (p["surface"].as_str().unwrap(), p["homophone"].as_u64()))
            .collect();
        assert_eq!(
            spelled,
            [("感じ", Some(2)), ("を", Some(1)), ("書く", Some(1))]
        );
        assert!(found["rank"].as_u64().is_some());
        // Katakana is another spelling, though the same reading.
        let kana = explain(&mut e, "かんじをかく", "かんじヲかく", None).unwrap();
        assert_eq!(kana["madeWithEveryHomophone"].as_bool(), Some(false));
    }

    #[test]
    fn what_cannot_be_made_and_what_needs_more_homophones_are_told_apart() {
        let f = fixture(WORDS);
        let mut e = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let none = explain(&mut e, "かんじをかく", "幹事を書く", None).unwrap();
        assert_eq!(
            (
                none["made"].as_bool(),
                none["madeWithEveryHomophone"].as_bool()
            ),
            (Some(false), Some(false))
        );
        assert!(none["pieces"].is_null() && none["rank"].is_null());
        e.params.homophones = 1;
        let more = explain(&mut e, "かんじをかく", "感じを書く", None).unwrap();
        assert_eq!(
            (
                more["made"].as_bool(),
                more["madeWithEveryHomophone"].as_bool(),
                more["homophones"].as_u64()
            ),
            (Some(false), Some(true), Some(1))
        );
        for (reading, surface) in [("", "漢字"), ("かんじ", ""), ("かんじ", &"漢".repeat(513))]
        {
            assert!(explain(&mut e, reading, surface, None).is_err());
        }
    }

    #[test]
    fn a_search_held_to_a_spelling_costs_what_the_ordinary_search_says() {
        let f = fixture(WORDS);
        let mut e = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let before = e.candidates("かんじをかく", 100).unwrap().0;
        let found = explain(&mut e, "かんじをかく", "感じを書く", None).unwrap();
        let (reference, pool) = (&found["reference"], &found["pool"]);
        assert_eq!(reference["reached"].as_bool(), Some(true));
        assert!(pool["ended"].as_bool().unwrap() && pool["keptByLoneKatakana"].as_bool().unwrap());
        let score = reference["score"].as_f64().unwrap();
        assert!((score - pool["score"].as_f64().unwrap()).abs() < 1e-9);
        // Word by word, feature by feature, it adds up to the same.
        let path = reference["path"].as_array().unwrap();
        let spelled: Vec<_> = path
            .iter()
            .map(|p| {
                (
                    p["reading"].as_str().unwrap(),
                    p["origin"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            spelled,
            [
                ("かんじ", "dictionary"),
                ("を", "dictionary"),
                ("かく", "dictionary")
            ]
        );
        let total: f64 = reference["contributions"]
            .as_object()
            .unwrap()
            .values()
            .map(|v| v.as_f64().unwrap())
            .sum();
        assert!((total - score).abs() < 1e-9);
        let first = &found["first"];
        assert_eq!(first["surface"].as_str(), Some(before[0].as_str()));
        assert!(
            (first["score"].as_f64().unwrap() - first["searchScore"].as_f64().unwrap()).abs()
                < 1e-9
        );
        assert_eq!(found["limits"]["heldBeam"].as_u64(), Some(HELD_BEAM as u64));
        // Nothing of it stays: the next search is as before, and as fast.
        assert!(!e.diagnosis.looking() && !e.diagnosis.overdue());
        assert_eq!(e.candidates("かんじをかく", 100).unwrap().0, before);
    }

    #[test]
    fn what_is_not_made_is_not_searched_for_and_spellings_of_other_readings_are_told() {
        let f = fixture(
            "INSERT INTO lexicon VALUES('かんじ','漢字',1,1,1,0,1),('おとこじ','漢字',1,1,9,0,1);",
        );
        let mut e = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let other = explain(&mut e, "かんじ", "漢字", None).unwrap();
        assert_eq!(other["readingsOfSurface"].as_array().unwrap().len(), 0);
        let found = explain(&mut e, "おとこ", "漢字", None).unwrap();
        assert!(found["reference"].is_null() && found["pool"]["index"].is_null());
        let read: Vec<_> = found["readingsOfSurface"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(read, ["かんじ", "おとこじ"]);
    }

    #[test]
    fn a_search_out_of_time_says_so_instead_of_where_it_was_lost() {
        let f = fixture(WORDS);
        let mut e = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let found = explain(&mut e, "かんじをかく", "感じを書く", Some(Duration::ZERO)).unwrap();
        assert_eq!(
            (found["searched"].as_bool(), found["stopped"].as_str()),
            (Some(false), Some("time"))
        );
        assert!(found["reference"].is_null() && found["rank"].is_null());
        assert_eq!(found["limits"]["budgetMilliseconds"].as_u64(), Some(0));
        // The time is the diagnosis's own: an ordinary search goes on.
        assert!(e.candidates("かんじをかく", 100).is_ok());
    }

    #[test]
    fn katakana_cut_off_a_borrowed_word_is_found_and_the_rule_that_took_it_is_told() {
        let f = fixture("INSERT INTO lexicon VALUES('でーた','データ',1,1,1,0,1),('でー','デー',1,1,1,0,2),('た','多',1,1,1,0,3);");
        let mut e = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let found = explain(&mut e, "でーた", "デー多", None).unwrap();
        let path = found["reference"]["path"].as_array().unwrap();
        assert_eq!(path[0]["joins"].as_str(), Some("データ"));
        assert!(path[1].get("joins").is_none());
        let pool = &found["pool"];
        assert!(pool["index"].is_null() && pool["ended"].as_bool().unwrap());
        assert_eq!(pool["keptByWholeWords"].as_bool(), Some(false));
        assert_eq!(found["first"]["surface"].as_str(), Some("データ"));
    }
}
