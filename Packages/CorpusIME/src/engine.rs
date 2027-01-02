//! The engine: what it holds, how it is opened, and what it keeps between searches.
use crate::{
    dictionary::{Database, Word, WordCache},
    explain,
    language_model::LanguageModel,
    lattice::{Features, Node, NumberGrammar},
    models::{MappedMatrix, WordModel},
    phrases,
    reference::{Adaptive, Exactness},
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

pub(crate) struct Engine {
    pub(crate) db: Database,
    pub(crate) matrix: MappedMatrix,
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) language: Option<LanguageModel>,
    pub(crate) words: Option<WordModel>,
    pub(crate) content: Option<WordModel>,
    pub(crate) content_lefts: HashSet<u16>,
    pub(crate) weights: Features,
    pub(crate) beam: usize,
    pub(crate) pool: usize,
    pub(crate) arena: Vec<Node>,
    pub(crate) number: Option<Word>,
    pub(crate) unknown_runs: bool,
    pub(crate) unknown_threshold: Option<f64>,
    pub(crate) base_weights: Features,
    pub(crate) short_weights: Option<Features>,
    pub(crate) short_length: usize,
    pub(crate) number_grammar: NumberGrammar,
    pub(crate) phrase_grammar: phrases::Grammar,
    /// Words considered for one reading, commonest first.
    pub(crate) homophones: usize,
    /// Most steps of a search that are kept at once.
    pub(crate) nodes: usize,
    /// The request being answered, 0 for none, and the latest one given up.
    /// Requests are numbered upwards, so giving one up includes earlier ones.
    pub(crate) request: u64,
    pub(crate) given_up: Arc<AtomicU64>,
    /// For a diagnosis only: what the search is held to, what it found that
    /// way, when it must give up, and how the last search was done.
    pub(crate) diagnosis: explain::Diagnosis,
    /// Whether the candidates carry the words of their paths.
    pub(crate) paths: bool,
    /// How exactly the search is done, and how its pool narrows; see `reference`.
    pub(crate) exactness: Exactness,
    pub(crate) adaptive: Adaptive,
    /// The most steps a search held at once since this was last set to 0,
    /// to measure the room searches take.
    pub(crate) peak_nodes: usize,
}
/// What a search answers when its request was given up. Not a failure.
pub(crate) const CANCELLED: &str = "Cancelled";
/// What it answers when it would need more than `nodes`.
pub(crate) const TOO_LARGE: &str = "Search resource limit";
/// Room for the steps of ordinary text, kept from one search to the next.
pub(crate) const KEPT_NODES: usize = 1 << 18;
impl Engine {
    pub(crate) fn open(
        path: &Path,
        weights: Features,
        beam: usize,
        pool: usize,
    ) -> Result<Self, String> {
        if !(32..=8192).contains(&beam)
            || !(100..=8192).contains(&pool)
            || weights.iter().any(|v| !v.is_finite() || v.abs() > 100.0)
        {
            return Err("Invalid configuration".into());
        }
        let manifest: serde_json::Value = serde_json::from_slice(
            &fs::read(path.join("manifest.json")).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        if manifest["external_engine_assets_used"] != false {
            return Err("Independent corpus data manifest required".into());
        }
        let matrix = MappedMatrix::open(&path.join("matrix.bin"))?;
        let width = matrix.u16(0) as usize;
        let height = matrix.u16(2) as usize;
        if width == 0
            || height == 0
            || width > 40000
            || height > 40000
            || matrix.length() != 4 + 2 * width * height
        {
            return Err("Invalid matrix".into());
        }
        let mut db = Database::open(&path.join("lexicon.sqlite3"))?;
        db.enable_names()?;
        // Obtain a number's grammar state from the selected UniDic data. No
        // external conversion-engine context IDs or evaluation-specific words are used.
        let mut number = db
            .words("いち")?
            .words
            .iter()
            .filter(|w| w.surface.as_ref() == "一")
            .min_by(|a, b| a.lexical.total_cmp(&b.lexical))
            .cloned();
        let content_lefts = if path.join("content-lefts.json").exists() {
            serde_json::from_slice(
                &fs::read(path.join("content-lefts.json")).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?
        } else {
            HashSet::new()
        };
        db.content = content_lefts.clone();
        db.cache.clear();
        let number_grammar = if path.join("number-grammar.json").exists() {
            serde_json::from_slice(
                &fs::read(path.join("number-grammar.json")).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?
        } else {
            NumberGrammar::default()
        };
        if !number_grammar.numbers.is_empty() {
            number = db
                .words("いち")?
                .words
                .iter()
                .filter(|w| w.surface.as_ref() == "一" && number_grammar.numbers.contains(&w.left))
                .min_by(|a, b| a.lexical.total_cmp(&b.lexical))
                .cloned();
        }
        if number
            .as_ref()
            .is_some_and(|w| w.left as usize >= height || w.right as usize >= width)
        {
            return Err("Invalid numeral grammar state".into());
        }
        let phrase_grammar = phrases::Grammar {
            content: content_lefts.clone(),
            prefixes: db.prefixes()?,
            numbers: number_grammar.numbers.iter().copied().collect(),
            counters: number_grammar.counters.iter().copied().collect(),
        };
        Ok(Self {
            db,
            matrix,
            width,
            height,
            language: None,
            words: None,
            content: None,
            content_lefts,
            weights,
            beam,
            pool,
            arena: Vec::new(),
            number,
            unknown_runs: false,
            unknown_threshold: None,
            base_weights: weights,
            short_weights: None,
            short_length: 8,
            number_grammar,
            phrase_grammar,
            homophones: usize::MAX,
            nodes: 1_000_000,
            request: 0,
            given_up: Arc::new(AtomicU64::new(0)),
            diagnosis: explain::Diagnosis::default(),
            paths: false,
            exactness: Exactness::Beam,
            adaptive: Adaptive::default(),
            peak_nodes: 0,
        })
    }
    /// Does `work`, and with `hidden` input (protected or private) leaves nothing
    /// of it: the words are looked up into caches of its own, which go with it.
    /// The shared ones are neither read nor changed, not even in their order.
    pub(crate) fn apart<T>(&mut self, hidden: bool, work: impl FnOnce(&mut Self) -> T) -> T {
        if !hidden {
            return work(self);
        }
        let own = WordCache::new(self.db.cache.limit);
        let cache = std::mem::replace(&mut self.db.cache, own);
        let scaled = std::mem::take(&mut self.db.scaled);
        let scale = self.db.local_scale;
        let done = work(self);
        self.db.cache = cache;
        self.db.scaled = scaled;
        self.db.local_scale = scale;
        done
    }
    /// Nothing is left of the words that were looked up until now.
    pub(crate) fn forget(&mut self) {
        self.db.cache.clear();
        self.db.scaled = HashMap::new();
        self.db.local_scale = 1.0;
    }
    pub(crate) fn cancelled(&self) -> bool {
        (self.request != 0 && self.given_up.load(Ordering::Relaxed) >= self.request)
            || self.diagnosis.overdue()
    }
}
