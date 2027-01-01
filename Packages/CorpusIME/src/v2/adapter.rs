//! Between the protocol and the engines: v1's search behind v2's `Decoder`
//! contract, and the switch that sends a request to v1 or v2.
//!
//! Whatever v2 cannot answer, v1 answers: an invalid request, a broken
//! contract, a budget run out or a failing stage. A request given up is not
//! answered by either.
//!
//! v2 decodes with v1's search, over the typed lattice of v2's generators
//! (`Settings::lattice`) or over v1's own edges. The lattice holds v1's edges
//! with their costs, so both answer alike unless a generator of v2's own is
//! offered to the search.
use super::{
    analysis::Analysis,
    candidate::{
        AnalyzedInput, Candidate, CandidateId, Lattice, LatticeEdge, LocalFeatures, Offer, PathId,
        Source,
    },
    cost,
    generators::{
        self, AsTyped, Entries, Entry, Lexical, Lexicon, Loanword, Numbers, UnknownRuns, Verbatim,
    },
    ranking::{self, Made, PathWord, TYPED_FEATURES},
    request::{ConversionRequest, Fields},
    slips::Slips,
    stages::{
        Analyzer, Best, Cancel, Decoded, Decoder, DecoderOrder, Generator, NoBackend, Pipeline,
        Unjudged,
    },
    EngineChoice, Settings, V2Error, ADAPTER_VERSION,
};
use crate::{explain::FEATURES, names, normalize, Alternative, Engine, GivenEdge, Word, CANCELLED};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    sync::{atomic::Ordering, Arc},
};

/// v1's dictionary, as v2's generators see it.
struct EngineLexicon<'a> {
    engine: &'a mut Engine,
}
fn entry(w: &Word, source: Source) -> Entry {
    Entry {
        surface: w.surface.clone(),
        left: w.left,
        right: w.right,
        lexical: w.lexical,
        prior: w.prior,
        kana: w.kana,
        word: w.word_id,
        source,
    }
}
impl Lexicon for EngineLexicon<'_> {
    fn words(&mut self, reading: &str) -> Result<Entries, V2Error> {
        let (height, width) = (self.engine.height, self.engine.width);
        let found = self.engine.db.words(reading).map_err(V2Error::Stage)?;
        let names = names::spellings(reading);
        let mut words = Vec::with_capacity(found.words.len());
        for w in &found.words {
            if w.left as usize >= height || w.right as usize >= width {
                return Err(V2Error::Stage("Dictionary ID out of matrix bounds".into()));
            }
            let source = if names.contains(&&*w.surface) {
                Source::Name
            } else {
                Source::Dictionary
            };
            words.push(entry(w, source));
        }
        Ok(Entries {
            words,
            more: found.more,
        })
    }
    fn number(&self) -> Option<Entry> {
        self.engine
            .number
            .as_ref()
            .map(|w| entry(w, Source::Dictionary))
    }
}

/// The typed lattice of one request, made by v2's generators from v1's data.
/// Corrected words are made only when `settings` ask for them.
pub fn lattice(
    engine: &mut Engine,
    request: &ConversionRequest,
    settings: Settings,
    cancel: &dyn Cancel,
) -> Result<(Analysis, Lattice), V2Error> {
    let analysis = Analysis::of(request);
    // The words carry as much of the local costs as v1's search of this
    // reading gives them, not what the last request left.
    engine.weigh(&normalize(request.given()));
    let homophones = engine.homophones;
    let lexicon = RefCell::new(EngineLexicon { engine });
    let grammar = lexicon.borrow().number();
    let (mut words, mut slipped) = (&lexicon, &lexicon);
    let mut lexical = Lexical {
        lexicon: &mut words,
        homophones,
    };
    let (mut unknown, mut typed, mut verbatim) = (UnknownRuns, AsTyped, Verbatim);
    let mut numbers = Numbers { grammar };
    let mut loanwords = Loanword {
        offer: settings.loanwords,
    };
    let mut slips = Slips {
        lexicon: &mut slipped,
        offer: Offer::Always,
        cost: settings.correction_cost,
    };
    let mut generators: Vec<&mut dyn Generator> = vec![
        &mut lexical,
        &mut unknown,
        &mut typed,
        &mut verbatim,
        &mut numbers,
        &mut loanwords,
    ];
    if settings.corrections {
        generators.push(&mut slips);
    }
    let lattice = generators::build(request, &analysis, &mut generators, cancel)?;
    Ok((analysis, lattice))
}

