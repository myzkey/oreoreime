//! The generators of lattice edges, each of one kind, behind one interface.
//! They see the dictionary only through `Lexicon`, so nothing here knows of
//! the engine or of a file.
//!
//! The edges are v1's, typed: the same words with the same costs, so that a
//! search over them finds what v1 finds. What v1 did not have is added by
//! generators of its own (`Loanword`), offered to the search or kept for
//! analysis only.
use super::{
    analysis::{Analysis, InputKind},
    candidate::{EdgeFeatures, EdgeId, Lattice, LatticeEdge, Offer, Pos, Source},
    request::ConversionRequest,
    stages::{Cancel, Generator},
    V2Error,
};
use std::sync::Arc;

/// A word of a dictionary, as the lexicon gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub surface: Arc<str>,
    pub left: u16,
    pub right: u16,
    /// The lexical cost, lower being commoner.
    pub lexical: f64,
    /// The cost of this spelling among the spellings of the word.
    pub prior: f64,
    /// The extra cost of kana where kanji is usual, if any.
    pub kana: f64,
    pub word: u32,
    pub source: Source,
}
/// The words of one reading, commonest first, and whether longer readings
/// start with it.
#[derive(Clone, Debug, Default)]
pub struct Entries {
    pub words: Vec<Entry>,
    pub more: bool,
}
/// The dictionaries, as generators see them.
pub trait Lexicon {
    fn words(&mut self, reading: &str) -> Result<Entries, V2Error>;
    /// The grammar of a numeral, given to digits as they are typed.
    fn number(&self) -> Option<Entry>;
}

impl<L: Lexicon + ?Sized> Lexicon for &mut L {
    fn words(&mut self, reading: &str) -> Result<Entries, V2Error> {
        (**self).words(reading)
    }
    fn number(&self) -> Option<Entry> {
        (**self).number()
    }
}
/// One lexicon for more than one generator, each with a `&RefCell` of it.
impl<L: Lexicon> Lexicon for &std::cell::RefCell<L> {
    fn words(&mut self, reading: &str) -> Result<Entries, V2Error> {
        self.borrow_mut().words(reading)
    }
    fn number(&self) -> Option<Entry> {
        self.borrow().number()
    }
}

