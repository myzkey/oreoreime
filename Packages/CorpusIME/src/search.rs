//! One search: the words that may follow each place, the lattice, and its pruning.
use crate::{
    dictionary::Word,
    engine::{Engine, CANCELLED, KEPT_NODES, TOO_LARGE},
    explain,
    fast_hash::FastMap,
    finish, kana,
    lattice::*,
    patchwork::{self, Piece},
    phrases,
    reference::{self, Exactness},
};
use std::{collections::HashSet, sync::Arc};
use unicode_normalization::UnicodeNormalization;

/// What one search is held to. The engine keeps those of its settings in
/// `Engine::params`; a search takes a copy with the weights of its reading,
/// and when it runs out of room it narrows only that copy.
#[derive(Clone, Copy)]
pub(crate) struct SearchParams {
    /// Of a reading longer than `Engine::short_length` in the settings, of
    /// the reading searched for in a search; see `Engine::weigh`.
    pub(crate) weights: Features,
    /// Paths kept at each place, and at the end.
    pub(crate) beam: usize,
    pub(crate) pool: usize,
    /// Words considered for one reading, commonest first.
    pub(crate) homophones: usize,
    /// Whether kana that no word reads may stand as one word of their own.
    pub(crate) unknown_runs: bool,
    /// Above this cost for each kana, an unfamiliar reading is searched again
    /// with `unknown_runs`.
    pub(crate) unknown_threshold: Option<f64>,
}
impl SearchParams {
    pub(crate) fn score(&self, features: &Features) -> f64 {
        features.iter().zip(self.weights).map(|(a, b)| a * b).sum()
    }
}

