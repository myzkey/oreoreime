//! The versioned contract of v2's additive path cost (#79):
//!
//! ```text
//! C(path | reading, context) = Σ_i w_i · f_i
//! ```
//!
//! Each feature `f_i` belongs to one contribution (lexical frequency, POS
//! connection, segmentation, unknown word, reading agreement, orthography,
//! local context), and says what it needs beyond the edge it is added for: the
//! edge alone, some state of the path before it, or the completed candidate.
//! Only the first two can be added during a search; a completed-only feature
//! is for ranking after it.
//!
//! The features are v1's nine search features and the neural cost, in their
//! own units, with one more: how many edges of the path are read as another
//! reading than typed (a typing correction). v1's search adds a correction's
//! extra cost to the lexical feature; here it is taken out again and counted
//! apart, so that it can be weighed, and learned, on its own. With the weights
//! of `weights_from`, the total is v1's score, whatever the path.
//!
//! Nothing here knows of the engine or of a file. See `docs/local-cost-contract.md`.
use super::{
    candidate::{LatticeEdge, Source},
    ranking::TYPED_FEATURES,
    slips::SLIP_COST,
};

/// The version of this contract. Learned weights name it, and are refused
/// when it differs. Any change of a feature's meaning, unit, order, scope or
/// contribution is a new version.
pub const COST_CONTRACT: &str = "oreoreime-v2-cost-1";

/// What part of the cost a feature is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Contribution {
    /// How common the word is: the dictionary's word cost.
    Lexical,
    /// Whether the grammar of two words joins: the dictionary's connection cost.
    Connection,
    /// How many pieces the reading is cut into.
    Segmentation,
    /// Kana that no dictionary has as a word.
    Unknown,
    /// Whether the words are read as typed, or as another reading.
    Reading,
    /// How the words are spelled: the spelling among others of the reading,
    /// kana where kanji is usual, the number of kanji.
    Orthography,
    /// How the words read together: language models of characters and words.
    Context,
}
impl Contribution {
    pub const ALL: [Self; 7] = [
        Self::Lexical,
        Self::Connection,
        Self::Segmentation,
        Self::Unknown,
        Self::Reading,
        Self::Orthography,
        Self::Context,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Lexical => "lexical",
            Self::Connection => "connection",
            Self::Segmentation => "segmentation",
            Self::Unknown => "unknown",
            Self::Reading => "reading",
            Self::Orthography => "orthography",
            Self::Context => "context",
        }
    }
    fn index(self) -> usize {
        Self::ALL.iter().position(|c| *c == self).unwrap()
    }
}

/// A state of the path before an edge that a feature needs. A search that
/// merges paths must keep them apart by these, or the cost changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    /// The right context id of the word before (the end of the input too).
    RightContext,
    /// The last two characters written.
    Characters,
    /// The dictionary id of the last word.
    LastWord,
    /// The dictionary id of the last content word.
    LastContentWord,
    /// What the word before is, as `kana::after` tells it.
    PreviousWord,
    /// Whether the word before is a single digit written out.
    PreviousDigit,
}

/// What a feature can be computed from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The edge and the reading around it alone.
    Edge,
    /// The edge and these states of the path before it. The end of the
    /// input is one more edge with the same states.
    History(&'static [State]),
    /// Only the completed candidate: not additive over edges, so not in the
    /// search, only in ranking after it.
    Completed,
}

/// What values a feature takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Values {
    /// Any finite number.
    Finite,
    /// A whole number at least 0.
    Count,
}
impl Values {
    fn admits(self, value: f64) -> bool {
        value.is_finite()
            && match self {
                Self::Finite => true,
                Self::Count => value >= 0.0 && value.fract() == 0.0,
            }
    }
}

/// One feature of the contract.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Feature {
    pub name: &'static str,
    /// Its place among the ten ranking numbers (v1's nine search features,
    /// then the neural cost), if it is one of them.
    pub v1: Option<usize>,
    pub contribution: Contribution,
    pub scope: Scope,
    pub values: Values,
    /// The unit and scaling of the value, as the engine computes it.
    pub unit: &'static str,
}

