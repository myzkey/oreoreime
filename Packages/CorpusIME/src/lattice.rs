//! The steps of a search, the paths they make, and rules about numbers.
use crate::fast_hash::FastMap;
use crate::{explain, patchwork};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::Arc};
use unicode_normalization::UnicodeNormalization;

// Additive features: UniDic lexical/connection, conditional NWJC spelling prior,
// Wikipedia character NLL, Wikipedia word association cost, token count,
// kanji count, unknown kana count. All are independent of evaluation labels.
pub(crate) type Features = [f64; 9];
// Next character history, surface cost, end-of-text cost.
pub(crate) type CharacterCost = ([u32; 2], f64, f64);
#[derive(Clone)]
pub(crate) struct Node {
    pub(crate) prev: usize,
    pub(crate) word: Arc<str>,
    /// Where the word starts in the reading, and its grammar.
    pub(crate) start: u16,
    pub(crate) left: u16,
    pub(crate) structural: u8,
    pub(crate) features: Features,
    pub(crate) score: f64,
    pub(crate) right: u16,
    pub(crate) last: u32,
    pub(crate) content_last: u32,
    pub(crate) history: [u32; 2],
    pub(crate) hash: u64,
}
#[derive(Serialize)]
pub(crate) struct Alternative {
    pub(crate) surface: String,
    pub(crate) features: Features,
    pub(crate) score: f64,
    /// Characters of the reading and the surface of each phrase.
    pub(crate) phrases: Vec<(usize, String)>,
    /// Only when asked for: the words of the path, for learning local costs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) words: Option<Vec<explain::PathWord>>,
}
pub(crate) fn normalize(s: &str) -> String {
    s.nfc()
        .map(|c| {
            if ('ァ'..='ヶ').contains(&c) {
                char::from_u32(c as u32 - 96).unwrap()
            } else {
                c
            }
        })
        .collect()
}
pub(crate) fn rendered(arena: &[Node], mut id: usize) -> String {
    let mut pieces = Vec::new();
    while id != 0 {
        pieces.push(arena[id].word.as_ref());
        id = arena[id].prev;
    }
    let mut out = String::new();
    for p in pieces.iter().rev() {
        out.push_str(p);
    }
    out
}
/// Whether two paths spell the same text, without building either string.
pub(crate) fn same_text(arena: &[Node], mut a: usize, mut b: usize) -> bool {
    let (mut left, mut right): (&[u8], &[u8]) = (&[], &[]);
    loop {
        while left.is_empty() && a != 0 {
            left = arena[a].word.as_bytes();
            a = arena[a].prev;
        }
        while right.is_empty() && b != 0 {
            right = arena[b].word.as_bytes();
            b = arena[b].prev;
        }
        if left.is_empty() || right.is_empty() {
            return left.is_empty() && right.is_empty();
        }
        let size = left.len().min(right.len());
        let (left_rest, left_tail) = left.split_at(left.len() - size);
        let (right_rest, right_tail) = right.split_at(right.len() - size);
        if left_tail != right_tail {
            return false;
        }
        (left, right) = (left_rest, right_rest);
        if left.is_empty() && right.is_empty() && a == b {
            return true;
        }
    }
}
/// Slot of `value` in `values`, appending it on first use.
pub(crate) fn slot<T: Copy + Eq + std::hash::Hash>(
    slots: &mut FastMap<T, usize>,
    values: &mut Vec<T>,
    value: T,
) -> usize {
    *slots.entry(value).or_insert_with(|| {
        values.push(value);
        values.len() - 1
    })
}
pub(crate) fn text_hash(mut h: u64, s: &str) -> u64 {
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    h
}
pub(crate) fn numeral_digit(c: char) -> Option<u128> {
    "〇一二三四五六七八九"
        .chars()
        .position(|a| a == c)
        .map(|i| i as u128)
        .or(match c {
            '零' => Some(0),
            '壱' => Some(1),
            '弐' => Some(2),
            '参' => Some(3),
            _ => None,
        })
}
pub(crate) fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || ('０'..='９').contains(&c)
}
/// Whether a spelling of kana would run on from a typed number, as in 20に → 202.
pub(crate) fn continues_number(surface: &str, before: bool, after: bool) -> bool {
    let figure = |c: Option<char>| c.is_some_and(|c| c != '〇' && c.is_numeric());
    before && figure(surface.chars().next()) || after && figure(surface.chars().next_back())
}
/// Beside a typed number a kanji numeral is seldom meant (20二), but it may
/// begin a word that is put together: 第2四半期. Units (5万) are no such numerals.
pub(crate) const NUMERAL_BESIDE_NUMBER: f64 = 12.0;
/// 「きゅうに」 is 「急に」 and 「ごご」 is 「午後」: whoever means 92 or 55 types the
/// figures, or says 「きゅうじゅうに」. Each further digit costs it: 「きゅうにご」.
pub(crate) const SPELLED_DIGITS: f64 = 20.0;
/// 「きゅうけい」 is 「休憩」, not 「9系」; 「くじ」 may be 「9時」.
pub(crate) const DIGIT_WITHOUT_COUNTER: f64 = 8.0;
/// Whether a path ends in a digit that was not typed as one.
pub(crate) fn after_digit(node: &Node, reading: &[char]) -> bool {
    is_one_digit(&node.word) && !is_digit(reading[node.start as usize])
}
pub(crate) fn is_one_digit(surface: &str) -> bool {
    let mut chars = surface.chars();
    let digit = |c| is_digit(c) || numeral_digit(c).is_some();
    chars.next().is_some_and(digit) && chars.next().is_none()
}
#[derive(Default, Deserialize)]
pub(crate) struct NumberGrammar {
    pub(crate) numbers: HashSet<u16>,
    pub(crate) counters: HashSet<u16>,
}
/// Leaves out 「忘れル」 and 「アした」, but not 「ア行」, which costs little more than
/// the best path.
pub(crate) fn without_lone_katakana(mut ids: Vec<usize>, arena: &[Node]) -> Vec<usize> {
    let Some(best) = ids.first().map(|id| arena[*id].score) else {
        return ids;
    };
    ids.retain(|id| {
        let (mut words, mut at) = (Vec::new(), *id);
        while at != 0 {
            words.push(&*arena[at].word);
            at = arena[at].prev;
        }
        words.reverse();
        patchwork::lone_katakana(&words.concat())
            .is_none_or(|allowed| arena[*id].score - best <= allowed)
    });
    ids
}
pub(crate) fn collect_arena(arena: &mut Vec<Node>, positions: &mut [Vec<usize>]) {
    let mut live = vec![false; arena.len()];
    live[0] = true;
    for id in positions.iter().flatten() {
        let mut c = *id;
        while !live[c] {
            live[c] = true;
            c = arena[c].prev;
        }
    }
    let mut map = vec![0; arena.len()];
    let (mut old, mut next) = (0, 0);
    arena.retain_mut(|n| {
        let keep = live[old];
        if keep {
            map[old] = next;
            n.prev = map[n.prev];
            next += 1;
        }
        old += 1;
        keep
    });
    for id in positions.iter_mut().flatten() {
        *id = map[*id];
    }
}
