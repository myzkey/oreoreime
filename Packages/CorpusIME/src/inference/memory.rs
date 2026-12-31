//! What the model computed for the beginnings of the last request's texts.
//!
//! While someone types, the candidates of one reading mostly begin as those of
//! the reading before. A row of the model depends only on its own beginning, so
//! its keys, values and output can be used again as they are. They are derived
//! from input: they are held in memory only, only when the caller says that
//! this input may be kept, only for the last such request, and up to a limit.
use super::trie::Trie;
use std::collections::HashMap;

/// No row: the parent of beginnings of one token.
const NONE: u32 = u32::MAX;

/// Rows by the beginning they stand for, each after the one it extends.
#[derive(Default)]
pub struct Memory {
    /// From a row and the token after it.
    next: HashMap<(u32, u32), u32>,
    states: States,
}

/// For each of some rows, the keys and values of every layer, the normed output
/// and the logarithm of the sum over the vocabulary.
#[derive(Default)]
pub struct States {
    pub keys: Vec<f32>,
    pub outputs: Vec<f32>,
    pub totals: Vec<f32>,
}

impl States {
    fn push(&mut self, from: &States, row: usize, (keys, width): (usize, usize)) {
        self.keys
            .extend_from_slice(&from.keys[row * keys..(row + 1) * keys]);
        self.outputs
            .extend_from_slice(&from.outputs[row * width..(row + 1) * width]);
        self.totals.push(from.totals[row]);
    }
}

impl Memory {
    pub fn states(&self) -> &States {
        &self.states
    }

    pub fn rows(&self) -> usize {
        self.states.totals.len()
    }

    /// Tokens at the beginning of `ids` whose rows are held.
    pub fn known(&self, ids: &[u32]) -> usize {
        let mut row = NONE;
        ids.iter()
            .take_while(|&&token| {
                let found = self.next.get(&(row, token));
                row = found.copied().unwrap_or(NONE);
                found.is_some()
            })
            .count()
    }

    /// For each row of `trie`, the row held for the same beginning.
    pub fn find(&self, trie: &Trie) -> Vec<Option<u32>> {
        let mut found: Vec<Option<u32>> = Vec::with_capacity(trie.rows());
        for (row, &token) in trie.tokens.iter().enumerate() {
            let parent = if trie.depths[row] == 0 {
                Some(NONE)
            } else {
                found[trie.parents[row] as usize]
            };
            found.push(parent.and_then(|p| self.next.get(&(p, token)).copied()));
        }
        found
    }

    /// Adds the rows of `trie`, up to `most` in all: from `before` where
    /// `known` says so, otherwise the next of `fresh`.
    /// `keys` and `width` are the floats of one row's keys and of its output.
    pub fn add(
        &mut self,
        trie: &Trie,
        known: &[Option<u32>],
        fresh: &States,
        before: &Memory,
        most: usize,
        (keys, width): (usize, usize),
    ) {
        // Exactly what is needed: growing by doubling would hold it twice.
        let more = trie.rows().min(most - self.rows().min(most));
        self.states.keys.reserve_exact(more * keys);
        self.states.outputs.reserve_exact(more * width);
        let mut held: Vec<Option<u32>> = Vec::with_capacity(trie.rows());
        let mut computed = 0;
        for (row, &token) in trie.tokens.iter().enumerate() {
            let (from, at) = match known[row] {
                Some(at) => (&before.states, at as usize),
                None => {
                    computed += 1;
                    (fresh, computed - 1)
                }
            };
            let parent = if trie.depths[row] == 0 {
                Some(NONE)
            } else {
                held[trie.parents[row] as usize]
            };
            held.push(parent.and_then(|parent| {
                // Another thread may have had the same beginning.
                if let Some(&already) = self.next.get(&(parent, token)) {
                    return Some(already);
                }
                let new = self.rows();
                if new >= most {
                    return None;
                }
                self.states.push(from, at, (keys, width));
                self.next.insert((parent, token), new as u32);
                Some(new as u32)
            }));
        }
    }
}