const UNIDIC: &str = "UniDic cost / 700, about nats";
const NATS: &str = "nats (-ln p)";

/// The features, in order: `Vector` and weights follow it.
pub const FEATURES: [Feature; 11] = [
    Feature {
        name: "lexical",
        v1: Some(0),
        contribution: Contribution::Lexical,
        // Digits written out after a single digit cost more: that part needs
        // the word before. Rarity, learned local costs and the numeral beside
        // typed digits need only the edge and the reading around it.
        scope: Scope::History(&[State::PreviousDigit]),
        values: Values::Finite,
        unit: UNIDIC,
    },
    Feature {
        name: "connection",
        v1: Some(1),
        contribution: Contribution::Connection,
        scope: Scope::History(&[State::RightContext]),
        values: Values::Finite,
        unit: UNIDIC,
    },
    Feature {
        name: "spelling",
        v1: Some(2),
        contribution: Contribution::Orthography,
        // The spelling prior is the edge's; kana where kanji is usual is not
        // counted after some words.
        scope: Scope::History(&[State::PreviousWord]),
        values: Values::Finite,
        unit: NATS,
    },
    Feature {
        name: "characters",
        v1: Some(3),
        contribution: Contribution::Context,
        scope: Scope::History(&[State::Characters]),
        values: Values::Finite,
        unit: NATS,
    },
    Feature {
        name: "words",
        v1: Some(4),
        contribution: Contribution::Context,
        scope: Scope::History(&[State::LastWord]),
        values: Values::Finite,
        unit: "nats, -ln of a smoothed association ratio, each pair within [-5, 8]",
    },
    Feature {
        name: "tokens",
        v1: Some(5),
        contribution: Contribution::Segmentation,
        scope: Scope::Edge,
        values: Values::Count,
        unit: "edges, not counting letters, digits and symbols kept as typed",
    },
    Feature {
        name: "kanji",
        v1: Some(6),
        contribution: Contribution::Orthography,
        scope: Scope::Edge,
        values: Values::Count,
        unit: "characters U+3400..=U+9FFF",
    },
    Feature {
        name: "unknownKana",
        v1: Some(7),
        contribution: Contribution::Unknown,
        scope: Scope::Edge,
        values: Values::Count,
        unit: "edges of kana that are no dictionary word",
    },
    Feature {
        name: "content",
        v1: Some(8),
        contribution: Contribution::Context,
        scope: Scope::History(&[State::LastContentWord]),
        values: Values::Finite,
        unit: "nats, association of content words (or of their classes)",
    },
    Feature {
        name: "corrections",
        v1: None,
        contribution: Contribution::Reading,
        scope: Scope::Edge,
        values: Values::Count,
        unit: "edges read as another reading than typed",
    },
    Feature {
        name: "neural",
        v1: Some(9),
        contribution: Contribution::Context,
        scope: Scope::Completed,
        values: Values::Finite,
        unit: "nats of the character model over the whole candidate",
    },
];

pub const LEXICAL: usize = 0;
pub const TOKENS: usize = 5;
pub const KANJI: usize = 6;
pub const UNKNOWN_KANA: usize = 7;
pub const CORRECTIONS: usize = 9;
pub const NEURAL: usize = 10;
/// How many of the features a search adds; the rest are completed-only.
pub const SEARCHED: usize = 10;

/// The features of one path, in the order of `FEATURES`.
pub type Vector = [f64; FEATURES.len()];

