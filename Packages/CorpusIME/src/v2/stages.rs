//! The stages of v2 and the order they run in. Each is a trait, so that one can
//! be replaced, measured or learned on its own; the defaults change nothing.
//!
//! InputAnalyzer -> Generators -> Lattice/Decoder -> Validator -> Ranker -> Selector
//!
//! Validator and Ranker may ask an `InferenceBackend`; no stage knows which one,
//! or whether it runs on a GPU, in Python or in this process.
use super::{
    analysis::Analysis,
    candidate::{AnalyzedInput, Candidate, CandidatePath, Lattice},
    request::ConversionRequest,
    V2Error,
};

/// Whether the request was given up. Asked between stages and inside long ones.
pub trait Cancel {
    fn cancelled(&self) -> bool;
}
impl<F: Fn() -> bool> Cancel for F {
    fn cancelled(&self) -> bool {
        self()
    }
}

/// Where spans may start and end, and later what the input may also have meant.
pub trait InputAnalyzer {
    fn analyze(&self, request: &ConversionRequest) -> Result<AnalyzedInput, V2Error>;
}
/// Adds edges of one kind (dictionary, numbers, corrections, ...) to the lattice.
pub trait Generator {
    fn name(&self) -> &'static str;
    fn generate(
        &mut self,
        request: &ConversionRequest,
        analysis: &Analysis,
        lattice: &mut Lattice,
        cancel: &dyn Cancel,
    ) -> Result<(), V2Error>;
}
/// Makes candidates, best first, from the input: through a lattice of its
/// own, or, for now, through v1's search.
pub trait Decoder {
    fn decode(
        &mut self,
        request: &ConversionRequest,
        input: &AnalyzedInput,
        cancel: &dyn Cancel,
    ) -> Result<Decoded, V2Error>;
}
/// What a decoder found. `paths` is empty when its search does not give them;
/// `lattice` is the typed lattice it searched, when it searched v2's and was
/// asked to keep it (a lattice is large; nothing after the decoder needs it yet).
#[derive(Debug, Default)]
pub struct Decoded {
    pub paths: Vec<CandidatePath>,
    pub candidates: Vec<Candidate>,
    pub lattice: Option<Lattice>,
}
/// Judges whether each candidate is Japanese at all: `scores.validity`.
pub trait Validator {
    fn judge(
        &self,
        request: &ConversionRequest,
        candidates: &mut [Candidate],
        backend: &mut dyn InferenceBackend,
    ) -> Result<(), V2Error>;
}
/// Orders candidates for this reading and context: `scores.rank`.
pub trait Ranker {
    fn rank(
        &self,
        request: &ConversionRequest,
        candidates: &mut [Candidate],
        backend: &mut dyn InferenceBackend,
    ) -> Result<(), V2Error>;
}
/// Chooses what is shown, in order, within the request's budget.
pub trait Selector {
    fn select(&self, request: &ConversionRequest, candidates: Vec<Candidate>) -> Vec<Candidate>;
}
/// A model that scores texts. Its runtime is its own business.
pub trait InferenceBackend {
    fn name(&self) -> &'static str;
    fn available(&self) -> bool;
    /// One score for each text, lower being better.
    fn score(&mut self, texts: &[&str], cancel: &dyn Cancel) -> Result<Vec<f64>, V2Error>;
}

/// The analysis v1 does: spans on scalar values, cut only on boundaries.
pub struct Analyzer;
impl InputAnalyzer for Analyzer {
    fn analyze(&self, request: &ConversionRequest) -> Result<AnalyzedInput, V2Error> {
        Ok(AnalyzedInput::of(request))
    }
}
/// Judges nothing; no candidate is doubted.
pub struct Unjudged;
impl Validator for Unjudged {
    fn judge(
        &self,
        _: &ConversionRequest,
        _: &mut [Candidate],
        _: &mut dyn InferenceBackend,
    ) -> Result<(), V2Error> {
        Ok(())
    }
}
/// Keeps the decoder's order.
pub struct DecoderOrder;
impl Ranker for DecoderOrder {
    fn rank(
        &self,
        _: &ConversionRequest,
        candidates: &mut [Candidate],
        _: &mut dyn InferenceBackend,
    ) -> Result<(), V2Error> {
        for (place, candidate) in candidates.iter_mut().enumerate() {
            candidate.scores.rank = Some(place as f64);
        }
        Ok(())
    }
}
/// The best by rank, as many as the budget allows. Ties keep their order.
pub struct Best;
impl Selector for Best {
    fn select(&self, request: &ConversionRequest, mut found: Vec<Candidate>) -> Vec<Candidate> {
        found.sort_by(|a, b| match (a.scores.rank, b.scores.rank) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        });
        found.truncate(request.budget().candidates);
        found
    }
}
/// No model at all.
pub struct NoBackend;
impl InferenceBackend for NoBackend {
    fn name(&self) -> &'static str {
        "none"
    }
    fn available(&self) -> bool {
        false
    }
    fn score(&mut self, _: &[&str], _: &dyn Cancel) -> Result<Vec<f64>, V2Error> {
        Err(V2Error::Stage("No inference backend".into()))
    }
}

