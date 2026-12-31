//! The input as v2 sees it, and what it makes of it: lattice edges, paths
//! through them, and candidates. Nothing here knows of the engine.
//!
//! Spans count Unicode scalar values of the normalized reading, half open, as
//! phrases already do across the protocol. A span starts and ends only on a
//! boundary: never before a combining mark, a variation selector, an emoji
//! modifier or a joiner, and never after a joiner.
use super::{request::ConversionRequest, V2Error};
use std::sync::Arc;
use unicode_normalization::char::is_combining_mark;

/// Characters that belong to the one before them.
fn joins_previous(c: char) -> bool {
    is_combining_mark(c)
        || matches!(c, '\u{200D}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
        || ('\u{1F3FB}'..='\u{1F3FF}').contains(&c)
}

/// What `InputAnalyzer` makes of a request: the reading and where it may be cut.
#[derive(Clone, Debug, PartialEq)]
pub struct AnalyzedInput {
    chars: Vec<char>,
    /// One more than `chars`: whether a span may start or end there.
    boundaries: Vec<bool>,
}
impl AnalyzedInput {
    pub fn new(reading: &str) -> Self {
        let chars: Vec<char> = reading.chars().collect();
        let boundaries = (0..=chars.len())
            .map(|i| {
                i == 0
                    || i == chars.len()
                    || (!joins_previous(chars[i]) && chars[i - 1] != '\u{200D}')
            })
            .collect();
        Self { chars, boundaries }
    }
    pub fn of(request: &ConversionRequest) -> Self {
        Self::new(request.reading())
    }
    pub fn len(&self) -> usize {
        self.chars.len()
    }
    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }
    pub fn is_boundary(&self, at: usize) -> bool {
        self.boundaries.get(at).copied().unwrap_or(false)
    }
    pub fn whole(&self) -> Span {
        Span {
            start: 0,
            end: self.len(),
        }
    }
    pub fn span(&self, start: usize, end: usize) -> Result<Span, V2Error> {
        if start >= end || !self.is_boundary(start) || !self.is_boundary(end) {
            return Err(V2Error::Contract("span"));
        }
        Ok(Span { start, end })
    }
    pub fn text(&self, span: Span) -> String {
        self.chars[span.start..span.end].iter().collect()
    }
}

/// Part of the input, made only by `AnalyzedInput::span`, so on its boundaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Span {
    start: usize,
    end: usize,
}
impl Span {
    pub fn start(&self) -> usize {
        self.start
    }
    pub fn end(&self) -> usize {
        self.end
    }
    pub fn len(&self) -> usize {
        self.end - self.start
    }
    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }
}

/// Where an edge or a candidate comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    /// A word of the system dictionary.
    Dictionary,
    /// A product, service or company name of `Data/names.tsv`, given the
    /// grammar of a proper noun and looked up with the dictionary.
    Name,
    /// A word of the user's dictionary.
    User,
    /// A word learned from what was chosen.
    Learned,
    /// The reading as typed, in hiragana: not a word of any dictionary.
    Kana,
    /// The reading in katakana, as a borrowed or otherwise unknown word.
    Katakana,
    /// Letters, digits and symbols as typed, kept as they are.
    Verbatim,
    /// A number, with the grammar of a numeral.
    Number,
    /// Another reading than the one typed, as for a typing mistake.
    Correction,
    /// Symbols, emoji, names and other candidates made for the whole input,
    /// not through the lattice. They have no path.
    Special,
    /// v1's search, whose edges v2 does not see yet.
    V1Search,
}
impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Self::Dictionary => "dictionary",
            Self::Name => "name",
            Self::User => "user",
            Self::Learned => "learned",
            Self::Kana => "kana",
            Self::Katakana => "katakana",
            Self::Verbatim => "verbatim",
            Self::Number => "number",
            Self::Correction => "correction",
            Self::Special => "special",
            Self::V1Search => "v1",
        }
    }
    /// Whether the edge is a word of some dictionary, with its grammar.
    pub fn is_word(self) -> bool {
        matches!(
            self,
            Self::Dictionary | Self::Name | Self::User | Self::Learned | Self::Number
        )
    }
}

/// Grammar of a word: the context ids of the dictionary, and a label if known.
#[derive(Clone, Debug, PartialEq)]
pub struct Pos {
    pub left: u16,
    pub right: u16,
    pub label: Option<String>,
}