/// What the path features of `ranking::typed` are, for ranking after the
/// search. None of them is in the cost yet (no weight): they are listed so
/// that a learned cost that takes one up knows what it is.
pub const TYPED: [(&str, Contribution, Scope); 11] = [
    ("dictionaryWords", Contribution::Lexical, Scope::Edge),
    ("nameWords", Contribution::Lexical, Scope::Edge),
    ("kanaPieces", Contribution::Segmentation, Scope::Edge),
    ("kanaRuns", Contribution::Unknown, Scope::Edge),
    ("verbatim", Contribution::Segmentation, Scope::Edge),
    ("numbers", Contribution::Segmentation, Scope::Edge),
    ("rareSpellings", Contribution::Orthography, Scope::Edge),
    ("spellingRank", Contribution::Orthography, Scope::Edge),
    ("singleKanji", Contribution::Orthography, Scope::Edge),
    // A largest share is not a sum over edges.
    ("longestWord", Contribution::Segmentation, Scope::Completed),
    // A diagnosis of the lattice, not of the candidate.
    ("unmatched", Contribution::Segmentation, Scope::Completed),
];

#[derive(Clone, Debug, PartialEq)]
pub enum CostError {
    /// A value or weight that is not finite, or outside its feature's values.
    Value(&'static str),
    /// Weights neither of the search (9) nor of the ranking (10).
    Length(usize),
}
impl std::fmt::Display for CostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Value(name) => write!(f, "invalid value of {name}"),
            Self::Length(n) => write!(f, "expected 9 or 10 weights, got {n}"),
        }
    }
}

/// The contract's features of a path from v1's nine search features, the
/// number of corrected edges on it, and the neural cost if it has one.
pub fn from_search(
    search: &[f64; 9],
    corrections: usize,
    neural: Option<f64>,
) -> Result<Vector, CostError> {
    from_search_at(search, corrections, neural, SLIP_COST)
}

/// As `from_search`, for a search that adds CORRECTION_COST for each corrected
/// edge (`--v2-correction-cost`).
pub fn from_search_at(
    search: &[f64; 9],
    corrections: usize,
    neural: Option<f64>,
    correction_cost: f64,
) -> Result<Vector, CostError> {
    let mut v = [0.0; FEATURES.len()];
    v[..9].copy_from_slice(search);
    v[LEXICAL] -= correction_cost * corrections as f64;
    v[CORRECTIONS] = corrections as f64;
    v[NEURAL] = neural.unwrap_or(0.0);
    check(&v)?;
    Ok(v)
}

fn check(v: &Vector) -> Result<(), CostError> {
    for (value, feature) in v.iter().zip(&FEATURES) {
        if !feature.values.admits(*value) {
            return Err(CostError::Value(feature.name));
        }
    }
    Ok(())
}

/// The contract's weights for the weights of v1's search (9) or ranking
/// (10, the last for the neural cost). A correction weighs what v1's search
/// adds for it, so that the total stays v1's score.
pub fn weights_from(v1: &[f64]) -> Result<Vector, CostError> {
    weights_from_at(v1, SLIP_COST)
}

/// As `weights_from`, for a search that adds CORRECTION_COST for each corrected
/// edge: the weight of `corrections` is that times the weight of `lexical`.
pub fn weights_from_at(v1: &[f64], correction_cost: f64) -> Result<Vector, CostError> {
    if v1.len() != 9 && v1.len() != 10 {
        return Err(CostError::Length(v1.len()));
    }
    let mut w = [0.0; FEATURES.len()];
    for (weight, feature) in w.iter_mut().zip(&FEATURES) {
        if let Some(at) = feature.v1.filter(|at| *at < v1.len()) {
            *weight = v1[at];
        }
    }
    w[CORRECTIONS] = v1[LEXICAL] * correction_cost;
    if let Some(name) = w
        .iter()
        .zip(&FEATURES)
        .find_map(|(w, f)| (!w.is_finite()).then_some(f.name))
    {
        return Err(CostError::Value(name));
    }
    Ok(w)
}

