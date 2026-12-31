//! Running the reranker's character model in this process, without Python.
//!
//! `CharacterModel` reads a model directory made by `Python/train.py`, checks it
//! against its manifest, and scores texts exactly as `Python/scorer.py` does,
//! within the tolerance stated in `docs/rust-inference.md`. `RustBackend` offers
//! it to v2 as an `InferenceBackend`. Nothing here is on by default: the Python
//! worker stays the runtime, and this is chosen explicitly.
//!
//! Only the model directory is read. Texts are scored in memory and forgotten;
//! nothing is written, logged with its input, or sent anywhere.
pub mod artifact;
pub mod cli;
pub mod kernel;
pub mod memory;
pub mod sha256;
pub mod transformer;
pub mod trie;
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
pub mod vector;

use crate::v2::{
    stages::{Cancel, InferenceBackend},
    V2Error,
};
use kernel::Kernel;
use memory::Memory;
use std::{
    collections::HashMap,
    fmt,
    path::Path,
    time::{Duration, Instant},
};
use transformer::{Chunk, Reuse, Transformer};

/// What loading or scoring may use. Checked before the work, not after.
#[derive(Clone, Debug)]
pub struct Budget {
    /// Largest weights file read.
    pub max_file_bytes: u64,
    /// Most parameters a model may have.
    pub max_parameters: usize,
    /// Working memory of one call to `score`, across all its threads.
    pub max_scratch_bytes: usize,
    /// What `score_typing` may hold until the next request; zero holds nothing.
    pub max_memory_bytes: usize,
    /// Threads that score; at least one.
    pub threads: usize,
    /// Rows computed between two checks for cancellation and time.
    pub rows_per_pass: usize,
    /// Longest one call to `score` may take.
    pub timeout: Option<Duration>,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            max_file_bytes: 64 << 20,
            max_parameters: 16 << 20,
            max_scratch_bytes: 64 << 20,
            max_memory_bytes: 4 << 20,
            threads: std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1)
                .min(8),
            rows_per_pass: 1024,
            timeout: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InferenceError {
    /// A file could not be read. Its name, not its path.
    Missing(String),
    /// The manifest is malformed, or does not allow this model to be used.
    Manifest(&'static str),
    /// A file is not the one the manifest records.
    Mismatch(&'static str),
    /// A file is malformed though it matched its hash.
    Corrupt(String),
    /// A well-formed model this backend cannot run faithfully.
    Unsupported(String),
    /// More than the budget allows.
    Budget(String),
    Cancelled,
    Timeout,
}

impl fmt::Display for InferenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(name) => write!(f, "Model file missing or unreadable: {name}"),
            Self::Manifest(what) => write!(f, "Model manifest: {what}"),
            Self::Mismatch(name) => write!(f, "Model mismatch: {name}"),
            Self::Corrupt(what) => write!(f, "Model corrupt: {what}"),
            Self::Unsupported(what) => write!(f, "Model unsupported: {what}"),
            Self::Budget(what) => write!(f, "Over budget: {what}"),
            Self::Cancelled => write!(f, "Cancelled"),
            Self::Timeout => write!(f, "Timed out"),
        }
    }
}

impl From<InferenceError> for V2Error {
    fn from(error: InferenceError) -> Self {
        match error {
            InferenceError::Cancelled => V2Error::Cancelled,
            InferenceError::Timeout => V2Error::Timeout,
            other => V2Error::Stage(other.to_string()),
        }
    }
}

/// A loaded, verified character model.
pub struct CharacterModel {
    transformer: Transformer,
    ids: HashMap<char, u32>,
    kernel: Kernel,
    budget: Budget,
    manifest_sha256: String,
    last_scratch_bytes: usize,
    last_rows: usize,
    memory: Memory,
}

impl CharacterModel {
    pub fn load(directory: &Path, kernel: Kernel, budget: Budget) -> Result<Self, InferenceError> {
        if budget.threads == 0 || budget.rows_per_pass < transformer::CHUNK + 1 {
            return Err(InferenceError::Budget(
                "threads or rows per pass too small".into(),
            ));
        }
        let mut artifacts = artifact::load(directory, &budget)?;
        let manifest_sha256 = std::mem::take(&mut artifacts.manifest_sha256);
        let ids = std::mem::take(&mut artifacts.ids);
        let transformer = Transformer::new(artifacts, kernel);
        let model = Self {
            transformer,
            ids,
            kernel,
            budget,
            manifest_sha256,
            last_scratch_bytes: 0,
            last_rows: 0,
            memory: Memory::default(),
        };
        // The largest single chunk must fit, or no text of that length could
        // ever be scored.
        if model
            .transformer
            .scratch_bytes(transformer::CHUNK + 1, kernel)
            > model.budget.max_scratch_bytes
        {
            return Err(InferenceError::Budget(
                "working memory too small for one chunk".into(),
            ));
        }
        Ok(model)
    }

