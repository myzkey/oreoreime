//! Between the protocol and the engines: v1's search behind v2's `Decoder`
//! contract, and the switch that sends a request to v1 or v2.
//!
//! Whatever v2 cannot answer, v1 answers: an invalid request, a broken
//! contract, a budget run out or a failing stage. A request given up is not
//! answered by either. Until v2 has stages of its own, both answer alike.
use super::{
    candidate::{AnalyzedInput, Candidate, CandidateId, LocalFeatures, PathId, Source},
    request::{ConversionRequest, Fields},
    stages::{
        Analyzer, Best, Cancel, Decoded, Decoder, DecoderOrder, NoBackend, Pipeline, Unjudged,
    },
    EngineChoice, V2Error, ADAPTER_VERSION,
};
use crate::{explain::FEATURES, Alternative, Engine, CANCELLED};
use std::{collections::HashMap, sync::atomic::Ordering};

/// Which engine a request asked for, which one answered, and why v1 did if v2
/// was asked.
#[derive(Debug)]
pub struct Route {
    asked: EngineChoice,
    answered: Option<EngineChoice>,
    fallback: Option<&'static str>,
}
impl Route {
    pub fn new(asked: EngineChoice, adapter: Option<u32>) -> Result<Self, String> {
        if adapter.is_some_and(|v| v != ADAPTER_VERSION) {
            return Err("Unsupported adapter version".into());
        }
        Ok(Self {
            asked,
            answered: None,
            fallback: None,
        })
    }
    /// Notes in an answer to a v2 request which engine gave it. An answer to
    /// v1 is left as it always was.
    pub fn annotate(&self, payload: &mut serde_json::Value) {
        if self.asked == EngineChoice::V1 || !payload.is_object() {
            return;
        }
        // Given up before either began: it was the one asked for that gave up.
        let cancelled = payload["cancelled"] == true;
        let unanswered = if cancelled {
            self.asked
        } else {
            EngineChoice::V1
        };
        let answered = self.answered.unwrap_or(unanswered);
        payload["engine"] = answered.name().into();
        payload["adapter"] = ADAPTER_VERSION.into();
        if let Some(reason) = self.fallback {
            payload["fallback"] = reason.into();
        }
    }
}

/// v1's search as a v2 decoder. It keeps what v1 found for the protocol, and
/// what v1 said if it failed, since v1 would only say it again.
struct V1Decoder<'a> {
    engine: &'a mut Engine,
    alternatives: Vec<Alternative>,
    failed: Option<String>,
}
impl Decoder for V1Decoder<'_> {
    fn decode(
        &mut self,
        request: &ConversionRequest,
        input: &AnalyzedInput,
        _: &dyn Cancel,
    ) -> Result<Decoded, V2Error> {
        let limit = request.budget().candidates;
        let (surfaces, alternatives) = match self.engine.candidates(request.given(), limit) {
            Ok(found) => found,
            Err(e) if e == CANCELLED => return Err(V2Error::Cancelled),
            Err(e) => {
                self.failed = Some(e.clone());
                return Err(V2Error::Stage(e));
            }
        };
        let mut paths = HashMap::new();
        for (i, alternative) in alternatives.iter().enumerate() {
            paths.entry(alternative.surface.as_str()).or_insert(i);
        }
        let mut candidates = Vec::new();
        for (i, surface) in surfaces.iter().enumerate() {
            let id = CandidateId(i as u32);
            let Some(&path) = paths.get(surface.as_str()) else {
                // Symbols, emoji and the like, merged by v1 after its search.
                candidates.push(Candidate::new(
                    id,
                    input,
                    input.whole(),
                    surface,
                    Source::Special,
                )?);
                continue;
            };
            let alternative = &alternatives[path];
            let mut candidate =
                Candidate::new(id, input, input.whole(), surface, Source::V1Search)?;
            candidate.path = Some(PathId(path as u32));
            candidate.features =
                LocalFeatures(FEATURES.iter().copied().zip(alternative.features).collect());
            candidate.scores.decoder = Some(alternative.score);
            // v1's phrases that do not add up are only left out, as by the app.
            if let Ok(phrased) = candidate.clone().with_phrases(input, &alternative.phrases) {
                candidate = phrased;
            }
            candidates.push(candidate);
        }
        self.alternatives = alternatives;
        Ok(Decoded {
            paths: Vec::new(),
            candidates,
        })
    }
}