/// The cost of a path, by contribution.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Contributions([f64; 7]);
impl Contributions {
    pub fn get(&self, contribution: Contribution) -> f64 {
        self.0[contribution.index()]
    }
    /// The cost of the path: the sum of all contributions.
    pub fn total(&self) -> f64 {
        self.0.iter().sum()
    }
    /// Each contribution by its name, in the order of `Contribution::ALL`.
    pub fn named(&self) -> impl Iterator<Item = (&'static str, f64)> + '_ {
        Contribution::ALL.iter().map(|c| (c.name(), self.get(*c)))
    }
}

/// `w_i · f_i` summed by contribution. Refuses values outside their
/// features' values and weights that are not finite, rather than give a cost
/// that is not a number or that no search can reproduce.
pub fn contributions(v: &Vector, w: &Vector) -> Result<Contributions, CostError> {
    check(v)?;
    let mut by = [0.0; 7];
    for ((value, weight), feature) in v.iter().zip(w).zip(&FEATURES) {
        if !weight.is_finite() {
            return Err(CostError::Value(feature.name));
        }
        by[feature.contribution.index()] += value * weight;
    }
    if by.iter().any(|c| !c.is_finite()) {
        return Err(CostError::Value("cost"));
    }
    Ok(Contributions(by))
}

/// The features one edge adds by itself, whatever path it is on: the
/// `Scope::Edge` part of each. What depends on the path before it (the digit
/// beside a digit, kana after some words, connection, language models) is
/// not here.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EdgeLocal {
    /// The word's own lexical cost, without a correction's extra cost.
    pub lexical: f64,
    /// The spelling prior of the word (kana where kanji is usual is not in it).
    pub spelling: f64,
    pub tokens: f64,
    pub kanji: f64,
    pub unknown_kana: f64,
    pub corrections: f64,
}

/// How v1's search is told what an edge is: a word, kana, kept as typed, or a
/// number. v2's adapter hands edges to the search by this.
pub fn structural(source: Source) -> u8 {
    match source {
        Source::Kana | Source::Katakana => 1,
        Source::Verbatim => 2,
        Source::Number => 3,
        _ => 0,
    }
}

pub fn is_kanji(c: char) -> bool {
    ('\u{3400}'..='\u{9fff}').contains(&c)
}

pub fn edge_local(edge: &LatticeEdge) -> EdgeLocal {
    edge_local_at(edge, SLIP_COST)
}

/// As `edge_local`, in a lattice whose corrected edges cost CORRECTION_COST more.
pub fn edge_local_at(edge: &LatticeEdge, correction_cost: f64) -> EdgeLocal {
    let structural = structural(edge.source);
    let corrected = edge.source == Source::Correction;
    EdgeLocal {
        lexical: if corrected {
            edge.cost - correction_cost
        } else {
            edge.cost
        },
        spelling: edge.features.prior,
        tokens: if structural == 2 { 0.0 } else { 1.0 },
        kanji: edge.surface.chars().filter(|c| is_kanji(*c)).count() as f64,
        unknown_kana: if structural == 1 { 1.0 } else { 0.0 },
        corrections: f64::from(u8::from(corrected)),
    }
}

