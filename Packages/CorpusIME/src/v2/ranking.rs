//! What the ranking stage of v2 is given beside v1's features: how the path of
//! each candidate is made, from the typed lattice (#82). Nothing here knows of
//! the engine; a path comes as its words, and the lattice says what each is.
//!
//! The features are counts and sizes only. They never say a candidate is
//! wrong: a reading spelled in kana, an unknown word or a name are as they are,
//! and what to make of them is learned, and judged, after the search.
use super::candidate::{Lattice, LatticeEdge, Source};

/// The names of `typed`, in order. A ranking model names them too, and is
/// refused when they differ.
pub const TYPED_FEATURES: [&str; 11] = [
    "dictionaryWords",
    "nameWords",
    "kanaPieces",
    "kanaRuns",
    "verbatim",
    "numbers",
    "rareSpellings",
    "spellingRank",
    "singleKanji",
    "longestWord",
    "unmatched",
];

/// How a word of a path was made, as v1's search notes it: from a dictionary,
/// a run of kana, as typed, or a number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Made {
    Word,
    Kana,
    AsTyped,
    Number,
}
impl Made {
    pub fn from_structural(value: u8) -> Self {
        match value {
            0 => Self::Word,
            1 => Self::Kana,
            2 => Self::AsTyped,
            _ => Self::Number,
        }
    }
    fn fits(self, edge: &LatticeEdge, left: u16) -> bool {
        match self {
            Self::Word => {
                matches!(edge.source, Source::Dictionary | Source::Name)
                    && edge.pos.as_ref().is_some_and(|p| p.left == left)
            }
            Self::Kana => matches!(edge.source, Source::Kana | Source::Katakana) && !edge.fallback,
            Self::AsTyped => edge.fallback || edge.source == Source::Verbatim,
            Self::Number => edge.source == Source::Number,
        }
    }
}

/// One word of a path: its length in the reading, spelling, left context id
/// and how it was made.
pub struct PathWord<'a> {
    pub length: usize,
    pub surface: &'a str,
    pub left: u16,
    pub made: Made,
}

/// The edge of the lattice that a word of a path is, if there is one.
pub(crate) fn edge_of<'l>(
    lattice: &'l Lattice,
    at: usize,
    word: &PathWord,
) -> Option<&'l LatticeEdge> {
    lattice.starting_at(at).find(|e| {
        e.span.end() == at + word.length
            && &*e.surface == word.surface
            && word.made.fits(e, word.left)
    })
}

/// `TYPED_FEATURES` of one path over the whole input.
pub fn typed(lattice: &Lattice, words: &[PathWord]) -> [f64; TYPED_FEATURES.len()] {
    let mut f = [0.0; TYPED_FEATURES.len()];
    let total = lattice.input().len().max(1) as f64;
    let mut at = 0;
    for word in words {
        match edge_of(lattice, at, word) {
            // v1 makes runs of kana and pieces as typed of its own as well.
            None => match word.made {
                Made::Word => f[10] += 1.0,
                Made::Kana | Made::AsTyped if word.length == 1 => f[2] += 1.0,
                Made::Kana => f[3] += 1.0,
                Made::AsTyped => f[4] += 1.0,
                Made::Number => f[5] += 1.0,
            },
            Some(edge) => {
                match edge.source {
                    Source::Dictionary => f[0] += 1.0,
                    Source::Name => f[1] += 1.0,
                    _ if edge.fallback => f[2] += 1.0,
                    Source::Kana | Source::Katakana => f[3] += 1.0,
                    Source::Verbatim => f[4] += 1.0,
                    Source::Number => f[5] += 1.0,
                    _ => {}
                }
                if matches!(edge.source, Source::Dictionary | Source::Name) {
                    f[6] += f64::from(u8::from(edge.rank > 0));
                    f[7] += (1.0 + edge.rank as f64).ln();
                    let mut chars = edge.surface.chars();
                    if let (Some(c), None) = (chars.next(), chars.next()) {
                        f[8] += f64::from(u8::from(('\u{3400}'..='\u{9fff}').contains(&c)));
                    }
                }
            }
        }
        f[9] = f[9].max(word.length as f64 / total);
        at += word.length;
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::{
        candidate::{AnalyzedInput, EdgeFeatures, EdgeId, Offer, Pos},
        request::{ConversionRequest, Fields},
    };

    fn edge(
        input: &AnalyzedInput,
        start: usize,
        end: usize,
        surface: &str,
        source: Source,
        rank: usize,
        fallback: bool,
    ) -> LatticeEdge {
        LatticeEdge {
            id: EdgeId(0),
            span: input.span(start, end).unwrap(),
            surface: surface.into(),
            corrected: None,
            source,
            generator: "test",
            word: None,
            pos: source.is_word().then_some(Pos {
                left: 1,
                right: 1,
                label: None,
            }),
            rank,
            fallback,
            offer: Offer::Always,
            cost: 1.0,
            features: EdgeFeatures::default(),
        }
    }
    fn word(length: usize, surface: &str, made: Made) -> PathWord<'_> {
        PathWord {
            length,
            surface,
            left: 1,
            made,
        }
    }
    #[test]
    fn a_path_is_described_by_the_edges_it_takes() {
        let request = ConversionRequest::new(0, "かんじあめ1", 5, &Fields::default()).unwrap();
        let input = AnalyzedInput::of(&request);
        let mut lattice = Lattice::new(input.clone());
        for e in [
            edge(&input, 0, 3, "漢字", Source::Dictionary, 0, false),
            edge(&input, 0, 3, "感じ", Source::Dictionary, 1, false),
            edge(&input, 3, 5, "飴", Source::Dictionary, 2, false),
            edge(&input, 3, 4, "あ", Source::Kana, 0, true),
            edge(&input, 4, 5, "め", Source::Kana, 0, true),
            edge(&input, 5, 6, "1", Source::Verbatim, 0, false),
        ] {
            lattice.add(e).unwrap();
        }
        let f = typed(
            &lattice,
            &[
                word(3, "感じ", Made::Word),
                word(2, "飴", Made::Word),
                word(1, "1", Made::AsTyped),
            ],
        );
        assert_eq!(f[0], 2.0);
        assert_eq!(f[4], 1.0);
        assert_eq!(f[6], 2.0);
        assert!((f[7] - (2f64.ln() + 3f64.ln())).abs() < 1e-9);
        assert_eq!(f[8], 1.0);
        assert!((f[9] - 0.5).abs() < 1e-9);
        assert_eq!(f[10], 0.0);
        let f = typed(
            &lattice,
            &[
                word(3, "漢字", Made::Word),
                word(1, "あ", Made::AsTyped),
                word(1, "め", Made::AsTyped),
                word(1, "１", Made::AsTyped),
            ],
        );
        // Pieces as typed that the lattice does not have are counted as made.
        assert_eq!((f[0], f[2], f[6], f[10]), (1.0, 3.0, 0.0, 0.0));
        let f = typed(&lattice, &[word(3, "かんじ", Made::Kana)]);
        assert_eq!((f[3], f[10]), (1.0, 0.0));
        // The grammar must fit too: a word of another left context is not this edge.
        let other = PathWord {
            length: 3,
            surface: "漢字",
            left: 9,
            made: Made::Word,
        };
        assert_eq!(typed(&lattice, &[other])[10], 1.0);
    }
}