impl Engine {
    pub(crate) fn phrases(
        &self,
        arena: &[Node],
        mut id: usize,
        end: usize,
    ) -> Vec<(usize, String)> {
        let (mut pieces, mut end) = (Vec::new(), end);
        while id != 0 {
            let n = &arena[id];
            pieces.push(phrases::Piece {
                surface: &n.word,
                reading: end - n.start as usize,
                left: n.left,
                structural: n.structural,
            });
            end = n.start as usize;
            id = n.prev;
        }
        pieces.reverse();
        phrases::split(&pieces, &self.phrase_grammar)
    }
    /// Leaves out what cuts up a borrowed word that the best path knows.
    pub(crate) fn whole_words(
        &mut self,
        mut ids: Vec<usize>,
        arena: &[Node],
        reading: &[char],
    ) -> Result<Vec<usize>, String> {
        let pieces = |mut id: usize| {
            let (mut found, mut end) = (Vec::new(), reading.len());
            while id != 0 {
                let node = &arena[id];
                found.push(Piece {
                    start: node.start as usize,
                    end,
                    surface: &node.word,
                    cost: node.score - arena[node.prev].score,
                    known: node.structural == 0,
                });
                (end, id) = (node.start as usize, node.prev);
            }
            found.reverse();
            found
        };
        let words = ids.first().map(|id| patchwork::borrowed(&pieces(*id)));
        let words = words.unwrap_or_default();
        if words.is_empty() {
            return Ok(ids);
        }
        let mut known = Vec::new();
        for word in &words {
            let key: String = reading[word.start..word.end].iter().collect();
            known.push((word.start, word.end, self.db.words(&key)?));
        }
        let spelled = |start, end, text: &str| {
            known.iter().any(|(s, e, found)| {
                (*s, *e) == (start, end) && found.words.iter().any(|w| &*w.surface == text)
            })
        };
        ids.retain(|id| !patchwork::cuts(&pieces(*id), &words, spelled));
        Ok(ids)
    }
    pub(crate) fn connection(&self, right: u16, left: u16) -> f64 {
        assert!(
            (right as usize) < self.width && (left as usize) < self.height,
            "Invalid matrix context"
        );
        self.matrix
            .cost(right as usize + self.width * left as usize)
    }
    pub(crate) fn prune(
        &self,
        params: &SearchParams,
        ids: Vec<usize>,
        arena: &[Node],
        finals: bool,
        reading: &[char],
    ) -> Vec<usize> {
        match self.exactness {
            Exactness::Beam => self.prune_beam(params, ids, arena, finals),
            Exactness::Reference(k) => {
                self.prune_exactly(&params.weights, ids, arena, finals, k, reading)
            }
            #[cfg(test)]
            Exactness::Every(k) => reference::every(ids, arena, finals, k),
        }
    }
    pub(crate) fn prune_beam(
        &self,
        params: &SearchParams,
        ids: Vec<usize>,
        arena: &[Node],
        finals: bool,
    ) -> Vec<usize> {
        let mut ordered: Vec<(f64, usize)> = ids.iter().map(|id| (arena[*id].score, *id)).collect();
        ordered.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        // A hash only selects a collision bucket. Exact rendered surfaces decide
        // identity; right/word/history retain all future-score dependencies.
        let mut groups: FastMap<(u64, u16, u32, u32), Vec<usize>> = FastMap::default();
        let mut output = Vec::new();
        for (_, id) in ordered {
            let n = &arena[id];
            let key = (
                n.hash,
                if finals { 0 } else { n.right },
                if finals || params.weights[4] == 0.0 {
                    0
                } else {
                    n.last
                },
                if finals || params.weights[8] == 0.0 {
                    0
                } else {
                    n.content_last
                },
            );
            let bucket = groups.entry(key).or_default();
            let same = |other: &usize| {
                let p = &arena[*other];
                (p.prev == n.prev && p.word == n.word) || same_text(arena, *other, id)
            };
            if bucket.iter().any(same) {
                continue;
            }
            bucket.push(id);
            output.push(id);
            if output.len() == if finals { params.pool } else { params.beam } {
                break;
            }
        }
        output
    }
    pub(crate) fn candidates(
        &mut self,
        input: &str,
        limit: usize,
    ) -> Result<(Vec<String>, Vec<Alternative>), String> {
        self.candidates_with(input, limit, self.params)
    }
    /// As `candidates`, held to `params` instead of the settings.
    pub(crate) fn candidates_with(
        &mut self,
        input: &str,
        limit: usize,
        params: SearchParams,
    ) -> Result<(Vec<String>, Vec<Alternative>), String> {
        let (surfaces, alternatives) = self.candidate_paths(input, limit, params)?;
        let surfaces = finish::with_added(surfaces, &normalize(input), limit);
        Ok((surfaces, alternatives))
    }
    /// The weights for a reading of this length, and the length.
    pub(crate) fn weights_for(&self, normalized: &str) -> (Features, usize) {
        let size = normalized
            .chars()
            .filter(|c| ('ぁ'..='ヿ').contains(c))
            .count();
        let weights = if size <= self.short_length {
            self.short_weights.unwrap_or(self.params.weights)
        } else {
            self.params.weights
        };
        (weights, size)
    }
    /// `params` with the weights for a reading of this length, which is
    /// returned too; the learned corrections get as much weight as it gives.
    pub(crate) fn weigh(
        &mut self,
        normalized: &str,
        params: SearchParams,
    ) -> (SearchParams, usize) {
        let (weights, size) = self.weights_for(normalized);
        self.db.set_local_size(size);
        (SearchParams { weights, ..params }, size)
    }
    pub(crate) fn candidate_paths(
        &mut self,
        input: &str,
        limit: usize,
        params: SearchParams,
    ) -> Result<(Vec<String>, Vec<Alternative>), String> {
        let normalized = normalize(input);
        let (params, size) = self.weigh(&normalized, params);
        self.diagnosis.unknown_runs = params.unknown_runs;
        if let Some(threshold) = params.unknown_threshold {
            let without = SearchParams {
                unknown_runs: false,
                ..params
            };
            let baseline = self.search(input, limit, without)?;
            let whole_kana = normalized
                .chars()
                .all(|c| ('ぁ'..='ゖ').contains(&c) || c == 'ー');
            let unfamiliar = (4..=8).contains(&size)
                && whole_kana
                && self.db.words(&normalized)?.words.is_empty();
            if unfamiliar
                && baseline
                    .1
                    .first()
                    .is_some_and(|a| a.score / size as f64 > threshold)
            {
                let with = SearchParams {
                    unknown_runs: true,
                    ..params
                };
                let result = self.search(input, limit, with);
                self.diagnosis.unknown_runs = true;
                return result;
            }
            Ok(baseline)
        } else {
            self.search(input, limit, params)
        }
    }
    /// One long text must not leave its room behind, but taking and returning it
    /// for every search would make the allocator hold on to even more.
    pub(crate) fn keep(&mut self, mut arena: Vec<Node>) {
        arena.clear();
        arena.shrink_to(KEPT_NODES);
        self.arena = arena;
    }
    /// Every word that may begin at `pos`: from the dictionary, at most
    /// `params.homophones` for each reading, then letters, numbers and kana as they are.
    pub(crate) fn edges(
        &mut self,
        chars: &[char],
        pos: usize,
        params: &SearchParams,
    ) -> Result<Vec<(usize, Word)>, String> {
        let mut key = String::new();
        let mut edges = Vec::new();
        for (end, c) in chars.iter().enumerate().skip(pos).take(64) {
            key.push(*c);
            let found = self.db.words(&key)?;
            for w in found.words.iter().take(params.homophones) {
                if w.left as usize >= self.height || w.right as usize >= self.width {
                    return Err("Dictionary ID out of matrix bounds".into());
                }
                edges.push((end + 1, w.clone()));
            }
            if !found.more {
                break;
            }
        }
        let c = chars[pos];
        let kana = ('ぁ'..='ヿ').contains(&c);
        if params.unknown_runs && ('ぁ'..='ゖ').contains(&c) {
            let mut end = pos + 1;
            while end < chars.len()
                && end - pos < 64
                && (('ぁ'..='ゖ').contains(&chars[end]) || chars[end] == 'ー')
            {
                end += 1;
            }
            if end - pos >= 2 {
                let text: String = chars[pos..end].iter().collect();
                let katakana: String = text
                    .chars()
                    .map(|c| {
                        if ('ぁ'..='ゖ').contains(&c) {
                            char::from_u32(c as u32 + 96).unwrap()
                        } else {
                            c
                        }
                    })
                    .collect();
                for surface in [text, katakana] {
                    edges.push((
                        end,
                        Word {
                            surface: Arc::from(surface),
                            left: 0,
                            right: 0,
                            lexical: 8.0 + 1.5 * (end - pos) as f64,
                            prior: 0.0,
                            kana: 0.0,
                            word_id: 0,
                            structural: 1,
                        },
                    ));
                }
            }
        }
        edges.push((
            pos + 1,
            Word {
                surface: Arc::from(c.to_string()),
                left: 0,
                right: 0,
                lexical: if kana { 20.0 } else { 0.1 },
                prior: 0.0,
                kana: 0.0,
                word_id: 0,
                structural: if kana { 1 } else { 2 },
            },
        ));
        if c.is_ascii_alphanumeric() {
            let mut end = pos + 1;
            while end < chars.len()
                && (chars[end].is_ascii_alphanumeric() || "._-".contains(chars[end]))
            {
                end += 1;
            }
            if end > pos + 1 {
                edges.push((
                    end,
                    Word {
                        surface: Arc::from(chars[pos..end].iter().collect::<String>()),
                        left: 0,
                        right: 0,
                        lexical: 0.1,
                        prior: 0.0,
                        kana: 0.0,
                        word_id: 0,
                        structural: 2,
                    },
                ));
            }
        }
        if is_digit(c) {
            let mut end = pos + 1;
            while end < chars.len() && is_digit(chars[end]) {
                end += 1;
            }
            if let Some(number) = &self.number {
                let mut word = number.clone();
                word.surface = Arc::from(chars[pos..end].iter().collect::<String>());
                word.lexical = 1.0;
                word.prior = 0.0;
                word.word_id = 0;
                word.structural = 3;
                edges.push((end, word));
            }
        }
        Ok(edges)
    }
    /// Text that needs too much room is searched again with fewer possibilities
    /// at a time, which finds a slightly worse answer instead of none.
    pub(crate) fn search(
        &mut self,
        input: &str,
        limit: usize,
        params: SearchParams,
    ) -> Result<(Vec<String>, Vec<Alternative>), String> {
        let mut narrowed = params;
        let mut result = self.search_once(input, limit, &narrowed);
        // The reference says that it ran out of room instead of answering otherwise.
        while self.exactness == Exactness::Beam
            && narrowed.beam > 8
            && result.as_ref().is_err_and(|e| e == TOO_LARGE)
        {
            narrowed.beam /= 4;
            narrowed.homophones = narrowed.homophones.min(100);
            result = self.search_once(input, limit, &narrowed);
        }
        self.diagnosis.reduced = narrowed.beam != params.beam;
        result
    }
    pub(crate) fn search_once(
        &mut self,
        input: &str,
        limit: usize,
        params: &SearchParams,
    ) -> Result<(Vec<String>, Vec<Alternative>), String> {
        let reading = normalize(input);
        let chars: Vec<char> = reading.chars().collect();
        if chars.is_empty()
            || chars.len() > 256
            || reading.contains('\0')
            || !(1..=100).contains(&limit)
        {
            return Err("Invalid input".into());
        }
        let mut arena = std::mem::take(&mut self.arena);
        arena.clear();
        arena.push(Node {
            prev: 0,
            word: Arc::from(""),
            start: 0,
            left: 0,
            structural: 0,
            features: [0.0; 9],
            score: 0.0,
            right: 0,
            last: 0,
            content_last: 0,
            history: [0, 0],
            hash: 14695981039346656037,
        });
        let mut at = vec![Vec::new(); chars.len() + 1];
        at[0].push(0);
        let mut limits = vec![f64::INFINITY; chars.len() + 1];
        let exact = self.exactness != Exactness::Beam;
        let mut exact_threshold = vec![reference::FIRST_PRUNE; chars.len() + 1];
        let mut next_collection = 200000;
        for pos in 0..chars.len() {
            // One position is the most that is done after giving up.
            if self.cancelled() {
                self.keep(arena);
                return Err(CANCELLED.into());
            }
            let previous = self.prune(params, std::mem::take(&mut at[pos]), &arena, false, &chars);
            let edges = self.edges(&chars, pos, params)?;
            let c = chars[pos];
            // Costs depend on a predecessor only through these few distinct states.
            let mut histories = Vec::new();
            let mut lasts = Vec::new();
            let mut content_lasts = Vec::new();
            let mut history_slots = FastMap::default();
            let mut last_slots = FastMap::default();
            let mut content_slots = FastMap::default();
            let states: Vec<[usize; 3]> = previous
                .iter()
                .map(|id| {
                    let n = &arena[*id];
                    [
                        slot(&mut history_slots, &mut histories, n.history),
                        slot(&mut last_slots, &mut lasts, n.last),
                        slot(&mut content_slots, &mut content_lasts, n.content_last),
                    ]
                })
                .collect();
            // The end-of-text cost applies only to edges reaching the end, and one
            // surface can span different reading lengths.
            let mut characters: FastMap<(Arc<str>, bool), Vec<CharacterCost>> = FastMap::default();
            let mut word_costs: Vec<f64> = Vec::new();
            let mut content_costs: Vec<f64> = Vec::new();
            let mut local: Vec<(f64, usize, usize, Features)> = Vec::new();
            let spelled_digits: Vec<bool> = previous
                .iter()
                .map(|id| *id != 0 && after_digit(&arena[*id], &chars))
                .collect();
            let typed_before = !is_digit(c) && pos > 0 && is_digit(chars[pos - 1]);
            // Only when a diagnosis holds the search to one spelling.
            let spelled = self.diagnosis.spelled(&previous, &arena);
            for (dest, mut w) in edges {
                let allowed = spelled
                    .as_ref()
                    .map(|s| self.diagnosis.allowed(s, &w.surface, dest == chars.len()));
                let typed_after = !is_digit(c) && dest < chars.len() && is_digit(chars[dest]);
                if continues_number(&w.surface, typed_before, typed_after) {
                    continue;
                }
                if (typed_before || typed_after)
                    && w.surface.chars().all(|c| numeral_digit(c).is_some())
                {
                    w.lexical += NUMERAL_BESIDE_NUMBER;
                }
                let finals = dest == chars.len();
                let text = (w.surface.clone(), finals);
                if !characters.contains_key(&text) {
                    let costs = histories
                        .iter()
                        .map(|history| match &self.language {
                            Some(m) => {
                                let (next, cost) = m.advance(*history, &w.surface);
                                (next, cost, if finals { m.next(next, 0) } else { 0.0 })
                            }
                            None => ([0, 0], 0.0, 0.0),
                        })
                        .collect();
                    characters.insert(text.clone(), costs);
                }
                let character_costs = &characters[&text];
                word_costs.clear();
                word_costs.extend(lasts.iter().map(|last| {
                    self.words
                        .as_ref()
                        .map(|m| m.cost(*last, w.word_id))
                        .unwrap_or(0.0)
                }));
                let kanji = w
                    .surface
                    .chars()
                    .filter(|c| ('\u{3400}'..='\u{9fff}').contains(c))
                    .count() as f64;
                let scores_content = w.word_id != 0 && self.content_lefts.contains(&w.left);
                content_costs.clear();
                if scores_content {
                    content_costs.extend(content_lasts.iter().map(|last| {
                        self.content
                            .as_ref()
                            .map(|m| m.cost(*last, w.word_id))
                            .unwrap_or(0.0)
                    }));
                }
                let counter = self.number_grammar.counters.contains(&w.left);
                let beside_digit = if !is_digit(c) && is_one_digit(&w.surface) {
                    SPELLED_DIGITS
                } else if counter || w.structural != 0 {
                    0.0
                } else {
                    DIGIT_WITHOUT_COUNTER
                };
                let limit = limits[dest];
                local.clear();
                for (index, (id, state)) in previous.iter().zip(&states).enumerate() {
                    let n = &arena[*id];
                    let (_, char_cost, end_cost) = character_costs[state[0]];
                    // Keep this order of additions: it fixes rounding and ties.
                    let mut f = n.features;
                    f[0] += w.lexical;
                    if spelled_digits[index] {
                        f[0] += beside_digit;
                    }
                    f[1] += if w.structural == 1 || w.structural == 2 {
                        0.0
                    } else {
                        self.connection(n.right, w.left)
                    };
                    f[2] += w.prior;
                    if w.kana != 0.0 && !kana::is_usual(&n.word, &w.surface) {
                        f[2] += w.kana;
                    }
                    f[3] += char_cost;
                    f[4] += word_costs[state[1]];
                    f[5] += if w.structural == 2 { 0.0 } else { 1.0 };
                    f[6] += kanji;
                    f[7] += if w.structural == 1 { 1.0 } else { 0.0 };
                    if scores_content {
                        f[8] += content_costs[state[2]];
                    }
                    if finals {
                        let right = if w.structural == 2 { n.right } else { w.right };
                        f[1] += self.connection(right, 0);
                        if self.language.is_some() {
                            f[3] += end_cost;
                        }
                    }
                    let score = params.score(&f);
                    if score < limit {
                        local.push((score, *id, index, f));
                    }
                }
                if let Some(allowed) = &allowed {
                    local.retain(|(_, _, index, _)| allowed[*index]);
                }
                local.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                // At most pool distinct prefixes can contribute to the requested
                // N-best final surfaces for this fixed edge.
                let distinct = if exact { usize::MAX } else { params.pool }.min(local.len());
                for (score, id, index, features) in local.iter().take(distinct) {
                    let n = &arena[*id];
                    let node = Node {
                        prev: *id,
                        word: w.surface.clone(),
                        start: pos as u16,
                        left: w.left,
                        structural: w.structural,
                        features: *features,
                        score: *score,
                        right: if w.structural == 2 { n.right } else { w.right },
                        last: if w.word_id == 0 { n.last } else { w.word_id },
                        content_last: if scores_content {
                            w.word_id
                        } else {
                            n.content_last
                        },
                        history: character_costs[states[*index][0]].0,
                        hash: text_hash(n.hash, &w.surface),
                    };
                    arena.push(node);
                    at[dest].push(arena.len() - 1);
                }
                let capacity = if finals { params.pool } else { params.beam };
                let threshold = if exact {
                    exact_threshold[dest]
                } else {
                    capacity * 2
                };
                if at[dest].len() > threshold {
                    at[dest] = self.prune(
                        params,
                        std::mem::take(&mut at[dest]),
                        &arena,
                        finals,
                        &chars,
                    );
                    // A full set of distinct, better paths already exists, so a
                    // later path at or beyond its worst score can never survive.
                    exact_threshold[dest] = reference::FIRST_PRUNE.max(at[dest].len() * 2);
                    if !exact && at[dest].len() == capacity {
                        limits[dest] = arena[at[dest][capacity - 1]].score;
                    }
                }
            }
            if arena.len() >= next_collection.min(self.nodes) {
                self.peak_nodes = self.peak_nodes.max(arena.len());
                collect_arena(&mut arena, &mut at);
                next_collection = 200000.max(arena.len() * 2);
                if arena.len() >= self.nodes {
                    return Err(TOO_LARGE.into());
                }
            }
        }
        let ids = self.prune(
            params,
            std::mem::take(&mut at[chars.len()]),
            &arena,
            true,
            &chars,
        );
        self.diagnosis.finals = ids.len();
        let watched = self.diagnosis.watched(&ids, &arena);
        let ids = self.whole_words(ids, &arena, &chars)?;
        let whole = watched.map(|id| ids.contains(&id));
        let ids = without_lone_katakana(ids, &arena);
        if self.diagnosis.looking() {
            // Of the last search only: kana runs and a smaller beam search again.
            self.diagnosis.found = watched.map(|id| explain::Found {
                path: explain::path(&arena, id, &chars),
                whole_words: whole == Some(true),
                kept: ids.contains(&id),
            });
        }
        // After the rules, so that the ranker gets the floor of what they leave.
        let ids = self.narrowed(ids, &arena);
        let alternatives: Vec<Alternative> = ids
            .iter()
            .map(|id| Alternative {
                surface: rendered(&arena, *id),
                features: arena[*id].features,
                score: arena[*id].score,
                phrases: self.phrases(&arena, *id, chars.len()),
                words: self.paths.then(|| explain::steps(&arena, *id, &chars)),
            })
            .collect();
        let mut result: Vec<String> = alternatives
            .iter()
            .map(|a| a.surface.nfc().collect())
            .collect();
        let mut seen = HashSet::new();
        result.retain(|s| seen.insert(s.clone()));
        result.truncate(100);
        let katakana: String = reading
            .chars()
            .map(|c| {
                if ('ぁ'..='ゖ').contains(&c) {
                    char::from_u32(c as u32 + 96).unwrap()
                } else {
                    c
                }
            })
            .collect();
        for (s, slot) in [(&reading, 9), (&katakana, 99)] {
            if let Some(i) = result.iter().position(|v| v == s) {
                if i <= slot {
                    continue;
                }
                result.remove(i);
            }
            result.insert(slot.min(result.len()), s.clone());
        }
        result.truncate(limit);
        self.peak_nodes = self.peak_nodes.max(arena.len());
        self.keep(arena);
        Ok((result, alternatives))
    }
}