/// The longest reading looked up from one position, as for v1.
pub const LONGEST_KEY: usize = 64;
/// The cost of a word made of kana that no dictionary has, by its length.
pub fn unknown_cost(length: usize) -> f64 {
    8.0 + 1.5 * length as f64
}
/// The cost of one character as typed: kana is costly, other text is cheap.
fn fallback_cost(kana: bool) -> f64 {
    if kana {
        20.0
    } else {
        0.1
    }
}
fn is_kana(c: char) -> bool {
    ('ぁ'..='ヿ').contains(&c)
}
fn is_hiragana(c: char) -> bool {
    ('ぁ'..='ゖ').contains(&c)
}
fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || ('０'..='９').contains(&c)
}
pub fn katakana(text: &str) -> String {
    text.chars()
        .map(|c| {
            if is_hiragana(c) {
                char::from_u32(c as u32 + 96).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

struct Made {
    start: usize,
    end: usize,
    surface: Arc<str>,
    source: Source,
    word: Option<u32>,
    pos: Option<Pos>,
    rank: usize,
    fallback: bool,
    offer: Offer,
    cost: f64,
    prior: f64,
    kana: f64,
}
impl Made {
    fn plain(
        start: usize,
        end: usize,
        surface: impl Into<Arc<str>>,
        source: Source,
        cost: f64,
    ) -> Self {
        Self {
            start,
            end,
            surface: surface.into(),
            source,
            word: None,
            pos: None,
            rank: 0,
            fallback: false,
            offer: Offer::Always,
            cost,
            prior: 0.0,
            kana: 0.0,
        }
    }
    fn add(self, generator: &'static str, lattice: &mut Lattice) -> Result<EdgeId, V2Error> {
        let span = lattice.input().span(self.start, self.end)?;
        lattice.add(LatticeEdge {
            id: EdgeId(0),
            span,
            surface: self.surface,
            corrected: None,
            source: self.source,
            generator,
            word: self.word,
            pos: self.pos,
            rank: self.rank,
            fallback: self.fallback,
            offer: self.offer,
            cost: self.cost,
            features: EdgeFeatures {
                prior: self.prior,
                kana: self.kana,
            },
        })
    }
}

fn check(request: &ConversionRequest, cancel: &dyn Cancel) -> Result<(), V2Error> {
    if cancel.cancelled() {
        Err(V2Error::Cancelled)
    } else if request.budget().expired() {
        Err(V2Error::Timeout)
    } else {
        Ok(())
    }
}

/// Words of the dictionaries (system words and names; the forms of inflected
/// words are entries of their own), at most `homophones` for each reading.
pub struct Lexical<'a> {
    pub lexicon: &'a mut dyn Lexicon,
    pub homophones: usize,
}
impl Generator for Lexical<'_> {
    fn name(&self) -> &'static str {
        "lexical"
    }
    fn generate(
        &mut self,
        request: &ConversionRequest,
        analysis: &Analysis,
        lattice: &mut Lattice,
        cancel: &dyn Cancel,
    ) -> Result<(), V2Error> {
        let input = &analysis.input;
        let chars: Vec<char> = request.reading().chars().collect();
        for pos in 0..chars.len() {
            check(request, cancel)?;
            if !input.is_boundary(pos) {
                continue;
            }
            let mut key = String::new();
            for (end, c) in chars.iter().enumerate().skip(pos).take(LONGEST_KEY) {
                key.push(*c);
                let found = self.lexicon.words(&key)?;
                if input.is_boundary(end + 1) {
                    for (rank, w) in found.words.iter().take(self.homophones).enumerate() {
                        Made {
                            word: Some(w.word),
                            pos: Some(Pos {
                                left: w.left,
                                right: w.right,
                                label: None,
                            }),
                            rank,
                            prior: w.prior,
                            kana: w.kana,
                            ..Made::plain(pos, end + 1, w.surface.clone(), w.source, w.lexical)
                        }
                        .add(self.name(), lattice)?;
                    }
                }
                if !found.more {
                    break;
                }
            }
        }
        Ok(())
    }
}

/// Kana that no dictionary has, as a word of its own: from each hiragana to
/// the end of its run, in hiragana and in katakana. As in v1, offered only
/// when the search asks for unknown words.
pub struct UnknownRuns;
impl Generator for UnknownRuns {
    fn name(&self) -> &'static str {
        "unknown"
    }
    fn generate(
        &mut self,
        request: &ConversionRequest,
        analysis: &Analysis,
        lattice: &mut Lattice,
        cancel: &dyn Cancel,
    ) -> Result<(), V2Error> {
        let input = &analysis.input;
        let chars: Vec<char> = request.reading().chars().collect();
        for pos in 0..chars.len() {
            check(request, cancel)?;
            if !is_hiragana(chars[pos]) || !input.is_boundary(pos) {
                continue;
            }
            let mut end = pos + 1;
            while end < chars.len()
                && end - pos < LONGEST_KEY
                && (is_hiragana(chars[end]) || chars[end] == 'ー')
            {
                end += 1;
            }
            if end - pos < 2 || !input.is_boundary(end) {
                continue;
            }
            let text: String = chars[pos..end].iter().collect();
            let cost = unknown_cost(end - pos);
            let spelled = katakana(&text);
            for (surface, source) in [(text, Source::Kana), (spelled, Source::Katakana)] {
                Made {
                    offer: Offer::Unknown,
                    ..Made::plain(pos, end, surface, source, cost)
                }
                .add(self.name(), lattice)?;
            }
        }
        Ok(())
    }
}