    pub fn manifest_sha256(&self) -> &str {
        &self.manifest_sha256
    }
    pub fn kernel(&self) -> Kernel {
        self.kernel
    }
    pub fn weight_bytes(&self) -> usize {
        self.transformer.weight_bytes()
    }
    /// Working memory the last call to `score` held at most.
    pub fn last_scratch_bytes(&self) -> usize {
        self.last_scratch_bytes
    }
    /// Rows the last call to `score` computed: distinct beginnings of texts.
    pub fn last_rows(&self) -> usize {
        self.last_rows
    }

    /// Bytes held of the last request to `score_typing`.
    pub fn memory_bytes(&self) -> usize {
        self.memory.rows() * self.transformer.state_bytes()
    }

    /// As `score`, with the same costs, using what the last such call computed
    /// for the same beginnings, and holding what this one did. Never for
    /// protected or private input: `score` neither reads nor changes what is
    /// held. No texts at all make it forget. Holds nothing with a kernel whose
    /// rows are not exact.
    pub fn score_typing(
        &mut self,
        texts: &[&str],
        cancel: &dyn Cancel,
    ) -> Result<Vec<f64>, InferenceError> {
        if !self.kernel.is_exact() {
            return self.score(texts, cancel);
        }
        let before = std::mem::take(&mut self.memory);
        let mut after = Memory::default();
        let result = self.run(texts, cancel, &before, Some(&mut after));
        // One that was given up leaves what there was.
        self.memory = if result.is_ok() { after } else { before };
        result
    }

    /// One cost per text, lower being better: what `Scorer.scores` returns.
    /// At most one pass of `rows_per_pass` rows is computed after `cancel`
    /// says so or the timeout passes.
    pub fn score(
        &mut self,
        texts: &[&str],
        cancel: &dyn Cancel,
    ) -> Result<Vec<f64>, InferenceError> {
        self.run(texts, cancel, &Memory::default(), None)
    }

