//! The cheapest path through the words that a text can be cut into.
//!
//! Among paths that cost the same, MeCab keeps the first it meets, so the order
//! in which words are met is part of the answer: at one place, the words found
//! last come first (unknown words, then longer words, then later entries), and
//! of the words ending at one place, those connected last.
use super::{Analyser, Entries, MorphologyError, Result, Token, LONGEST_TEXT};

/// Characters after the first in one unknown word made of a run. MeCab's own
/// default; `max-grouping-size` in `dicrc` changes nothing in it.
const LONGEST_RUN: usize = 24;
/// Nodes of one text. Ordinary text has some ten per character.
const MOST_NODES: usize = 1 << 21;
/// Room that is kept from one text to the next.
const KEPT_NODES: usize = 1 << 14;
/// Paths that cost this much are not found by MeCab either.
const UNREACHED: i64 = i32::MAX as i64;
const NONE: u32 = u32::MAX;

struct Node {
    /// Of the whole path up to here.
    cost: i64,
    /// The word before on that path.
    previous: u32,
    /// The next node that ends at the same place.
    next: u32,
    start: u32,
    end: u32,
    feature: u32,
    right: u16,
    unknown: bool,
}

/// Entries that fit at one place of the text.
struct Found {
    end: usize,
    entries: Entries,
    unknown: bool,
}

/// Room to work in, kept between texts.
#[derive(Default)]
pub struct Lattice {
    nodes: Vec<Node>,
    /// For each byte of the text, the node connected last that ends there.
    ends: Vec<u32>,
    found: Vec<Found>,
}

impl Lattice {
    pub(super) fn best(&mut self, analyser: &Analyser, text: &str) -> Result<Vec<Token>> {
        let answer = self.search(analyser, text);
        self.nodes.clear();
        self.nodes.shrink_to(KEPT_NODES);
        self.ends.clear();
        self.ends.shrink_to(KEPT_NODES);
        answer
    }

    #[cfg(test)]
    pub(super) fn is_small(&self) -> bool {
        self.nodes.capacity().max(self.ends.capacity()) <= 2 * KEPT_NODES
    }

    fn search(&mut self, analyser: &Analyser, text: &str) -> Result<Vec<Token>> {
        let text = text.split('\0').next().unwrap_or("");
        if text.len() > LONGEST_TEXT {
            return Err(MorphologyError::Budget("the text is too long".into()));
        }
        if text.is_empty() {
            return Ok(Vec::new());
        }
        self.nodes.clear();
        self.ends.clear();
        self.ends.resize(text.len() + 1, NONE);
        // The start of the text, with context ID 0.
        self.nodes.push(Node {
            cost: 0,
            previous: NONE,
            next: NONE,
            start: 0,
            end: 0,
            feature: 0,
            right: 0,
            unknown: false,
        });
        self.ends[0] = 0;
        let space = analyser.characters.space();
        for place in 0..text.len() {
            if self.ends[place] == NONE {
                continue;
            }
            // Spaces belong to the word after them. Each is held against the one
            // before it, so that a character of two kinds may lead on.
            let mut kind = space;
            let start = text[place..]
                .char_indices()
                .find_map(|(offset, c)| {
                    let next = analyser.characters.get(c);
                    if kind.shares_kind(next) {
                        kind = next;
                        None
                    } else {
                        Some(place + offset)
                    }
                })
                .unwrap_or(text.len());
            if start == text.len() {
                continue;
            }
            self.find(analyser, text, start)?;
            self.connect(analyser, place, start)?;
        }
        // The end of the text, after the last word: spaces may follow it.
        let last = (0..=text.len())
            .rev()
            .find(|end| self.ends[*end] != NONE)
            .unwrap_or(0);
        let (_, mut node) = self.cheapest(analyser, last, 0)?;
        let mut tokens = Vec::new();
        while node != 0 {
            let word = &self.nodes[node as usize];
            tokens.push(Token {
                start: word.start as usize,
                end: word.end as usize,
                unknown: word.unknown,
                feature: word.feature,
            });
            node = word.previous;
        }
        tokens.reverse();
        Ok(tokens)
    }