/// The edges of a lattice as v1's search takes them, by where they start.
/// Each position's are counted first, so that none grows as it is filled.
fn given_edges(lattice: &Lattice) -> Vec<Vec<GivenEdge>> {
    let searched = |e: &&LatticeEdge| e.offer != Offer::Analysis;
    let mut given: Vec<Vec<GivenEdge>> = (0..=lattice.input().len())
        .map(|at| Vec::with_capacity(lattice.starting_at(at).filter(searched).count()))
        .collect();
    for edge in lattice.edges() {
        if edge.offer == Offer::Analysis {
            continue;
        }
        let (left, right) = edge.pos.as_ref().map_or((0, 0), |p| (p.left, p.right));
        let structural = cost::structural(edge.source);
        let feature = |name| edge.features.get(name).unwrap_or(0.0);
        given[edge.span.start()].push(GivenEdge {
            end: edge.span.end(),
            word: Word {
                surface: Arc::clone(&edge.surface),
                left,
                right,
                lexical: edge.cost,
                prior: feature("prior"),
                kana: feature("kana"),
                word_id: if edge.source == Source::Number {
                    0
                } else {
                    edge.word.unwrap_or(0)
                },
                structural,
            },
            rank: edge.rank,
            unknown: edge.offer == Offer::Unknown,
        });
    }
    given
}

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