/// The stages chosen for one engine.
pub struct Pipeline<'a> {
    pub analyzer: &'a dyn InputAnalyzer,
    pub decoder: &'a mut dyn Decoder,
    pub validator: &'a dyn Validator,
    pub ranker: &'a dyn Ranker,
    pub selector: &'a dyn Selector,
    pub backend: &'a mut dyn InferenceBackend,
}
impl Pipeline<'_> {
    /// Runs the stages in order. Between them it stops if the request was given
    /// up or its budget ran out.
    pub fn run(
        &mut self,
        request: &ConversionRequest,
        cancel: &dyn Cancel,
    ) -> Result<Vec<Candidate>, V2Error> {
        let check = || {
            if cancel.cancelled() {
                Err(V2Error::Cancelled)
            } else if request.budget().expired() {
                Err(V2Error::Timeout)
            } else {
                Ok(())
            }
        };
        check()?;
        let input = self.analyzer.analyze(request)?;
        check()?;
        let mut found = self.decoder.decode(request, &input, cancel)?.candidates;
        check()?;
        self.validator
            .judge(request, &mut found, &mut *self.backend)?;
        self.ranker.rank(request, &mut found, &mut *self.backend)?;
        check()?;
        Ok(self.selector.select(request, found))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::{
        candidate::{CandidateId, Source},
        request::Fields,
    };
    use std::cell::Cell;

    /// Spells the reading once as it is, and once reversed.
    struct Toy {
        calls: usize,
    }
    impl Decoder for Toy {
        fn decode(
            &mut self,
            _: &ConversionRequest,
            input: &AnalyzedInput,
            _: &dyn Cancel,
        ) -> Result<Decoded, V2Error> {
            self.calls += 1;
            let text = input.text(input.whole());
            let reversed: String = text.chars().rev().collect();
            let mut candidates = Vec::new();
            for (i, s) in [text, reversed].iter().enumerate() {
                let id = CandidateId(i as u32);
                candidates.push(Candidate::new(id, input, input.whole(), s, Source::Kana)?);
            }
            Ok(Decoded {
                paths: Vec::new(),
                candidates,
                lattice: None,
            })
        }
    }
    /// Puts the last first.
    struct Reverse;
    impl Ranker for Reverse {
        fn rank(
            &self,
            _: &ConversionRequest,
            found: &mut [Candidate],
            _: &mut dyn InferenceBackend,
        ) -> Result<(), V2Error> {
            for (i, c) in found.iter_mut().enumerate() {
                c.scores.rank = Some(-(i as f64));
            }
            Ok(())
        }
    }
    fn run(
        limit: usize,
        ranker: &dyn Ranker,
        fields: &Fields,
        cancel: &dyn Cancel,
    ) -> Result<Vec<String>, V2Error> {
        let request = ConversionRequest::new(1, "あいう", limit, fields).unwrap();
        let mut toy = Toy { calls: 0 };
        let mut pipeline = Pipeline {
            analyzer: &Analyzer,
            decoder: &mut toy,
            validator: &Unjudged,
            ranker,
            selector: &Best,
            backend: &mut NoBackend,
        };
        let found = pipeline.run(&request, cancel)?;
        Ok(found.into_iter().map(|c| c.surface).collect())
    }
    #[test]
    fn stages_run_in_order_within_the_budget() {
        let never = || false;
        let none = Fields::default();
        assert_eq!(
            run(5, &DecoderOrder, &none, &never).unwrap(),
            ["あいう", "ういあ"]
        );
        assert_eq!(run(1, &DecoderOrder, &none, &never).unwrap(), ["あいう"]);
        assert_eq!(
            run(5, &Reverse, &none, &never).unwrap(),
            ["ういあ", "あいう"]
        );
    }
    #[test]
    fn a_pipeline_stops_when_given_up_or_late() {
        let none = Fields::default();
        let asked = Cell::new(0);
        let later = || {
            asked.set(asked.get() + 1);
            asked.get() > 2
        };
        assert_eq!(
            run(5, &DecoderOrder, &none, &later),
            Err(V2Error::Cancelled)
        );
        let late: Fields = serde_json::from_str(r#"{"timeout":0}"#).unwrap();
        assert_eq!(
            run(5, &DecoderOrder, &late, &|| false),
            Err(V2Error::Timeout)
        );
    }
    #[test]
    fn without_a_backend_nothing_is_scored() {
        let mut backend = NoBackend;
        assert!(!backend.available());
        assert_eq!(backend.name(), "none");
        assert!(backend.score(&["あ"], &|| false).is_err());
    }
}