    fn run(
        &mut self,
        texts: &[&str],
        cancel: &dyn Cancel,
        before: &Memory,
        mut after: Option<&mut Memory>,
    ) -> Result<Vec<f64>, InferenceError> {
        let started = Instant::now();
        let chunks = Transformer::chunks(texts, &self.ids);
        let mut result = vec![0f64; texts.len()];
        let most = self.budget.max_memory_bytes / self.transformer.state_bytes();
        // Holding rows takes working memory too: where even one chunk would not
        // fit with them, nothing is held.
        let largest = transformer::CHUNK + 1;
        let one = self.transformer.scratch_bytes(largest, self.kernel)
            + largest * self.transformer.state_bytes();
        let reuse = Reuse {
            before,
            keep: after.is_some() && one <= self.budget.max_scratch_bytes,
        };
        let floats = self.transformer.state_floats();
        let row_state = if reuse.keep {
            self.transformer.state_bytes()
        } else {
            0
        };
        // Each thread holds the working memory of its own rows, plus one block
        // of logits: rows per pass, then threads, are cut until all of it
        // fits. One thread with one chunk always fits; `load` checked that.
        let mut threads = self.budget.threads;
        let mut per_pass = self.budget.rows_per_pass;
        let needs = |rows: usize, threads: usize| {
            // Each thread but the first may repeat the beginning of its first text.
            self.transformer
                .scratch_bytes(rows + (threads - 1) * transformer::CHUNK, self.kernel)
                + (rows + (threads - 1) * transformer::CHUNK) * row_state
                + (threads - 1) * self.transformer.scratch_bytes(0, self.kernel)
        };
        while per_pass > transformer::CHUNK + 1
            && needs(per_pass, threads) > self.budget.max_scratch_bytes
        {
            per_pass = (per_pass / 2).max(transformer::CHUNK + 1);
        }
        while threads > 1 && needs(per_pass, threads) > self.budget.max_scratch_bytes {
            threads -= 1;
        }
        self.last_scratch_bytes = 0;
        // Equal beginnings become neighbours, and are computed once.
        let mut order: Vec<usize> = (0..chunks.len()).collect();
        order.sort_by(|&a, &b| chunks[a].ids.cmp(&chunks[b].ids));
        let sorted: Vec<&Chunk> = order.iter().map(|&i| &chunks[i]).collect();
        // Rows to compute for a chunk after another: neither held nor shared.
        let new_rows = |after: Option<&Chunk>, chunk: &Chunk| {
            let shared = after.map_or(0, |a| trie::shared(a, chunk));
            chunk.rows() - shared.max(before.known(&chunk.ids[..chunk.rows()]))
        };
        let mut costs = vec![0f32; chunks.len()];
        self.last_rows = 0;
        let mut start = 0;
        while start < sorted.len() {
            if cancel.cancelled() {
                return Err(InferenceError::Cancelled);
            }
            if self.budget.timeout.is_some_and(|t| started.elapsed() > t) {
                return Err(InferenceError::Timeout);
            }
            let mut end = start + 1;
            let mut rows = new_rows(None, sorted[start]);
            while end < sorted.len() {
                let more = new_rows(Some(sorted[end - 1]), sorted[end]);
                if rows + more > per_pass {
                    break;
                }
                rows += more;
                end += 1;
            }
            let pass = &sorted[start..end];
            let groups = split(pass, rows, threads, new_rows);
            let sizes = groups.iter().map(|g| {
                (0..g.len())
                    .map(|i| new_rows(i.checked_sub(1).map(|p| g[p]), g[i]))
                    .sum::<usize>()
            });
            self.last_rows += sizes.clone().sum::<usize>();
            let scratch: usize = sizes
                .map(|rows| self.transformer.scratch_bytes(rows, self.kernel) + rows * row_state)
                .sum();
            self.last_scratch_bytes = self.last_scratch_bytes.max(scratch);
            let found = if groups.len() == 1 {
                vec![self.transformer.costs(groups[0], self.kernel, reuse)]
            } else {
                let (transformer, kernel) = (&self.transformer, self.kernel);
                std::thread::scope(|scope| {
                    let handles: Vec<_> = groups
                        .iter()
                        .map(|group| scope.spawn(move || transformer.costs(group, kernel, reuse)))
                        .collect();
                    handles
                        .into_iter()
                        .map(|h| h.join())
                        .collect::<Result<Vec<_>, _>>()
                })
                .map_err(|_| InferenceError::Corrupt("a scoring thread failed".into()))?
            };
            let places = &mut order[start..end].iter();
            for scored in found {
                // The costs first: `zip` would take one place too many.
                for (cost, &i) in scored.costs.into_iter().zip(&mut *places) {
                    costs[i] = cost;
                }
                if let (Some(after), Some((trie, known, states))) = (&mut after, scored.rows) {
                    after.add(&trie, &known, &states, before, most, floats);
                }
            }
            start = end;
        }
        // In the order of the text, whatever order they were computed in.
        for (chunk, cost) in chunks.iter().zip(costs) {
            result[chunk.owner] += cost as f64;
        }
        Ok(result)
    }
}

/// Consecutive groups with about the same number of new rows, at most `threads`.
fn split<'a, 'b>(
    chunks: &'b [&'a Chunk],
    rows: usize,
    threads: usize,
    new_rows: impl Fn(Option<&Chunk>, &Chunk) -> usize,
) -> Vec<&'b [&'a Chunk]> {
    let groups = threads.min(chunks.len()).max(1);
    let share = rows.div_ceil(groups);
    let mut found = Vec::new();
    let (mut first, mut held) = (0, 0);
    for (i, chunk) in chunks.iter().enumerate() {
        held += new_rows((i > first).then(|| chunks[i - 1]), chunk);
        if held >= share && found.len() + 1 < groups {
            found.push(&chunks[first..=i]);
            first = i + 1;
            held = 0;
        }
    }
    if first < chunks.len() {
        found.push(&chunks[first..]);
    }
    found
}

/// The character model as v2's `InferenceBackend`. Chosen explicitly; never
/// the default.
pub struct RustBackend {
    model: CharacterModel,
}

impl RustBackend {
    pub fn new(model: CharacterModel) -> Self {
        Self { model }
    }
    pub fn model(&self) -> &CharacterModel {
        &self.model
    }
    pub fn model_mut(&mut self) -> &mut CharacterModel {
        &mut self.model
    }
}

impl InferenceBackend for RustBackend {
    fn name(&self) -> &'static str {
        match self.model.kernel() {
            Kernel::Portable | Kernel::Vector(_) => "rust-cpu",
            #[cfg(all(feature = "accelerate", target_vendor = "apple"))]
            Kernel::Accelerate => "rust-accelerate",
        }
    }
    fn available(&self) -> bool {
        true
    }
    fn score(&mut self, texts: &[&str], cancel: &dyn Cancel) -> Result<Vec<f64>, V2Error> {
        Ok(self.model.score(texts, cancel)?)
    }
}

#[cfg(test)]
mod tests;