/// v1's search as a v2 decoder, over v2's lattice or v1's own edges. It
/// keeps what v1 found for the protocol, and what v1 said if it failed, since
/// v1 would only say it again.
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
        cancel: &dyn Cancel,
    ) -> Result<Decoded, V2Error> {
        let limit = request.budget().candidates;
        let settings = self.engine.v2;
        let lattice = if settings.lattice {
            let (_, lattice) = lattice(self.engine, request, settings, cancel)?;
            self.engine.given_edges = Some(given_edges(&lattice));
            Some(lattice)
        } else {
            None
        };
        // The words of each path tell the ranking how it is made; they are
        // passed on only when the request asked for them.
        let asked_paths = self.engine.paths;
        self.engine.paths |= lattice.is_some();
        let searched = self.engine.candidates(request.given(), limit);
        self.engine.given_edges = None;
        self.engine.paths = asked_paths;
        let (surfaces, mut alternatives) = match searched {
            Ok(found) => found,
            Err(e) if e == CANCELLED => return Err(V2Error::Cancelled),
            Err(e) => {
                self.failed = Some(e.clone());
                return Err(V2Error::Stage(e));
            }
        };
        if let Some(lattice) = &lattice {
            for alternative in alternatives.iter_mut() {
                alternative.typed = alternative.words.as_ref().map(|words| {
                    let words: Vec<PathWord> = words
                        .iter()
                        .map(|(reading, surface, left, made)| PathWord {
                            length: reading.chars().count(),
                            surface,
                            left: *left,
                            made: Made::from_structural(*made),
                        })
                        .collect();
                    ranking::typed(lattice, &words).to_vec()
                });
                if !asked_paths {
                    alternative.words = None;
                }
            }
        }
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
            let mut features: Vec<(&'static str, f64)> =
                FEATURES.iter().copied().zip(alternative.features).collect();
            if let Some(typed) = &alternative.typed {
                features.extend(TYPED_FEATURES.iter().copied().zip(typed.iter().copied()));
            }
            candidate.features = LocalFeatures(features);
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
            lattice,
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

/// For development only: whether a wanted spelling can be made at all, by
/// v1's edges and by v2's lattice, with how large each is. Made-up or
/// licensed sentences only; nothing is kept.
pub fn oracle(engine: &mut Engine, reading: &str, wanted: &str) -> Result<Value, String> {
    use unicode_normalization::UnicodeNormalization;
    let request = ConversionRequest::new(0, reading, 100, &Fields::default())
        .map_err(|e| format!("Invalid input: {}", e.reason()))?;
    let chars: Vec<char> = request.reading().chars().collect();
    let spelled: Vec<char> = wanted.nfc().collect();
    if spelled.is_empty() || spelled.len() > 512 {
        return Err("Invalid input".into());
    }
    let homophones = engine.homophones;
    let saved = engine.unknown_runs;
    let mut v1 = Vec::new();
    for runs in [false, true] {
        engine.unknown_runs = runs;
        let made = crate::explain::pieces(engine, &chars, &spelled, homophones);
        let mut edges = 0;
        for pos in 0..chars.len() {
            edges += engine
                .edges(&chars, pos, homophones)
                .map(|e| e.len())
                .unwrap_or(0);
        }
        v1.push((made.map(|m| m.is_some()), edges));
    }
    engine.unknown_runs = saved;
    let v1_made = v1[0].0.clone()?;
    let v1_runs = v1[1].0.clone()?;
    let never = || false;
    let fail = |e: V2Error| format!("v2: {}", e.reason());
    let correction_cost = engine.v2.correction_cost;
    let settings = |loanwords, corrections| Settings {
        lattice: true,
        loanwords,
        corrections,
        correction_cost,
    };
    let (analysis, plain) =
        lattice(engine, &request, settings(Offer::Analysis, false), &never).map_err(fail)?;
    let (_, promoted) =
        lattice(engine, &request, settings(Offer::Always, false), &never).map_err(fail)?;
    let (_, corrected) =
        lattice(engine, &request, settings(Offer::Analysis, true), &never).map_err(fail)?;
    let searched = |e: &crate::v2::candidate::LatticeEdge| e.offer == Offer::Always;
    let corrected_path = corrected.spell(wanted, searched);
    let slipped = corrected_path.as_ref().map(|p| {
        p.iter()
            .filter_map(|id| corrected.edge(*id))
            .filter(|e| e.source == Source::Correction)
            .count()
    });
    let path = plain.spell(wanted, |_| true);
    let describe = |path: &[crate::v2::candidate::EdgeId]| {
        path.iter()
            .filter_map(|id| plain.edge(*id))
            .map(|e| {
                json!([
                    analysis.input.text(e.span),
                    &*e.surface,
                    e.source.name(),
                    e.generator
                ])
            })
            .collect::<Vec<_>>()
    };
    let fragments = path.as_ref().map(|p| {
        p.iter()
            .filter_map(|id| plain.edge(*id))
            .filter(|e| e.fallback && e.source == Source::Kana)
            .count()
    });
    let stats = promoted.stats();
    let kinds: Vec<Value> = analysis
        .hypotheses
        .iter()
        .map(|h| {
            json!([
                h.span.start(),
                h.span.end(),
                format!("{:?}", h.kind),
                h.because
            ])
        })
        .collect();
    Ok(json!({
        "v1": {"made": v1_made, "madeWithUnknownRuns": v1_runs, "edges": v1[0].1, "edgesWithUnknownRuns": v1[1].1},
        "v2": {
            "searched": plain.spell(wanted, searched).is_some(),
            "searchedWithLoanwords": promoted.spell(wanted, searched).is_some(),
            "searchedWithCorrections": corrected_path.is_some(),
            "correctedEdgesOnPath": slipped,
            "all": path.is_some(),
            "path": path.as_deref().map(describe),
            "fragments": fragments,
            "edges": plain.edges().filter(|e| searched(e)).count(),
            "edgesWithLoanwords": promoted.edges().filter(|e| searched(e)).count(),
            "edgesWithCorrections": corrected.edges().filter(|e| searched(e)).count(),
            "allEdges": stats.edges,
            "duplicates": stats.duplicates,
            "bySource": stats.by_source,
            "byGenerator": stats.by_generator,
            "hypotheses": kinds,
        },
    }))
}

/// `oracle` over a set of [reading, spelling] pairs, counted.
pub fn oracle_set(engine: &mut Engine, items: &[(String, String)]) -> Result<Value, String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut v1_edges, mut v2_edges, mut fragments) = (0usize, 0usize, 0usize);
    let mut rows = Vec::new();
    for (reading, wanted) in items {
        let found = oracle(engine, reading, wanted)?;
        let flag = |a: &str, b: &str| found[a][b].as_bool() == Some(true);
        for (name, a, b) in [
            ("v1Made", "v1", "made"),
            ("v1MadeWithUnknownRuns", "v1", "madeWithUnknownRuns"),
            ("v2Searched", "v2", "searched"),
            ("v2SearchedWithLoanwords", "v2", "searchedWithLoanwords"),
            ("v2SearchedWithCorrections", "v2", "searchedWithCorrections"),
            ("v2All", "v2", "all"),
        ] {
            *counts.entry(name).or_default() += usize::from(flag(a, b));
        }
        if flag("v1", "made") != flag("v2", "searched") {
            *counts.entry("v1AndV2Differ").or_default() += 1;
        }
        v1_edges += found["v1"]["edges"].as_u64().unwrap_or(0) as usize;
        v2_edges += found["v2"]["edges"].as_u64().unwrap_or(0) as usize;
        let pieces = found["v2"]["fragments"].as_u64().unwrap_or(0) as usize;
        fragments += pieces;
        *counts.entry("withFragments").or_default() += usize::from(pieces > 0);
        rows.push(json!({"reading": normalize(reading), "wanted": wanted, "found": found}));
    }
    Ok(json!({
        "sentences": items.len(),
        "counts": counts,
        "edges": {"v1": v1_edges, "v2": v2_edges},
        "fragments": fragments,
        "rows": rows,
    }))
}