/// Named numbers a stage computed, to be weighed or learned from later.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LocalFeatures(pub Vec<(&'static str, f64)>);
impl LocalFeatures {
    pub fn get(&self, name: &str) -> Option<f64> {
        self.0.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
    }
}

/// The costs of an edge besides its lexical cost, by name as in
/// `LocalFeatures`. Held inline: a lattice has many edges, and each has these.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EdgeFeatures {
    /// The cost of this spelling among the spellings of the word.
    pub prior: f64,
    /// The extra cost of kana where kanji is usual.
    pub kana: f64,
}
impl EdgeFeatures {
    pub fn get(&self, name: &str) -> Option<f64> {
        match name {
            "prior" => Some(self.prior),
            "kana" => Some(self.kana),
            _ => None,
        }
    }
    fn values(&self) -> [f64; 2] {
        [self.prior, self.kana]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EdgeId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PathId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CandidateId(pub u32);

/// When the search may take an edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Offer {
    /// Always.
    Always,
    /// Only when the search asks for unknown words, as v1 does for a reading
    /// that the dictionary does not have and that costs too much otherwise.
    Unknown,
    /// Never: the edge is there to be measured and analysed only.
    Analysis,
}

/// One word over part of the input, with where it comes from.
#[derive(Clone, Debug, PartialEq)]
pub struct LatticeEdge {
    pub id: EdgeId,
    pub span: Span,
    /// Shared with the dictionary's own words, so that an edge copies none.
    pub surface: Arc<str>,
    /// The reading it was found by, if not that of its span.
    pub corrected: Option<Box<str>>,
    pub source: Source,
    /// The generator that made it.
    pub generator: &'static str,
    /// The id of the word in its dictionary, if it is one.
    pub word: Option<u32>,
    pub pos: Option<Pos>,
    /// Its place among the spellings of its reading, commonest first; 0 for
    /// edges that are not dictionary words.
    pub rank: usize,
    /// The input kept as typed, there so that every input has a way through.
    pub fallback: bool,
    pub offer: Offer,
    /// The lexical cost of the word, lower being commoner.
    pub cost: f64,
    pub features: EdgeFeatures,
}

/// The size of the lattice, to be compared between inputs and engines.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LatticeStats {
    pub edges: usize,
    /// Exact duplicates that were not added again.
    pub duplicates: usize,
    pub by_source: std::collections::BTreeMap<&'static str, usize>,
    pub by_generator: std::collections::BTreeMap<&'static str, usize>,
    /// Positions where no edge starts: nothing reaches past them but fallbacks.
    pub bare_positions: usize,
}

