//! Why a spelling is or is not among the candidates: for development only, and
//! only when asked for with a trace. Nothing of it is kept.
use crate::{normalize, Engine, Word};
use serde_json::{json, Value};
use unicode_normalization::UnicodeNormalization;

/// How `surface` can be made of the words that the search may take for
/// `reading`, with the homophones it takes and with all of them.
pub fn explain(engine: &mut Engine, input: &str, surface: &str) -> Result<Value, String> {
    let reading: Vec<char> = normalize(input).chars().collect();
    // As written: the reading is normalized, a spelling only composed.
    let wanted: Vec<char> = surface.nfc().collect();
    if reading.is_empty() || reading.len() > 256 || wanted.is_empty() || wanted.len() > 512 {
        return Err("Invalid input".into());
    }
    let limited = engine.homophones;
    let within = pieces(engine, &reading, &wanted, limited)?;
    let all = match &within {
        Some(_) => None,
        None => pieces(engine, &reading, &wanted, usize::MAX)?,
    };
    let found = engine.candidates(input, 100).map(|(surfaces, _)| {
        let wanted: String = wanted.iter().collect();
        surfaces
            .iter()
            .position(|s| s.nfc().collect::<String>() == wanted)
    });
    let (rank, searched) = match found {
        Ok(rank) => (rank.map(|r| r + 1), true),
        Err(_) => (None, false),
    };
    let path = within.as_ref().or(all.as_ref());
    Ok(json!({
        "made": within.is_some(),
        "madeWithEveryHomophone": path.is_some(),
        "homophones": (limited != usize::MAX).then_some(limited),
        "pieces": path.map(|p| describe(engine, &reading, p)).transpose()?,
        "searched": searched,
        "rank": rank,
    }))
}

/// One way through, with the lowest dictionary cost: (start, end, word).
type Path = Vec<(usize, usize, Word)>;
/// The cheapest way to a state: (cost, start, spelled before, word).
type Step = Option<(f64, usize, usize, Word)>;

fn pieces(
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
        let edges = engine.edges(reading, pos, homophones)?;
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
        let found = explain(&mut e, "かんじをかく", "感じを書く").unwrap();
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
        let kana = explain(&mut e, "かんじをかく", "かんじヲかく").unwrap();
        assert_eq!(kana["madeWithEveryHomophone"].as_bool(), Some(false));
    }

    #[test]
    fn what_cannot_be_made_and_what_needs_more_homophones_are_told_apart() {
        let f = fixture(WORDS);
        let mut e = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let none = explain(&mut e, "かんじをかく", "幹事を書く").unwrap();
        assert_eq!(
            (
                none["made"].as_bool(),
                none["madeWithEveryHomophone"].as_bool()
            ),
            (Some(false), Some(false))
        );
        assert!(none["pieces"].is_null() && none["rank"].is_null());
        e.homophones = 1;
        let more = explain(&mut e, "かんじをかく", "感じを書く").unwrap();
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
            assert!(explain(&mut e, reading, surface).is_err());
        }
    }
}