/// For development only: each item of a set with one typing slip (see
/// `slips::slip_reading`), chosen by SHA-256 of the seed, the item and the
/// purpose, so that the same set and seed give the same fixtures anywhere.
/// Only licensed or made-up sentences; the answer is the item's spelling.
pub fn typos(items: &[Value], seed: u64) -> Result<Vec<Value>, String> {
    const TRIES: usize = 8;
    let mut made = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let (reading, surface, id) = match item {
            Value::Array(pair) => (pair.first(), pair.get(1), None),
            _ => (item.get("reading"), item.get("surface"), item.get("id")),
        };
        let (Some(reading), Some(surface)) = (
            reading.and_then(Value::as_str),
            surface.and_then(Value::as_str),
        ) else {
            return Err(format!("Item {index} has no reading or spelling"));
        };
        if item.get("category").and_then(Value::as_str) == Some("typo") {
            continue;
        }
        let id = id
            .and_then(Value::as_str)
            .map_or_else(|| index.to_string(), str::to_string);
        let mut pick = |purpose: &str, count: usize| {
            let key = crate::sha256::hex(format!("{seed}|{id}|{purpose}").as_bytes());
            let front = u64::from_str_radix(&key[..16], 16).unwrap_or(0);
            (front % count as u64) as usize
        };
        let Some((typed, kind, at)) = super::slips::slip_reading(reading, TRIES, &mut pick) else {
            continue;
        };
        made.push(json!({
            "id": format!("{id}!{kind}"),
            "reading": typed,
            "accepted": [surface],
            "intended": reading,
            "slip": kind,
            "at": at,
        }));
    }
    Ok(made)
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
            for key in [
                "engine",
                "adapter",
                "fallback",
                "searchMilliseconds",
                "typedFeatures",
            ] {
                map.remove(key);
            }
            // What v2 adds for its ranking: how each path is made.
            for alternative in map
                .get_mut("alternatives")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                if let Some(alternative) = alternative.as_object_mut() {
                    alternative.remove("typed");
                }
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
            // v2 never cuts inside a character, as v1 may before a mark: there
            // the candidates are the same, and only v2's phrases keep the mark.
            let marked = request.contains('\u{309A}');
            for trace in [false, true] {
                let v1 = ask(&mut engine, request, trace);
                let v2 = ask(&mut engine, &with(request, r#""engine":"v2""#), trace);
                let told = v2.as_ref().ok().map(|v| v["engine"].clone());
                if marked {
                    let (v1, v2) = (v1.unwrap(), v2.unwrap());
                    assert_eq!(v1["surfaces"], v2["surfaces"], "{request} {trace}");
                    let phrases = v2["phrases"].as_array().into_iter().flatten();
                    for phrase in phrases.flat_map(|p| p.as_array().unwrap()) {
                        assert!(!phrase[1].as_str().unwrap().starts_with('\u{309A}'), "{v2}");
                    }
                    answered_by_v2 += usize::from(told == Some("v2".into()));
                    continue;
                }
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
                    assert_eq!(c.features.0.len(), FEATURES.len() + TYPED_FEATURES.len());
                    let typed = alternative.typed.as_ref().unwrap();
                    assert_eq!(c.features.get("dictionaryWords"), Some(typed[0]));
                    assert!(alternative.words.is_none());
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
    /// The cost contract (#79) over real searched paths: its total is the
    /// search's score, and the edge-local features of the path's edges add
    /// up to what the search counted.
    #[test]
    fn the_cost_contract_adds_up_to_the_search() {
        let f = fixture(WORDS);
        let search = [1.0, 1.5, 4.0, 2.0, 2.0, 2.0, -1.0, 0.5, 0.0];
        let mut engine = Engine::open(&f.path, search, 32, 100).unwrap();
        engine.paths = true;
        let w = cost::weights_from(&search).unwrap();
        let mut checked = 0;
        for reading in [
            "かんじ",
            "あめふる",
            "かんじん",
            "かんじあめふるかんじ",
            "ぷ",
        ] {
            let request = ConversionRequest::new(0, reading, 20, &Fields::default()).unwrap();
            let input = AnalyzedInput::of(&request);
            let mut decoder = V1Decoder {
                engine: &mut engine,
                alternatives: Vec::new(),
                failed: None,
            };
            let lattice = decoder
                .decode(&request, &input, &|| false)
                .unwrap()
                .lattice
                .unwrap();
            for alternative in &decoder.alternatives {
                let mut sum = cost::EdgeLocal::default();
                let mut at = 0;
                let mut kana_where_kanji = 0.0;
                for (r, surface, left, made) in alternative.words.as_ref().unwrap() {
                    let word = PathWord {
                        length: r.chars().count(),
                        surface,
                        left: *left,
                        made: Made::from_structural(*made),
                    };
                    // v1 notes a piece kept as typed as kana: the fallback edge.
                    let edge = ranking::edge_of(&lattice, at, &word)
                        .or_else(|| {
                            lattice.starting_at(at).find(|e| {
                                e.fallback
                                    && e.span.end() == at + word.length
                                    && &*e.surface == word.surface
                            })
                        })
                        .unwrap_or_else(|| panic!("{reading} {surface}"));
                    let e = cost::edge_local(edge);
                    sum.lexical += e.lexical;
                    sum.spelling += e.spelling;
                    sum.tokens += e.tokens;
                    sum.kanji += e.kanji;
                    sum.unknown_kana += e.unknown_kana;
                    sum.corrections += e.corrections;
                    kana_where_kanji += edge.features.kana.abs();
                    at += word.length;
                }
                let found = &alternative.features;
                assert_eq!(at, input.len());
                assert_eq!(sum.tokens, found[cost::TOKENS], "{}", alternative.surface);
                assert_eq!(sum.kanji, found[cost::KANJI]);
                assert_eq!(sum.unknown_kana, found[cost::UNKNOWN_KANA]);
                assert!((sum.lexical - found[cost::LEXICAL]).abs() < 1e-12);
                if kana_where_kanji == 0.0 {
                    assert!((sum.spelling - found[2]).abs() < 1e-12);
                }
                let v = cost::from_search(found, sum.corrections as usize, None).unwrap();
                let c = cost::contributions(&v, &w).unwrap();
                assert!(
                    (c.total() - alternative.score).abs() < 1e-9,
                    "{} {} {}",
                    alternative.surface,
                    c.total(),
                    alternative.score
                );
                checked += 1;
            }
        }
        assert!(checked >= 10, "{checked}");
    }
    #[test]
    fn v2_searches_its_own_typed_lattice_and_finds_what_v1_finds() {
        let f = fixture(WORDS);
        let mut engine = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let request = ConversionRequest::new(0, "かんじあめふる1", 10, &Fields::default()).unwrap();
        let input = AnalyzedInput::of(&request);
        let v1 = engine.candidates("かんじあめふる1", 10).unwrap();
        let mut decoder = V1Decoder {
            engine: &mut engine,
            alternatives: Vec::new(),
            failed: None,
        };
        let decoded = decoder.decode(&request, &input, &|| false).unwrap();
        let surfaces: Vec<String> = decoded
            .candidates
            .iter()
            .map(|c| c.surface.clone())
            .collect();
        assert_eq!(surfaces, v1.0);
        let mut found = serde_json::to_value(&decoder.alternatives).unwrap();
        for alternative in found.as_array_mut().unwrap() {
            assert!(alternative.get("words").is_none());
            let typed = alternative
                .as_object_mut()
                .unwrap()
                .remove("typed")
                .unwrap();
            assert_eq!(typed.as_array().unwrap().len(), TYPED_FEATURES.len());
        }
        assert_eq!(found, serde_json::to_value(&v1.1).unwrap());
        // The first is spelled by dictionary words alone, and one digit as typed.
        let first = decoder.alternatives[0].typed.as_ref().unwrap();
        assert_eq!((first[0], first[2], first[10]), (3.0, 1.0, 0.0));
        assert!(engine.given_edges.is_none());
        let lattice = decoded.lattice.unwrap();
        let stats = lattice.stats();
        // The made-up dictionary has no numeral, so digits are only as typed.
        for source in ["dictionary", "kana", "katakana", "verbatim"] {
            assert!(stats.by_source.contains_key(source), "{stats:?}");
        }
        let path = lattice
            .spell("漢字雨降る1", |e| e.offer == Offer::Always)
            .unwrap();
        let typed: Vec<(&str, Source)> = path
            .iter()
            .map(|id| lattice.edge(*id).unwrap())
            .map(|e| (&*e.surface, e.source))
            .collect();
        assert_eq!(
            typed[..3],
            [
                ("漢字", Source::Dictionary),
                ("雨", Source::Dictionary),
                ("降る", Source::Dictionary)
            ]
        );
        assert_eq!(typed[3], ("1", Source::Verbatim));
        // Without the lattice, v1's own edges, the same again.
        engine.v2.lattice = false;
        let mut route = Route::new(EngineChoice::V2, None).unwrap();
        let found = search(
            &mut engine,
            "かんじあめふる1",
            &Fields::default(),
            10,
            &mut route,
        )
        .unwrap();
        assert_eq!(found.0, v1.0);
    }
    #[test]
    fn the_lattice_carries_the_local_costs_of_its_own_reading() {
        let f = fixture(WORDS);
        let table = f.path.join("local-costs.json");
        std::fs::write(
            &table,
            "{\"format\":\"oreoreime-local-costs-1\",\"words\":[[\"あめ\",\"雨\",1,2.0]]}",
        )
        .unwrap();
        let mut local = crate::local_costs::LocalCosts::open(&table).unwrap();
        local.set_length(3, 0).unwrap();
        let mut engine = Engine::open(&f.path, weights(), 32, 100).unwrap();
        engine.db.local = Some(local);
        let rain = |engine: &mut Engine, reading: &str| {
            let request = ConversionRequest::new(0, reading, 10, &Fields::default()).unwrap();
            let (_, lattice) = lattice(engine, &request, Settings::default(), &|| false).unwrap();
            let edge = lattice.edges().find(|e| &*e.surface == "雨").cloned();
            edge.unwrap().cost
        };
        // A long reading first, then a short one: the short one is not corrected.
        assert_eq!(rain(&mut engine, "あめふるかんじ"), 3.0);
        assert_eq!(rain(&mut engine, "あめ"), 1.0);
        assert_eq!(rain(&mut engine, "あめふる"), 3.0);
    }
    #[test]
    fn borrowed_words_offered_to_the_search_change_what_it_finds() {
        let f = fixture(WORDS);
        let mut engine = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let reading = "かんじぷろじぇくたー";
        let v1 = engine.candidates(reading, 100).unwrap().0;
        let mut route = Route::new(EngineChoice::V2, None).unwrap();
        let fields = Fields::default();
        assert_eq!(
            search(&mut engine, reading, &fields, 100, &mut route)
                .unwrap()
                .0,
            v1
        );
        assert!(!v1.iter().any(|s| s == "漢字プロジェクター"), "{v1:?}");
        engine.v2.loanwords = Offer::Always;
        let v2 = search(&mut engine, reading, &fields, 100, &mut route)
            .unwrap()
            .0;
        assert_eq!(v2[0], "漢字プロジェクター", "{v2:?}");
    }
    #[test]
    fn corrected_words_are_searched_only_when_asked_for() {
        let f = fixture(WORDS);
        let mut engine = Engine::open(&f.path, weights(), 32, 100).unwrap();
        // あめ typed with the m left out.
        let reading = "かんじあえふる";
        let v1 = engine.candidates(reading, 100).unwrap().0;
        let mut route = Route::new(EngineChoice::V2, None).unwrap();
        let fields = Fields::default();
        let off = search(&mut engine, reading, &fields, 100, &mut route).unwrap();
        assert_eq!(off.0, v1);
        assert!(!v1.iter().any(|s| s == "漢字雨降る"), "{v1:?}");
        engine.v2.corrections = true;
        let on = search(&mut engine, reading, &fields, 100, &mut route).unwrap();
        assert!(on.0.iter().any(|s| s == "漢字雨降る"), "{:?}", on.0);
        // A dearer correction moves only the corrected path, by the difference;
        // the cost contract takes it out of the lexical cost again.
        let path = |found: &(Vec<String>, Vec<Alternative>)| {
            let a = found.1.iter().find(|a| a.surface == "漢字雨降る").unwrap();
            (a.features, a.score)
        };
        let (cheap_features, cheap_score) = path(&on);
        engine.v2.correction_cost = 20.0;
        let (dearer_features, dearer_score) =
            path(&search(&mut engine, reading, &fields, 100, &mut route).unwrap());
        engine.v2.correction_cost = crate::v2::slips::SLIP_COST;
        assert!((dearer_score - cheap_score - 8.0 * weights()[0]).abs() < 1e-9);
        let (a, b) = (
            cost::from_search(&cheap_features, 1, None).unwrap(),
            cost::from_search_at(&dearer_features, 1, None, 20.0).unwrap(),
        );
        assert_eq!(a, b);
        let w = cost::weights_from_at(&weights(), 20.0).unwrap();
        let total = cost::contributions(&b, &w).unwrap().total();
        assert!((total - dearer_score).abs() < 1e-9);
        // The reading as typed is still there.
        assert!(on.0.iter().any(|s| s == reading), "{:?}", on.0);
        let found = oracle(&mut engine, reading, "漢字雨降る").unwrap();
        assert_eq!(found["v2"]["searched"], false);
        assert_eq!(found["v2"]["searchedWithCorrections"], true);
        assert_eq!(found["v2"]["correctedEdgesOnPath"], 1);
    }
    #[test]
    fn the_oracle_tells_what_each_lattice_can_make() {
        let f = fixture(WORDS);
        let mut engine = Engine::open(&f.path, weights(), 32, 100).unwrap();
        let found = oracle(&mut engine, "かんじあめ", "漢字飴").unwrap();
        assert_eq!(found["v1"]["made"], true);
        assert_eq!(found["v2"]["searched"], true);
        assert_eq!(found["v1"]["edges"], found["v2"]["edges"]);
        assert_eq!(
            found["v2"]["path"][0],
            json!(["かんじ", "漢字", "dictionary", "lexical"])
        );
        assert_eq!(found["v2"]["fragments"], 0);
        let found = oracle(&mut engine, "ぷろじぇくたー", "プロジェクター").unwrap();
        assert_eq!(found["v1"]["made"], false);
        assert_eq!(found["v1"]["madeWithUnknownRuns"], true);
        assert_eq!(found["v2"]["searched"], false);
        assert_eq!(found["v2"]["searchedWithLoanwords"], true);
        let found = oracle(&mut engine, "あめ", "雨雨").unwrap();
        assert_eq!(
            (&found["v1"]["made"], &found["v2"]["all"]),
            (&json!(false), &json!(false))
        );
        let set = oracle_set(
            &mut engine,
            &[("あめ".into(), "雨".into()), ("あめ".into(), "x".into())],
        )
        .unwrap();
        assert_eq!(set["counts"]["v2Searched"], 1);
        assert_eq!(set["counts"]["v1Made"], 1);
        assert!(oracle(&mut engine, "", "x").is_err());
    }
    #[test]
    fn v2_settings_are_read_and_checked() {
        let args = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let default = crate::v2::Settings::from_args(&args(&[])).unwrap();
        assert!(default.lattice);
        assert_eq!(default.loanwords, Offer::Analysis);
        let chosen = crate::v2::Settings::from_args(&args(&[
            "--v2-decoder",
            "v1",
            "--v2-loanwords",
            "always",
        ]))
        .unwrap();
        assert!(!chosen.lattice);
        assert_eq!(chosen.loanwords, Offer::Always);
        assert!(crate::v2::Settings::from_args(&args(&["--v2-decoder", "x"])).is_err());
        assert!(crate::v2::Settings::from_args(&args(&["--v2-loanwords", "x"])).is_err());
        assert!(!default.corrections);
        let on = crate::v2::Settings::from_args(&args(&["--v2-corrections", "on"])).unwrap();
        assert!(on.corrections && on.lattice);
        let off = crate::v2::Settings::from_args(&args(&["--v2-corrections", "off"])).unwrap();
        assert_eq!(off, default);
        assert!(crate::v2::Settings::from_args(&args(&["--v2-corrections", "x"])).is_err());
        let dear = crate::v2::Settings::from_args(&args(&["--v2-correction-cost", "20"])).unwrap();
        assert_eq!(dear.correction_cost, 20.0);
        assert_eq!(default.correction_cost, crate::v2::slips::SLIP_COST);
        for bad in ["-1", "101", "nan", "x"] {
            assert!(crate::v2::Settings::from_args(&args(&["--v2-correction-cost", bad])).is_err());
        }
    }
}