/// Candidates and what the search found, as v1's `Engine::candidates` gives them.
type Found = (Vec<String>, Vec<Alternative>);
/// v2 as it is today: v1's search, then the stages that change nothing.
fn through_v2(
    engine: &mut Engine,
    reading: &str,
    fields: &Fields,
    limit: usize,
) -> Result<Found, (V2Error, Option<String>)> {
    let request =
        ConversionRequest::new(engine.request, reading, limit, fields).map_err(|e| (e, None))?;
    let (number, given_up) = (engine.request, engine.given_up.clone());
    let cancel = move || number != 0 && given_up.load(Ordering::Relaxed) >= number;
    let mut decoder = V1Decoder {
        engine,
        alternatives: Vec::new(),
        failed: None,
    };
    let found = Pipeline {
        analyzer: &Analyzer,
        decoder: &mut decoder,
        validator: &Unjudged,
        ranker: &DecoderOrder,
        selector: &Best,
        backend: &mut NoBackend,
    }
    .run(&request, &cancel);
    match found {
        Ok(found) => Ok((
            found.into_iter().map(|c| c.surface).collect(),
            decoder.alternatives,
        )),
        Err(e) => Err((e, decoder.failed)),
    }
}

/// What v1's `Engine::candidates` gives, from the engine that `route` asks for.
pub fn search(
    engine: &mut Engine,
    reading: &str,
    fields: &Fields,
    limit: usize,
    route: &mut Route,
) -> Result<Found, String> {
    if route.asked == EngineChoice::V1 {
        return engine.candidates(reading, limit);
    }
    match through_v2(engine, reading, fields, limit) {
        Ok(found) => {
            route.answered = Some(EngineChoice::V2);
            Ok(found)
        }
        Err((V2Error::Cancelled, _)) => {
            route.answered = Some(EngineChoice::V2);
            Err(CANCELLED.into())
        }
        Err((error, failed)) => {
            route.answered = Some(EngineChoice::V1);
            route.fallback = Some(error.reason());
            match failed {
                Some(said) => Err(said),
                None => engine.candidates(reading, limit),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{protocol::respond, tests::fixture, tests::weights};
    use serde_json::Value;

    const WORDS: &str = "INSERT INTO lexicon VALUES \
        ('かん','漢',1,1,1,0,1),('かん','缶',1,1,2,0,2),('じ','字',1,1,1,0,3),\
        ('かんじ','漢字',1,1,1,0,4),('かんじ','感じ',1,1,1.5,0,5),('じん','人',1,1,1,0,6),\
        ('あめ','雨',1,1,1,0,7),('あめ','飴',1,1,1.2,0,8),('ふる','降る',1,1,1,0,9),\
        ('ふる','古',1,1,2,0,10),('ぷ','プ',1,1,3,0,11);";
    /// Made-up readings, with some that v1 refuses or answers specially.
    const READINGS: [&str; 10] = [
        "かんじ",
        "カンジ",
        "かんじん",
        "あめふる",
        "あめ",
        "ふる",
        "ㇷ\u{309A}",
        "→",
        "1",
        "かんじあめふるかんじ",
    ];

    fn ask(engine: &mut Engine, json: &str, trace: bool) -> Result<Value, String> {
        let request = serde_json::from_str(json).map_err(|e| e.to_string())?;
        respond(engine, request, trace)
    }
    /// v2's answer without what tells it from v1's, and without timings.
    fn plain(mut value: Value) -> Value {
        if let Some(map) = value.as_object_mut() {
            for key in ["engine", "adapter", "fallback", "searchMilliseconds"] {
                map.remove(key);
            }
        }
        value
    }
    fn with(json: &str, extra: &str) -> String {
        format!("{},{extra}}}", json.trim_end_matches('}'))
    }
    #[test]
    fn v1_and_v2_answer_made_up_input_alike() {
        let f = fixture(WORDS);
        let mut engine = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let mut requests = Vec::new();
        for reading in READINGS {
            for limit in [1, 3, 100] {
                requests.push(format!(r#"{{"reading":"{reading}","limit":{limit}}}"#));
                requests.push(format!(
                    r#"{{"reading":"{reading}","limit":{limit},"final":true,"id":7}}"#
                ));
            }
        }
        requests.push(r#"{"reading":"漢字","limit":5,"written":true}"#.into());
        requests.push(r#"{"reading":"かんじ","limit":3,"among":["かん"]}"#.into());
        let mut answered_by_v2 = 0;
        for request in &requests {
            for trace in [false, true] {
                let v1 = ask(&mut engine, request, trace);
                let v2 = ask(&mut engine, &with(request, r#""engine":"v2""#), trace);
                let told = v2.as_ref().ok().map(|v| v["engine"].clone());
                assert_eq!(v1.map(plain), v2.map(plain), "{request} {trace}");
                answered_by_v2 += usize::from(told == Some("v2".into()));
                // Asking for v1 by name is the same as not asking.
                let named = ask(&mut engine, &with(request, r#""engine":"v1""#), trace);
                let unnamed = ask(&mut engine, request, trace);
                assert_eq!(unnamed.map(plain), named.map(plain), "{request}");
            }
        }
        assert!(answered_by_v2 >= 100, "{answered_by_v2}");
    }
    #[test]
    fn answers_to_v1_are_unchanged_and_v2_says_who_answered() {
        let f = fixture(WORDS);
        let mut engine = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let old = r#"{"reading":"かんじ","limit":3,"id":2}"#;
        let v1 = ask(&mut engine, old, false).unwrap();
        assert!(v1.get("engine").is_none() && v1.get("adapter").is_none());
        // Fields that v1 does not know change nothing for it.
        let extra = r#""mode":"manual","typed":"kanji","context":"これは","session":3"#;
        assert_eq!(ask(&mut engine, &with(old, extra), false).unwrap(), v1);
        let v2 = ask(&mut engine, &with(old, r#""engine":"v2""#), false).unwrap();
        assert_eq!(v2["engine"], "v2");
        assert_eq!(v2["adapter"], ADAPTER_VERSION);
        assert!(v2.get("fallback").is_none());
        let pinned = with(old, r#""engine":"v2","adapter":1"#);
        assert_eq!(ask(&mut engine, &pinned, false).unwrap(), v2);
        let unknown = with(old, r#""engine":"v2","adapter":2"#);
        assert!(ask(&mut engine, &unknown, false).is_err());
        assert!(ask(&mut engine, &with(old, r#""engine":"v3""#), false).is_err());
        // What v2 does not cover yet is answered by v1, and says so.
        let written = r#"{"reading":"漢字","limit":5,"written":true,"engine":"v2"}"#;
        assert_eq!(ask(&mut engine, written, false).unwrap()["engine"], "v1");
    }
    #[test]
    fn v1_answers_when_v2_cannot() {
        let f = fixture(WORDS);
        let mut engine = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let v1 = ask(&mut engine, r#"{"reading":"あめふる","limit":5}"#, true).unwrap();
        let late = r#"{"reading":"あめふる","limit":5,"engine":"v2","timeout":0}"#;
        let v2 = ask(&mut engine, late, true).unwrap();
        assert_eq!(
            (&v2["engine"], &v2["fallback"]),
            (&"v1".into(), &"timeout".into())
        );
        assert_eq!(plain(v2), plain(v1));
        // A failure of v1's own search is not tried twice, and reads the same.
        for json in [
            r#"{"reading":"あ\u0000","limit":5}"#,
            r#"{"reading":"あめ","limit":0}"#,
            r#"{"reading":"あめ","limit":101}"#,
        ] {
            let v1 = ask(&mut engine, json, false);
            let v2 = ask(&mut engine, &with(json, r#""engine":"v2""#), false);
            assert!(v1.is_err(), "{json}");
            assert_eq!(v1, v2, "{json}");
        }
        let f = fixture(WORDS);
        let mut small = Engine::open(&f.path, weights(), 32, 100).unwrap();
        small.nodes = 100;
        let long = format!(r#"{{"reading":"{}","limit":5}}"#, "かんじ".repeat(60));
        let v1 = ask(&mut small, &long, false);
        assert_eq!(v1, ask(&mut small, &with(&long, r#""engine":"v2""#), false));
    }
    #[test]
    fn a_request_given_up_is_answered_by_neither() {
        let f = fixture(WORDS);
        let mut engine = Engine::open(&f.path, weights(), 32, 100).unwrap();
        engine.given_up.store(5, Ordering::Relaxed);
        for json in [
            r#"{"reading":"かんじ","limit":3,"id":5}"#,
            r#"{"reading":"かんじ","limit":3,"id":4,"final":true}"#,
        ] {
            let v1 = ask(&mut engine, json, true).unwrap();
            assert_eq!(v1["cancelled"], true);
            let v2 = ask(&mut engine, &with(json, r#""engine":"v2""#), true).unwrap();
            assert_eq!(v2["cancelled"], true);
            assert_eq!(v2["engine"], "v2");
            assert!(v2.get("fallback").is_none());
            assert_eq!(plain(v2), v1);
        }
        let later = r#"{"reading":"かんじ","limit":3,"id":6,"engine":"v2"}"#;
        assert!(ask(&mut engine, later, false)
            .unwrap()
            .get("cancelled")
            .is_none());
    }
    #[test]
    fn protected_input_gives_v2_no_context() {
        let f = fixture(WORDS);
        let mut engine = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let fields: Fields =
            serde_json::from_str(r#"{"context":"ひみつの","protected":true}"#).unwrap();
        let request = ConversionRequest::new(0, "かんじ", 3, &fields).unwrap();
        assert_eq!(request.context(), None);
        let mut route = Route::new(EngineChoice::V2, None).unwrap();
        let found = search(&mut engine, "かんじ", &fields, 3, &mut route).unwrap();
        assert_eq!(route.answered, Some(EngineChoice::V2));
        assert_eq!(found.0, engine.candidates("かんじ", 3).unwrap().0);
    }
    #[test]
    fn v1_search_becomes_v2_candidates() {
        let f = fixture(WORDS);
        let mut engine = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let request = ConversionRequest::new(0, "あめふる", 10, &Fields::default()).unwrap();
        let input = AnalyzedInput::of(&request);
        let mut decoder = V1Decoder {
            engine: &mut engine,
            alternatives: Vec::new(),
            failed: None,
        };
        let found = decoder
            .decode(&request, &input, &|| false)
            .unwrap()
            .candidates;
        assert!(!found.is_empty());
        for (i, c) in found.iter().enumerate() {
            assert_eq!(c.id, CandidateId(i as u32));
            assert_eq!(c.span, input.whole());
            assert_eq!(c.reading, "あめふる");
            match c.source {
                Source::V1Search => {
                    let alternative = &decoder.alternatives[c.path.unwrap().0 as usize];
                    assert_eq!(alternative.surface, c.surface);
                    assert_eq!(c.features.0.len(), FEATURES.len());
                    assert!(c.scores.decoder.is_some());
                    if !c.phrases.is_empty() {
                        let spelled: String =
                            c.phrases.iter().map(|p| p.surface.as_str()).collect();
                        assert_eq!(spelled, c.surface);
                    }
                }
                Source::Special => assert!(c.path.is_none()),
                other => panic!("{other:?}"),
            }
        }
        assert!(found.iter().any(|c| c.phrases.len() == 2), "{found:?}");
    }
}