/// Edges in blocks of one size, in the order they were added. One vector
/// that doubled as it grew would leave blocks of every size behind it, which
/// the allocator keeps, larger with each long input; blocks of one size are
/// taken again by the next lattice.
#[derive(Clone, Debug, Default)]
struct EdgeStore {
    blocks: Vec<Vec<LatticeEdge>>,
    len: usize,
}
/// Edges in a block: about 80 KB.
const BLOCK: usize = 512;
impl EdgeStore {
    fn push(&mut self, edge: LatticeEdge) {
        if self.len.is_multiple_of(BLOCK) {
            self.blocks.push(Vec::with_capacity(BLOCK));
        }
        self.blocks[self.len / BLOCK].push(edge);
        self.len += 1;
    }
    fn get(&self, index: usize) -> Option<&LatticeEdge> {
        self.blocks.get(index / BLOCK)?.get(index % BLOCK)
    }
    fn get_mut(&mut self, index: usize) -> Option<&mut LatticeEdge> {
        self.blocks.get_mut(index / BLOCK)?.get_mut(index % BLOCK)
    }
    fn iter(&self) -> impl ExactSizeIterator<Item = &LatticeEdge> + Clone + '_ {
        Counted {
            inner: self.blocks.iter().flatten(),
            left: self.len,
        }
    }
}
impl std::ops::Index<usize> for EdgeStore {
    type Output = LatticeEdge;
    fn index(&self, index: usize) -> &LatticeEdge {
        &self.blocks[index / BLOCK][index % BLOCK]
    }
}
/// An iterator that knows how many it has left.
#[derive(Clone)]
struct Counted<I> {
    inner: I,
    left: usize,
}
impl<'a, I: Iterator<Item = &'a LatticeEdge>> Iterator for Counted<I> {
    type Item = &'a LatticeEdge;
    fn next(&mut self) -> Option<Self::Item> {
        let next = self.inner.next()?;
        self.left -= 1;
        Some(next)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}
impl<'a, I: Iterator<Item = &'a LatticeEdge>> ExactSizeIterator for Counted<I> {}

/// The edges of one input, by where they start.
#[derive(Clone, Debug)]
pub struct Lattice {
    input: AnalyzedInput,
    edges: EdgeStore,
    starting: Vec<Vec<u32>>,
    /// What finds duplicates while edges are added; `None` once `finish`ed.
    seen: Option<std::collections::HashMap<EdgeKey, u32>>,
    duplicates: usize,
    limit: usize,
}
/// What makes two edges the same: all but their ids, offers and generators.
/// The surface is the edge's own, shared: a key copies no text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct EdgeKey {
    start: u32,
    end: u32,
    surface: Arc<str>,
    source: Source,
    word: Option<u32>,
    grammar: Option<(u16, u16)>,
    costs: [u64; 3],
}
/// The cheapest way to a state of the oracle: cost, start, spelled before, edge.
type Step = (f64, usize, usize, u32);
/// The most edges one lattice may hold. More is a contract broken, and v1
/// answers instead.
pub const MOST_EDGES: usize = 1 << 20;
impl Lattice {
    pub fn new(input: AnalyzedInput) -> Self {
        Self::with_limit(input, MOST_EDGES)
    }
    pub fn with_limit(input: AnalyzedInput, limit: usize) -> Self {
        let starting = vec![Vec::new(); input.len() + 1];
        Self {
            input,
            edges: EdgeStore::default(),
            starting,
            seen: Some(Default::default()),
            duplicates: 0,
            limit,
        }
    }
    pub fn input(&self) -> &AnalyzedInput {
        &self.input
    }
    /// Adds an edge and returns its id. Special candidates are not edges. An
    /// edge the lattice has already is not added again: the one there is
    /// offered as often as either, and its id is returned.
    pub fn add(&mut self, mut edge: LatticeEdge) -> Result<EdgeId, V2Error> {
        let Some(seen) = &mut self.seen else {
            return Err(V2Error::Contract("lattice finished"));
        };
        let span = self.input.span(edge.span.start, edge.span.end)?;
        if edge.surface.is_empty() || !edge.cost.is_finite() || edge.source == Source::Special {
            return Err(V2Error::Contract("edge"));
        }
        if edge.corrected.is_some() != (edge.source == Source::Correction) {
            return Err(V2Error::Contract("corrected reading"));
        }
        let [prior, kana] = edge.features.values();
        if !prior.is_finite() || !kana.is_finite() {
            return Err(V2Error::Contract("edge"));
        }
        let key = EdgeKey {
            start: span.start as u32,
            end: span.end as u32,
            surface: Arc::clone(&edge.surface),
            source: edge.source,
            word: edge.word,
            grammar: edge.pos.as_ref().map(|p| (p.left, p.right)),
            costs: [edge.cost, prior, kana].map(f64::to_bits),
        };
        if let Some(&found) = seen.get(&key) {
            self.duplicates += 1;
            let kept = self
                .edges
                .get_mut(found as usize)
                .ok_or(V2Error::Contract("edge"))?;
            let rank = |offer| match offer {
                Offer::Always => 0,
                Offer::Unknown => 1,
                Offer::Analysis => 2,
            };
            // The generator that has it offered more often is the one it is from.
            if rank(edge.offer) < rank(kept.offer) {
                kept.offer = edge.offer;
                kept.generator = edge.generator;
            }
            kept.fallback &= edge.fallback;
            return Ok(kept.id);
        }
        if self.edges.len >= self.limit {
            return Err(V2Error::Contract("lattice size"));
        }
        let index = self.edges.len as u32;
        let id = EdgeId(index);
        edge.id = id;
        seen.insert(key, index);
        self.starting[span.start].push(index);
        self.edges.push(edge);
        Ok(id)
    }
    /// No more edges: lets go of what found duplicates, about as large as the
    /// edges themselves. `add` refuses edges after it.
    pub fn finish(&mut self) {
        self.seen = None;
    }
    pub fn edge(&self, id: EdgeId) -> Option<&LatticeEdge> {
        self.edges.get(id.0 as usize)
    }
    /// Every edge, in the order of their ids.
    pub fn edges(&self) -> impl ExactSizeIterator<Item = &LatticeEdge> + Clone + '_ {
        self.edges.iter()
    }
    pub fn starting_at(&self, at: usize) -> impl Iterator<Item = &LatticeEdge> {
        let found = self.starting.get(at).map(|v| v.as_slice()).unwrap_or(&[]);
        found.iter().map(|&i| &self.edges[i as usize])
    }
    pub fn len(&self) -> usize {
        self.edges.len
    }
    pub fn is_empty(&self) -> bool {
        self.edges.len == 0
    }
    pub fn stats(&self) -> LatticeStats {
        let mut stats = LatticeStats {
            edges: self.edges.len,
            duplicates: self.duplicates,
            ..Default::default()
        };
        for edge in self.edges.iter() {
            *stats.by_source.entry(edge.source.name()).or_default() += 1;
            *stats.by_generator.entry(edge.generator).or_default() += 1;
        }
        stats.bare_positions = (0..self.input.len())
            .filter(|&at| self.input.is_boundary(at) && self.starting[at].is_empty())
            .count();
        stats
    }
    /// The oracle: the cheapest way through the edges that `offered` keeps
    /// that spells `wanted` (NFC, as written), if there is one. Cheapest by
    /// lexical cost alone, to say only whether the lattice can make it.
    pub fn spell(
        &self,
        wanted: &str,
        offered: impl Fn(&LatticeEdge) -> bool,
    ) -> Option<Vec<EdgeId>> {
        use unicode_normalization::UnicodeNormalization;
        let wanted: Vec<char> = wanted.nfc().collect();
        let (n, m) = (self.input.len(), wanted.len());
        if n == 0 || m == 0 {
            return None;
        }
        // best[pos][done]: reading `pos` characters as `done` of the spelling.
        let mut best: Vec<Vec<Option<Step>>> = vec![vec![None; m + 1]; n + 1];
        best[0][0] = Some((0.0, 0, 0, u32::MAX));
        for pos in 0..n {
            for done in 0..m {
                let Some((cost, ..)) = best[pos][done] else {
                    continue;
                };
                for &index in &self.starting[pos] {
                    let edge = &self.edges[index as usize];
                    if !offered(edge) {
                        continue;
                    }
                    let text: Vec<char> = edge.surface.nfc().collect();
                    if !wanted[done..].starts_with(&text) {
                        continue;
                    }
                    let (end, next) = (edge.span.end, done + text.len());
                    let total = cost + edge.cost;
                    if best[end][next].is_none_or(|(c, ..)| total < c) {
                        best[end][next] = Some((total, pos, done, index));
                    }
                }
            }
        }
        let (mut pos, mut done) = (n, m);
        best[pos][done]?;
        let mut path = Vec::new();
        while pos > 0 {
            let (_, start, before, index) = best[pos][done]?;
            path.push(self.edges[index as usize].id);
            (pos, done) = (start, before);
        }
        path.reverse();
        Some(path)
    }
}