    /// What may start at `start`, in the order in which MeCab finds it.
    fn find(&mut self, analyser: &Analyser, text: &str, start: usize) -> Result<()> {
        let found = &mut self.found;
        found.clear();
        let rest = &text[start..];
        analyser
            .system
            .prefixes(rest.as_bytes(), |length, entries| {
                // A damaged index could cut a character in two, or find nothing.
                if length > 0 && rest.is_char_boundary(length) {
                    found.push(Found {
                        end: start + length,
                        entries,
                        unknown: false,
                    });
                }
            })?;
        let mut characters = rest.chars();
        let Some(first) = characters.next() else {
            return Ok(());
        };
        let kind = analyser.characters.get(first);
        if !found.is_empty() && !kind.always() {
            return Ok(());
        }
        let entries = *analyser
            .templates
            .get(kind.kind())
            .ok_or_else(|| MorphologyError::Corrupt("char.bin: unknown kind".into()))?;
        let mut add = |length: usize| {
            found.push(Found {
                end: start + length,
                entries,
                unknown: true,
            })
        };
        // A run of one kind; each character is held against the one before it.
        let mut run = None;
        if kind.grouped() {
            let (mut length, mut count, mut last) = (first.len_utf8(), 0, kind);
            for c in characters.clone() {
                let next = analyser.characters.get(c);
                if !last.shares_kind(next) {
                    break;
                }
                (length, count, last) = (length + c.len_utf8(), count + 1, next);
            }
            if count <= LONGEST_RUN {
                add(length);
            }
            run = Some(length);
        }
        // The first few characters, up to where the run ends; each is held
        // against the first.
        let mut length = first.len_utf8();
        for _ in 0..kind.longest() {
            if run == Some(length) {
                break;
            }
            add(length);
            match characters.next() {
                Some(c) if kind.shares_kind(analyser.characters.get(c)) => length += c.len_utf8(),
                _ => break,
            }
        }
        if found.is_empty() {
            found.push(Found {
                end: start + first.len_utf8(),
                entries,
                unknown: true,
            });
        }
        Ok(())
    }

    /// Adds what was found at `start` after the words that end at `place`.
    fn connect(&mut self, analyser: &Analyser, place: usize, start: usize) -> Result<()> {
        // Many words of one place have the same left context.
        let mut known: Option<(u16, (i64, u32))> = None;
        while let Some(Found {
            end,
            entries,
            unknown,
        }) = self.found.pop()
        {
            let dictionary = if unknown {
                &analyser.unknown
            } else {
                &analyser.system
            };
            for number in entries.numbers().rev() {
                let entry = dictionary.entry(number)?;
                let (cost, previous) = match known {
                    Some((left, best)) if left == entry.left => best,
                    _ => self.cheapest(analyser, place, entry.left)?,
                };
                known = Some((entry.left, (cost, previous)));
                let cost = cost + entry.cost as i64;
                if cost >= UNREACHED {
                    return Err(MorphologyError::Budget("the path costs too much".into()));
                }
                if self.nodes.len() >= MOST_NODES {
                    return Err(MorphologyError::Budget("too many words".into()));
                }
                let node = self.nodes.len() as u32;
                self.nodes.push(Node {
                    cost,
                    previous,
                    next: self.ends[end],
                    start: start as u32,
                    end: end as u32,
                    feature: entry.feature,
                    right: entry.right,
                    unknown,
                });
                self.ends[end] = node;
            }
        }
        Ok(())
    }

    /// The best of the paths that end at `place`, for a word with this left
    /// context: its cost with the connection, and its last node.
    fn cheapest(&self, analyser: &Analyser, place: usize, left: u16) -> Result<(i64, u32)> {
        let outside = || MorphologyError::Corrupt("a context ID outside matrix.bin".into());
        let costs = analyser.matrix.after(left).ok_or_else(outside)?;
        let mut best = (i64::MAX, NONE);
        let mut number = self.ends[place];
        while number != NONE {
            let node = &self.nodes[number as usize];
            let cost = node.cost + costs.get(node.right).ok_or_else(outside)?;
            if cost < best.0 {
                best = (cost, number);
            }
            number = node.next;
        }
        Ok(best)
    }
}