/// Each character as it is typed, so that every input has a way through.
/// Marks stay with the character before them.
pub struct AsTyped;
impl Generator for AsTyped {
    fn name(&self) -> &'static str {
        "fallback"
    }
    fn generate(
        &mut self,
        request: &ConversionRequest,
        analysis: &Analysis,
        lattice: &mut Lattice,
        cancel: &dyn Cancel,
    ) -> Result<(), V2Error> {
        let input = &analysis.input;
        let chars: Vec<char> = request.reading().chars().collect();
        for pos in 0..chars.len() {
            check(request, cancel)?;
            if !input.is_boundary(pos) {
                continue;
            }
            let mut end = pos + 1;
            while !input.is_boundary(end) {
                end += 1;
            }
            let kana = is_kana(chars[pos]);
            let source = if kana { Source::Kana } else { Source::Verbatim };
            let text: String = chars[pos..end].iter().collect();
            Made {
                fallback: true,
                ..Made::plain(pos, end, text, source, fallback_cost(kana))
            }
            .add(self.name(), lattice)?;
        }
        Ok(())
    }
}

/// Letters and digits typed together, with the . _ - between them, as one.
pub struct Verbatim;
impl Generator for Verbatim {
    fn name(&self) -> &'static str {
        "verbatim"
    }
    fn generate(
        &mut self,
        request: &ConversionRequest,
        analysis: &Analysis,
        lattice: &mut Lattice,
        cancel: &dyn Cancel,
    ) -> Result<(), V2Error> {
        let input = &analysis.input;
        let chars: Vec<char> = request.reading().chars().collect();
        for pos in 0..chars.len() {
            check(request, cancel)?;
            if !chars[pos].is_ascii_alphanumeric() || !input.is_boundary(pos) {
                continue;
            }
            let mut end = pos + 1;
            while end < chars.len()
                && (chars[end].is_ascii_alphanumeric() || "._-".contains(chars[end]))
            {
                end += 1;
            }
            if end > pos + 1 && input.is_boundary(end) {
                let text: String = chars[pos..end].iter().collect();
                Made::plain(pos, end, text, Source::Verbatim, 0.1).add(self.name(), lattice)?;
            }
        }
        Ok(())
    }
}

/// Digits as typed, with the grammar of a numeral.
pub struct Numbers {
    pub grammar: Option<Entry>,
}
impl Generator for Numbers {
    fn name(&self) -> &'static str {
        "number"
    }
    fn generate(
        &mut self,
        request: &ConversionRequest,
        analysis: &Analysis,
        lattice: &mut Lattice,
        cancel: &dyn Cancel,
    ) -> Result<(), V2Error> {
        let Some(grammar) = &self.grammar else {
            return Ok(());
        };
        let input = &analysis.input;
        let chars: Vec<char> = request.reading().chars().collect();
        for pos in 0..chars.len() {
            check(request, cancel)?;
            if !is_digit(chars[pos]) || !input.is_boundary(pos) {
                continue;
            }
            let mut end = pos + 1;
            while end < chars.len() && is_digit(chars[end]) {
                end += 1;
            }
            if !input.is_boundary(end) {
                continue;
            }
            Made {
                pos: Some(Pos {
                    left: grammar.left,
                    right: grammar.right,
                    label: None,
                }),
                kana: grammar.kana,
                ..Made::plain(
                    pos,
                    end,
                    chars[pos..end].iter().collect::<String>(),
                    Source::Number,
                    1.0,
                )
            }
            .add(self.name(), lattice)?;
        }
        Ok(())
    }
}

/// A run that may be a borrowed word, in katakana as a whole, whether or not
/// a dictionary has it: the analysis says which runs may be (a ー inside,
/// katakana typed, small kana of borrowed words). The cost is that of an
/// unknown word, so where v1 offers the same edge for unknown words the two
/// are one edge.
pub struct Loanword {
    pub offer: Offer,
}
impl Generator for Loanword {
    fn name(&self) -> &'static str {
        "loanword"
    }
    fn generate(
        &mut self,
        request: &ConversionRequest,
        analysis: &Analysis,
        lattice: &mut Lattice,
        cancel: &dyn Cancel,
    ) -> Result<(), V2Error> {
        for hypothesis in analysis.of_kind(InputKind::Loanword) {
            check(request, cancel)?;
            let span = hypothesis.span;
            let text = analysis.input.text(span);
            let starts = text.chars().next().is_some_and(is_hiragana);
            let plain = text.chars().all(|c| is_hiragana(c) || c == 'ー');
            if span.len() < 2 || span.len() > LONGEST_KEY || !starts || !plain {
                continue;
            }
            Made {
                offer: self.offer,
                ..Made::plain(
                    span.start(),
                    span.end(),
                    katakana(&text),
                    Source::Katakana,
                    unknown_cost(span.len()),
                )
            }
            .add(self.name(), lattice)?;
        }
        Ok(())
    }
}