/// Edges one after another, with nothing left out between them.
#[derive(Clone, Debug, PartialEq)]
pub struct CandidatePath {
    pub id: PathId,
    pub span: Span,
    pub edges: Vec<EdgeId>,
    pub cost: f64,
    pub features: LocalFeatures,
}
impl CandidatePath {
    pub fn new(id: PathId, edges: Vec<EdgeId>, lattice: &Lattice) -> Result<Self, V2Error> {
        let mut found = Vec::new();
        for edge in &edges {
            found.push(lattice.edge(*edge).ok_or(V2Error::Contract("path"))?);
        }
        let (first, last) = match (found.first(), found.last()) {
            (Some(f), Some(l)) => (f, l),
            _ => return Err(V2Error::Contract("path")),
        };
        if found.windows(2).any(|w| w[0].span.end != w[1].span.start) {
            return Err(V2Error::Contract("path"));
        }
        Ok(Self {
            id,
            span: lattice.input.span(first.span.start, last.span.end)?,
            cost: found.iter().map(|e| e.cost).sum(),
            edges,
            features: LocalFeatures::default(),
        })
    }
    pub fn surface(&self, lattice: &Lattice) -> String {
        let edges = self.edges.iter().filter_map(|e| lattice.edge(*e));
        edges.map(|e| &*e.surface).collect()
    }
}