/// A stable fingerprint of the contract (FNV-1a, 64 bits, of the version and
/// every feature's name, place, contribution, scope, values and unit), to be
/// recorded with learned weights beside the version.
pub fn fingerprint() -> String {
    let mut text = String::from(COST_CONTRACT);
    for f in FEATURES {
        text.push_str(&format!(
            "\n{}|{:?}|{}|{:?}|{:?}|{}",
            f.name,
            f.v1,
            f.contribution.name(),
            f.scope,
            f.values,
            f.unit
        ));
    }
    for (name, contribution, scope) in TYPED {
        text.push_str(&format!("\n{name}|{}|{scope:?}", contribution.name()));
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// The typed features, in `ranking::TYPED_FEATURES` order, must be the same.
pub fn typed_names_match() -> bool {
    TYPED.iter().map(|t| t.0).eq(TYPED_FEATURES.iter().copied())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::{
        candidate::{AnalyzedInput, EdgeFeatures, EdgeId, Offer, Pos},
        request::{ConversionRequest, Fields},
    };

    /// v1's score: the features times the weights, summed in order.
    fn v1_score(features: &[f64], weights: &[f64]) -> f64 {
        features.iter().zip(weights).map(|(a, b)| a * b).sum()
    }
    /// A small reproducible generator (PCG-like), seeded.
    struct Numbers(u64);
    impl Numbers {
        fn next(&mut self) -> f64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 11) as f64) / ((1u64 << 53) as f64)
        }
        fn between(&mut self, low: f64, high: f64) -> f64 {
            low + (high - low) * self.next()
        }
    }
    const SHIPPED: [f64; 10] = [
        0.621, 1.045, 2.64, 0.89, 0.796, 3.461, -0.561, -0.017, 0.464, 0.626,
    ];

    #[test]
    fn the_contract_is_versioned_and_complete() {
        assert_eq!(COST_CONTRACT, "oreoreime-v2-cost-1");
        // Pinned: a change of the table without a new version fails here.
        assert_eq!(fingerprint(), fingerprint());
        assert_eq!(fingerprint(), "0930182ed0a408c2");
        let names: std::collections::HashSet<_> = FEATURES.iter().map(|f| f.name).collect();
        assert_eq!(names.len(), FEATURES.len());
        // Every ranking number is taken once, in order, and named as v1 names it.
        let v1: Vec<usize> = FEATURES.iter().filter_map(|f| f.v1).collect();
        assert_eq!(v1, (0..10).collect::<Vec<_>>());
        for (f, name) in FEATURES.iter().zip(crate::explain::FEATURES) {
            assert_eq!(f.name, name);
        }
        for c in Contribution::ALL {
            assert!(FEATURES.iter().any(|f| f.contribution == c), "{c:?}");
        }
        // Only the features after SEARCHED are completed-only.
        for (i, f) in FEATURES.iter().enumerate() {
            assert_eq!(f.scope == Scope::Completed, i >= SEARCHED, "{}", f.name);
        }
        assert_eq!(
            [LEXICAL, TOKENS, KANJI, UNKNOWN_KANA, CORRECTIONS, NEURAL].map(|i| FEATURES[i].name),
            [
                "lexical",
                "tokens",
                "kanji",
                "unknownKana",
                "corrections",
                "neural"
            ]
        );
        assert!(typed_names_match());
    }

    #[test]
    fn each_feature_goes_to_its_contribution() {
        let w = weights_from(&SHIPPED).unwrap();
        let expected = [
            (0, Contribution::Lexical),
            (1, Contribution::Connection),
            (2, Contribution::Orthography),
            (3, Contribution::Context),
            (4, Contribution::Context),
            (5, Contribution::Segmentation),
            (6, Contribution::Orthography),
            (7, Contribution::Unknown),
            (8, Contribution::Context),
            (9, Contribution::Reading),
            (10, Contribution::Context),
        ];
        for (i, contribution) in expected {
            let mut v = [0.0; FEATURES.len()];
            v[i] = 2.0;
            let c = contributions(&v, &w).unwrap();
            for other in Contribution::ALL {
                let want = if other == contribution {
                    2.0 * w[i]
                } else {
                    0.0
                };
                assert_eq!(c.get(other), want, "{} {other:?}", FEATURES[i].name);
            }
            assert_eq!(c.total(), 2.0 * w[i]);
        }
        // Weights of the ranking and of the search map onto the same places.
        assert_eq!(w[NEURAL], 0.626);
        assert_eq!(w[CORRECTIONS], 0.621 * SLIP_COST);
        let search = weights_from(&SHIPPED[..9]).unwrap();
        assert_eq!(search[NEURAL], 0.0);
        assert_eq!(search[..9], w[..9]);
    }

    #[test]
    fn the_total_is_v1s_score_for_any_path() {
        let mut numbers = Numbers(79);
        for _ in 0..2_000 {
            let corrections = (numbers.next() * 3.0) as usize;
            let search = [
                numbers.between(-5.0, 60.0) + SLIP_COST * corrections as f64,
                numbers.between(-10.0, 30.0),
                numbers.between(-2.0, 20.0),
                numbers.between(0.0, 80.0),
                numbers.between(-5.0, 8.0),
                (numbers.next() * 12.0).floor(),
                (numbers.next() * 12.0).floor(),
                (numbers.next() * 4.0).floor(),
                numbers.between(-5.0, 8.0),
            ];
            let neural = numbers.between(0.0, 90.0);
            let weights: Vec<f64> = SHIPPED
                .iter()
                .map(|w| w * numbers.between(0.5, 1.5))
                .collect();
            let v = from_search(&search, corrections, Some(neural)).unwrap();
            let c = contributions(&v, &weights_from(&weights).unwrap()).unwrap();
            let mut ranking = search.to_vec();
            ranking.push(neural);
            let want = v1_score(&ranking, &weights);
            assert!(
                (c.total() - want).abs() <= 1e-9 * want.abs().max(1.0),
                "{} {want}",
                c.total()
            );
            let want = v1_score(&search, &weights[..9]);
            let c = contributions(
                &from_search(&search, corrections, None).unwrap(),
                &weights_from(&weights[..9]).unwrap(),
            )
            .unwrap();
            assert!((c.total() - want).abs() <= 1e-9 * want.abs().max(1.0));
        }
    }

    #[test]
    fn a_correction_is_counted_apart_from_the_word() {
        let mut search = [0.0; 9];
        search[LEXICAL] = 3.0 + 2.0 * SLIP_COST;
        let v = from_search(&search, 2, None).unwrap();
        assert_eq!((v[LEXICAL], v[CORRECTIONS]), (3.0, 2.0));
        let w = weights_from(&[1.0, 1.5, 4.0, 2.0, 2.0, 2.0, -1.0, 0.0, 0.0]).unwrap();
        let c = contributions(&v, &w).unwrap();
        assert_eq!(c.get(Contribution::Lexical), 3.0);
        assert_eq!(c.get(Contribution::Reading), 24.0);
        assert_eq!(c.total(), search[LEXICAL]);
        // A learned weight of corrections moves only the reading part.
        let mut learned = w;
        learned[CORRECTIONS] = 5.0;
        let c = contributions(&v, &learned).unwrap();
        assert_eq!(
            (c.get(Contribution::Lexical), c.get(Contribution::Reading)),
            (3.0, 10.0)
        );
    }

    #[test]
    fn values_that_no_search_gives_are_refused() {
        let w = weights_from(&SHIPPED).unwrap();
        let good = from_search(&[1.0; 9], 0, Some(1.0)).unwrap();
        for (i, bad) in [
            (0, f64::NAN),
            (1, f64::INFINITY),
            (8, f64::NAN),
            (5, 1.5),
            (6, -1.0),
            (7, 0.25),
            (9, 1.5),
            (10, f64::NEG_INFINITY),
        ] {
            let mut v = good;
            v[i] = bad;
            assert_eq!(
                contributions(&v, &w),
                Err(CostError::Value(FEATURES[i].name))
            );
        }
        let mut nan = w;
        nan[4] = f64::NAN;
        assert_eq!(contributions(&good, &nan), Err(CostError::Value("words")));
        let mut huge = w;
        huge[0] = f64::MAX;
        let mut big = good;
        big[0] = f64::MAX;
        assert_eq!(contributions(&big, &huge), Err(CostError::Value("cost")));
        assert_eq!(weights_from(&[1.0; 8]), Err(CostError::Length(8)));
        assert_eq!(weights_from(&[1.0; 11]), Err(CostError::Length(11)));
        assert_eq!(
            weights_from(&[f64::NAN, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0]),
            Err(CostError::Value("lexical"))
        );
        // A correction count is never taken from a negative lexical cost alone:
        // the counts are checked, the lexical cost may be any finite number.
        let v = from_search(&[0.0; 9], 1, None).unwrap();
        assert_eq!(v[LEXICAL], -SLIP_COST);
        assert!(from_search(&[f64::NAN, 0., 0., 0., 0., 0., 0., 0., 0.], 0, None).is_err());
    }

    fn edge(
        input: &AnalyzedInput,
        end: usize,
        surface: &str,
        source: Source,
        cost: f64,
    ) -> LatticeEdge {
        LatticeEdge {
            id: EdgeId(0),
            span: input.span(0, end).unwrap(),
            surface: surface.into(),
            corrected: (source == Source::Correction).then(|| "あめ".into()),
            source,
            generator: "test",
            word: source.is_word().then_some(1),
            pos: Some(Pos {
                left: 1,
                right: 1,
                label: None,
            }),
            rank: 0,
            fallback: false,
            offer: Offer::Always,
            cost,
            features: EdgeFeatures {
                prior: 0.25,
                kana: 0.5,
            },
        }
    }

    #[test]
    fn an_edge_adds_what_v1s_search_adds_for_it() {
        let request = ConversionRequest::new(0, "あえ", 5, &Fields::default()).unwrap();
        let input = AnalyzedInput::of(&request);
        let cases = [
            (
                Source::Dictionary,
                "漢字",
                1.5,
                EdgeLocal {
                    lexical: 1.5,
                    spelling: 0.25,
                    tokens: 1.0,
                    kanji: 2.0,
                    unknown_kana: 0.0,
                    corrections: 0.0,
                },
            ),
            (
                Source::Name,
                "㐀字か",
                2.0,
                EdgeLocal {
                    lexical: 2.0,
                    spelling: 0.25,
                    tokens: 1.0,
                    kanji: 2.0,
                    unknown_kana: 0.0,
                    corrections: 0.0,
                },
            ),
            (
                Source::Kana,
                "あえ",
                20.0,
                EdgeLocal {
                    lexical: 20.0,
                    spelling: 0.25,
                    tokens: 1.0,
                    kanji: 0.0,
                    unknown_kana: 1.0,
                    corrections: 0.0,
                },
            ),
            (
                Source::Katakana,
                "アエ",
                8.0,
                EdgeLocal {
                    lexical: 8.0,
                    spelling: 0.25,
                    tokens: 1.0,
                    kanji: 0.0,
                    unknown_kana: 1.0,
                    corrections: 0.0,
                },
            ),
            (
                Source::Verbatim,
                "ab",
                0.1,
                EdgeLocal {
                    lexical: 0.1,
                    spelling: 0.25,
                    tokens: 0.0,
                    kanji: 0.0,
                    unknown_kana: 0.0,
                    corrections: 0.0,
                },
            ),
            (
                Source::Number,
                "二",
                0.1,
                EdgeLocal {
                    lexical: 0.1,
                    spelling: 0.25,
                    tokens: 1.0,
                    kanji: 1.0,
                    unknown_kana: 0.0,
                    corrections: 0.0,
                },
            ),
            (
                Source::Correction,
                "雨",
                1.0 + SLIP_COST,
                EdgeLocal {
                    lexical: 1.0,
                    spelling: 0.25,
                    tokens: 1.0,
                    kanji: 1.0,
                    unknown_kana: 0.0,
                    corrections: 1.0,
                },
            ),
        ];
        for (source, surface, cost, want) in cases {
            assert_eq!(
                edge_local(&edge(&input, 2, surface, source, cost)),
                want,
                "{source:?}"
            );
        }
        assert_eq!(
            [
                Source::Dictionary,
                Source::Kana,
                Source::Katakana,
                Source::Verbatim,
                Source::Number,
                Source::Correction
            ]
            .map(structural),
            [0, 1, 1, 2, 3, 0]
        );
    }

    #[test]
    fn the_same_inputs_give_the_same_numbers() {
        let run = || {
            let mut numbers = Numbers(79);
            let w = weights_from(&SHIPPED).unwrap();
            (0..100)
                .map(|_| {
                    let mut search = [0.0; 9];
                    for s in search.iter_mut().take(5) {
                        *s = numbers.between(0.0, 10.0);
                    }
                    let v = from_search(&search, 0, Some(numbers.next())).unwrap();
                    contributions(&v, &w).unwrap().total().to_bits()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(run(), run());
    }
}