/// Runs the generators in order over one input. The order is that in which
/// edges starting at one position are offered, which a search keeps for ties.
pub fn build(
    request: &ConversionRequest,
    analysis: &Analysis,
    generators: &mut [&mut dyn Generator],
    cancel: &dyn Cancel,
) -> Result<Lattice, V2Error> {
    let mut lattice = Lattice::new(analysis.input.clone());
    for generator in generators.iter_mut() {
        check(request, cancel)?;
        generator.generate(request, analysis, &mut lattice, cancel)?;
    }
    lattice.finish();
    Ok(lattice)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::v2::request::Fields;
    use std::collections::HashMap;

    /// A dictionary in a table.
    pub struct Table(pub HashMap<String, Vec<(&'static str, f64)>>);
    impl Table {
        pub fn of(words: &[(&str, &'static str, f64)]) -> Self {
            let mut table: HashMap<String, Vec<(&'static str, f64)>> = HashMap::new();
            for (reading, surface, cost) in words {
                table
                    .entry(reading.to_string())
                    .or_default()
                    .push((surface, *cost));
            }
            Self(table)
        }
    }
    impl Lexicon for Table {
        fn words(&mut self, reading: &str) -> Result<Entries, V2Error> {
            let words = self.0.get(reading).cloned().unwrap_or_default();
            let more = self
                .0
                .keys()
                .any(|k| k.len() > reading.len() && k.starts_with(reading));
            Ok(Entries {
                words: words
                    .into_iter()
                    .enumerate()
                    .map(|(i, (surface, lexical))| Entry {
                        surface: Arc::from(surface),
                        left: 1,
                        right: 1,
                        lexical,
                        prior: 0.0,
                        kana: 0.0,
                        word: i as u32 + 1,
                        source: if surface == "グーグル" {
                            Source::Name
                        } else {
                            Source::Dictionary
                        },
                    })
                    .collect(),
                more,
            })
        }
        fn number(&self) -> Option<Entry> {
            Some(Entry {
                surface: Arc::from("一"),
                left: 7,
                right: 7,
                lexical: 3.0,
                prior: 0.0,
                kana: 0.0,
                word: 99,
                source: Source::Dictionary,
            })
        }
    }
    pub fn lattice_of(reading: &str, table: &mut Table, loanwords: Offer) -> Lattice {
        let request = ConversionRequest::new(0, reading, 10, &Fields::default()).unwrap();
        let analysis = Analysis::of(&request);
        let grammar = table.number();
        let mut lexical = Lexical {
            lexicon: table,
            homophones: usize::MAX,
        };
        build(
            &request,
            &analysis,
            &mut [
                &mut lexical,
                &mut UnknownRuns,
                &mut AsTyped,
                &mut Verbatim,
                &mut Numbers { grammar },
                &mut Loanword { offer: loanwords },
            ],
            &|| false,
        )
        .unwrap()
    }
    fn sources(
        lattice: &Lattice,
        wanted: &str,
    ) -> Option<Vec<(String, &'static str, &'static str)>> {
        let path = lattice.spell(wanted, |e| e.offer == Offer::Always)?;
        Some(
            path.iter()
                .map(|id| {
                    let e = lattice.edge(*id).unwrap();
                    (e.surface.to_string(), e.source.name(), e.generator)
                })
                .collect(),
        )
    }
    fn words() -> Table {
        Table::of(&[
            ("かんじ", "漢字", 1.0),
            ("かんじ", "感じ", 1.5),
            ("かん", "漢", 1.0),
            ("じ", "字", 1.0),
            ("こうえん", "公園", 1.0),
            ("こうえん", "講演", 1.2),
            ("こうえん", "公演", 1.3),
            ("こーひー", "コーヒー", 2.0),
            ("ぐーぐる", "グーグル", 5.0),
            ("やまだ", "山田", 3.0),
            ("ねん", "年", 1.0),
            ("を", "を", 0.5),
            ("のむ", "飲む", 1.0),
            ("のん", "飲ん", 1.0),
            ("だ", "だ", 0.5),
            ("こんぴゅーた", "コンピュータ", 2.0),
        ])
    }
    /// A reading, the spelling wanted, and the edges of its cheapest path.
    type Case = (
        &'static str,
        &'static str,
        &'static [(&'static str, &'static str, &'static str)],
    );
    #[test]
    fn representative_inputs_get_the_right_spans_and_sources() {
        let mut table = words();
        let cases: [Case; 9] = [
            // An ordinary word and its homophones.
            ("かんじ", "感じ", &[("感じ", "dictionary", "lexical")]),
            ("こうえん", "講演", &[("講演", "dictionary", "lexical")]),
            // A compound of two words, and an inflected form, are paths.
            ("かんじ", "漢字", &[("漢字", "dictionary", "lexical")]),
            (
                "のんだ",
                "飲んだ",
                &[
                    ("飲ん", "dictionary", "lexical"),
                    ("だ", "dictionary", "lexical"),
                ],
            ),
            // A borrowed word the dictionary has, and a name.
            (
                "こーひー",
                "コーヒー",
                &[("コーヒー", "dictionary", "lexical")],
            ),
            ("ぐーぐる", "グーグル", &[("グーグル", "name", "lexical")]),
            // A borrowed word it has not: one katakana edge, not pieces.
            (
                "ぷろじぇくたー",
                "プロジェクター",
                &[("プロジェクター", "katakana", "loanword")],
            ),
            // Digits, then a word. The digits are also a numeral; see below.
            (
                "2025ねん",
                "2025年",
                &[
                    ("2025", "verbatim", "verbatim"),
                    ("年", "dictionary", "lexical"),
                ],
            ),
            // Letters as typed.
            ("abc.txt", "abc.txt", &[("abc.txt", "verbatim", "verbatim")]),
        ];
        for (reading, wanted, expected) in cases {
            let lattice = lattice_of(reading, &mut table, Offer::Always);
            let found = sources(&lattice, wanted).unwrap_or_else(|| panic!("{reading} {wanted}"));
            let expected: Vec<(String, &str, &str)> = expected
                .iter()
                .map(|(s, a, b)| (s.to_string(), *a, *b))
                .collect();
            assert_eq!(found, expected, "{reading}");
        }
        let lattice = lattice_of("2025ねん", &mut table, Offer::Always);
        let numeral = lattice
            .starting_at(0)
            .find(|e| e.source == Source::Number)
            .unwrap();
        assert_eq!(
            (numeral.span.len(), numeral.pos.as_ref().map(|p| p.left)),
            (4, Some(7))
        );
    }
    #[test]
    fn unknown_words_and_mistakes_have_a_way_through_as_typed() {
        let mut table = words();
        // A name the dictionary lacks: its kana as typed, character by character.
        let lattice = lattice_of("さとみ", &mut table, Offer::Always);
        let path = sources(&lattice, "さとみ").unwrap();
        assert!(path
            .iter()
            .all(|(_, s, g)| *s == "kana" && *g == "fallback"));
        assert!(sources(&lattice, "里美").is_none());
        // Romaji not yet kana stays as typed.
        let lattice = lattice_of("かんじk", &mut table, Offer::Always);
        assert_eq!(
            sources(&lattice, "漢字k").unwrap().last().unwrap(),
            &("k".to_string(), "verbatim", "fallback")
        );
        // A kana run as a word of its own is offered only for unknown words.
        let lattice = lattice_of("さとみ", &mut table, Offer::Always);
        let runs: Vec<&LatticeEdge> = lattice
            .edges()
            .filter(|e| e.generator == "unknown")
            .collect();
        assert_eq!(runs.len(), 4);
        assert!(runs.iter().all(|e| e.offer == Offer::Unknown));
        // A symbol stays itself; special candidates come by their own lane.
        let lattice = lattice_of("→", &mut table, Offer::Always);
        assert_eq!(lattice.len(), 1);
        assert!(lattice.edges().next().unwrap().fallback);
    }
    #[test]
    fn loanword_edges_may_be_kept_for_analysis_only() {
        let mut table = words();
        let lattice = lattice_of("ぷろじぇくたー", &mut table, Offer::Analysis);
        assert!(sources(&lattice, "プロジェクター").is_none());
        assert!(lattice.spell("プロジェクター", |_| true).is_some());
        // Where it is the same as v1's edge for unknown words, they are one.
        let stats = lattice.stats();
        assert!(stats.duplicates >= 1, "{stats:?}");
        let edge = lattice
            .edges()
            .find(|e| &*e.surface == "プロジェクター")
            .unwrap();
        assert_eq!((edge.generator, edge.offer), ("unknown", Offer::Unknown));
        let lattice = lattice_of("ぷろじぇくたー", &mut table, Offer::Always);
        let edge = lattice
            .edges()
            .find(|e| &*e.surface == "プロジェクター")
            .unwrap();
        assert_eq!(edge.offer, Offer::Always);
    }
    #[test]
    fn lattices_never_cut_inside_a_character_and_stay_bounded() {
        let mut table = words();
        let lattice = lattice_of("ㇷ\u{309A}かんじ", &mut table, Offer::Always);
        for edge in lattice.edges() {
            assert!(edge.span.start() != 1 && edge.span.end() != 1, "{edge:?}");
        }
        assert!(lattice.spell("ㇷ\u{309A}漢字", |_| true).is_some());
        assert_eq!(lattice.stats().bare_positions, 0);
        let long = "かんじ".repeat(85);
        let lattice = lattice_of(&long, &mut table, Offer::Always);
        assert!(
            lattice.len() < 10 * long.chars().count(),
            "{}",
            lattice.len()
        );
        // A lattice past its limit is a broken contract, not a larger lattice.
        let input = crate::v2::candidate::AnalyzedInput::new("かんじ");
        let mut small = Lattice::with_limit(input, 2);
        for (start, end) in [(0, 1), (1, 2)] {
            Made::plain(start, end, "x", Source::Kana, 1.0)
                .add("t", &mut small)
                .unwrap();
        }
        let third = Made::plain(2, 3, "x", Source::Kana, 1.0).add("t", &mut small);
        assert_eq!(third, Err(V2Error::Contract("lattice size")));
    }
    #[test]
    fn generators_stop_when_given_up() {
        let mut table = words();
        let request = ConversionRequest::new(0, "かんじ", 10, &Fields::default()).unwrap();
        let analysis = Analysis::of(&request);
        let mut lexical = Lexical {
            lexicon: &mut table,
            homophones: 1,
        };
        let given_up = build(&request, &analysis, &mut [&mut lexical], &|| true);
        assert_eq!(given_up.err(), Some(V2Error::Cancelled));
        let late: Fields = serde_json::from_str(r#"{"timeout":0}"#).unwrap();
        let request = ConversionRequest::new(0, "かんじ", 10, &late).unwrap();
        assert_eq!(
            build(&request, &analysis, &mut [&mut AsTyped], &|| false).err(),
            Some(V2Error::Timeout)
        );
        // At most `homophones` spellings of each reading.
        let request = ConversionRequest::new(0, "かんじ", 10, &Fields::default()).unwrap();
        let lattice = build(&request, &analysis, &mut [&mut lexical], &|| false).unwrap();
        assert_eq!(lattice.edges().filter(|e| e.span.len() == 3).count(), 1);
    }
}