/// A phrase (文節) of a candidate.
#[derive(Clone, Debug, PartialEq)]
pub struct Phrase {
    pub span: Span,
    pub surface: String,
}

/// A morpheme of a candidate, with its grammar where known.
#[derive(Clone, Debug, PartialEq)]
pub struct Morpheme {
    pub span: Span,
    pub surface: String,
    pub pos: Option<Pos>,
}

/// Lower is better for both scores, as for v1's costs. `None` is not judged.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scores {
    pub decoder: Option<f64>,
    /// How doubtful the candidate is as Japanese, 0 to 1.
    pub validity: Option<f64>,
    pub rank: Option<f64>,
}

/// What may be offered for a span of the input.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub id: CandidateId,
    pub span: Span,
    pub surface: String,
    /// The reading of its span, as typed and normalized.
    pub reading: String,
    /// The reading it was made from, when a correction changed it.
    pub corrected: Option<String>,
    pub source: Source,
    /// The path it was decoded from. Special candidates have none.
    pub path: Option<PathId>,
    pub morphemes: Vec<Morpheme>,
    /// Empty, or phrases that cover the span exactly and spell the surface.
    pub phrases: Vec<Phrase>,
    pub features: LocalFeatures,
    pub scores: Scores,
}
impl Candidate {
    /// One with only what every candidate has.
    pub fn new(
        id: CandidateId,
        input: &AnalyzedInput,
        span: Span,
        surface: &str,
        source: Source,
    ) -> Result<Self, V2Error> {
        let span = input.span(span.start, span.end)?;
        if surface.is_empty() {
            return Err(V2Error::Contract("surface"));
        }
        if source == Source::Special && span != input.whole() {
            return Err(V2Error::Contract("special candidate"));
        }
        Ok(Self {
            id,
            span,
            surface: surface.to_string(),
            reading: input.text(span),
            corrected: None,
            source,
            path: None,
            morphemes: Vec::new(),
            phrases: Vec::new(),
            features: LocalFeatures::default(),
            scores: Scores::default(),
        })
    }
    /// Sets the phrases if they cover the span and spell the surface.
    pub fn with_phrases(
        mut self,
        input: &AnalyzedInput,
        phrases: &[(usize, String)],
    ) -> Result<Self, V2Error> {
        let mut start = self.span.start;
        let mut found = Vec::new();
        for (count, surface) in phrases {
            let span = input.span(start, start + count)?;
            if surface.is_empty() {
                return Err(V2Error::Contract("phrase"));
            }
            found.push(Phrase {
                span,
                surface: surface.clone(),
            });
            start = span.end;
        }
        let spelled: String = found.iter().map(|p| p.surface.as_str()).collect();
        if start != self.span.end || spelled != self.surface {
            return Err(V2Error::Contract("phrases"));
        }
        self.phrases = found;
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(input: &AnalyzedInput, start: usize, end: usize, surface: &str) -> LatticeEdge {
        LatticeEdge {
            id: EdgeId(0),
            span: input.span(start, end).unwrap(),
            surface: surface.into(),
            corrected: None,
            source: Source::Dictionary,
            generator: "test",
            word: None,
            pos: None,
            rank: 0,
            fallback: false,
            offer: Offer::Always,
            cost: 1.0,
            features: EdgeFeatures::default(),
        }
    }
    #[test]
    fn spans_keep_marks_with_their_characters() {
        // ㇷ゚ has no single code point, so its mark stays after NFC.
        let input = AnalyzedInput::new("ㇷ\u{309A}あ");
        assert_eq!(input.len(), 3);
        assert!(input.is_boundary(0) && !input.is_boundary(1) && input.is_boundary(2));
        assert!(input.span(0, 1).is_err());
        assert!(input.span(1, 3).is_err());
        assert_eq!(input.text(input.span(0, 2).unwrap()), "ㇷ\u{309A}");
        for (text, inside) in [
            ("a\u{200D}b", [1, 2]),
            ("\u{2764}\u{FE0F}x", [1, 1]),
            ("\u{1F44D}\u{1F3FD}x", [1, 1]),
        ] {
            let input = AnalyzedInput::new(text);
            for at in inside {
                assert!(!input.is_boundary(at), "{text} {at}");
            }
        }
    }
    #[test]
    fn spans_are_inside_the_input_and_not_empty() {
        let input = AnalyzedInput::new("あめ");
        assert!(input.span(0, 0).is_err());
        assert!(input.span(1, 0).is_err());
        assert!(input.span(0, 3).is_err());
        assert!(!input.is_boundary(3));
        assert_eq!(input.whole(), input.span(0, 2).unwrap());
        assert_eq!(input.whole().len(), 2);
        assert!(AnalyzedInput::new("").is_empty());
    }
    #[test]
    fn edges_and_paths_follow_their_rules() {
        let input = AnalyzedInput::new("あめふる");
        let mut lattice = Lattice::new(input.clone());
        let a = lattice.add(edge(&input, 0, 2, "雨")).unwrap();
        let b = lattice.add(edge(&input, 2, 4, "降る")).unwrap();
        let c = lattice.add(edge(&input, 3, 4, "る")).unwrap();
        assert_eq!(lattice.starting_at(2).count(), 1);
        assert_eq!(lattice.starting_at(9).count(), 0);
        let path = CandidatePath::new(PathId(0), vec![a, b], &lattice).unwrap();
        assert_eq!(path.surface(&lattice), "雨降る");
        assert_eq!(path.span, input.whole());
        assert_eq!(path.cost, 2.0);
        assert!(CandidatePath::new(PathId(1), vec![a, c], &lattice).is_err());
        assert!(CandidatePath::new(PathId(1), vec![], &lattice).is_err());
        assert!(CandidatePath::new(PathId(1), vec![EdgeId(9)], &lattice).is_err());
        let mut special = edge(&input, 0, 4, "☔");
        special.source = Source::Special;
        assert!(lattice.add(special).is_err());
        let mut corrected = edge(&input, 0, 2, "飴");
        corrected.source = Source::Correction;
        assert!(lattice.add(corrected.clone()).is_err());
        corrected.corrected = Some("あめ".into());
        assert!(lattice.add(corrected).is_ok());
        let mut empty = edge(&input, 0, 2, "雨");
        empty.surface = "".into();
        assert!(lattice.add(empty).is_err());
        let (count, ids) = (
            lattice.len(),
            lattice.edges().map(|e| e.id).collect::<Vec<_>>(),
        );
        lattice.finish();
        assert_eq!(
            lattice.add(edge(&input, 0, 1, "あ")),
            Err(V2Error::Contract("lattice finished"))
        );
        assert_eq!(lattice.len(), count);
        assert_eq!(lattice.edges().map(|e| e.id).collect::<Vec<_>>(), ids);
    }
    #[test]
    fn candidates_cover_their_spans() {
        let input = AnalyzedInput::new("あめふる");
        let whole = input.whole();
        let c = Candidate::new(CandidateId(0), &input, whole, "雨降る", Source::V1Search)
            .unwrap()
            .with_phrases(&input, &[(2, "雨".into()), (2, "降る".into())])
            .unwrap();
        assert_eq!(c.reading, "あめふる");
        assert_eq!(c.phrases[1].span, input.span(2, 4).unwrap());
        let plain = || Candidate::new(CandidateId(0), &input, whole, "雨降る", Source::V1Search);
        for phrases in [
            vec![(2, "雨".to_string())],
            vec![(2, "雨".into()), (2, "振る".into())],
            vec![(2, "雨".into()), (3, "降る".into())],
            vec![(0, "".into()), (4, "雨降る".into())],
        ] {
            assert!(plain().unwrap().with_phrases(&input, &phrases).is_err());
        }
        let part = input.span(0, 2).unwrap();
        assert!(Candidate::new(CandidateId(1), &input, part, "☔", Source::Special).is_err());
        assert!(Candidate::new(CandidateId(1), &input, whole, "☔", Source::Special).is_ok());
        assert!(Candidate::new(CandidateId(1), &input, whole, "", Source::V1Search).is_err());
        let c = Candidate::new(CandidateId(2), &input, part, "雨", Source::Dictionary).unwrap();
        assert_eq!(c.reading, "あめ");
        assert_eq!(c.features.get("lexical"), None);
    }
}
