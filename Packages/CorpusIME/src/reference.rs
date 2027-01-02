//! An exact search to measure the beam against, and a beam that narrows itself.
//!
//! The ordinary search keeps a fixed number of paths at each place in the
//! reading. The reference search keeps, for every state the rest of the text
//! can depend on, the best `k` distinct spellings instead: no spelling among the
//! best `k` at the end can be lost that way, so it tells what the beam loses. It
//! is for measuring and tests only, and needs far more room and time.
//!
//! The adaptive beam keeps, of the paths the fixed beam would keep, only those
//! within a margin of the best one at the same place, but always at least a
//! floor of them. A search that ends with too few candidates that way is done
//! again with the fixed beam.
//!
//! The cutoff does not make, inside the reading, a path that is more than a
//! margin above the best path already made at the same place. It works with
//! either beam, beside the fixed beam's own cutoff.
use crate::{after_digit, fast_hash::FastMap, kana, same_text, Engine, Node};

/// How exactly the search is done.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Exactness {
    /// The beam of the configuration.
    #[default]
    Beam,
    /// The best `k` distinct spellings for each state, exactly.
    Reference(usize),
    /// Every path, with nothing merged: only to check `Reference` in tests.
    #[cfg(test)]
    Every(usize),
}

/// Margins of the adaptive beam, in units of the score. None keeps the beam fixed.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Adaptive {
    /// Paths inside the reading: margin and floor.
    pub margin: Option<f64>,
    pub floor: usize,
    /// Paths at the end, which the ranker takes: margin and floor.
    pub pool_margin: Option<f64>,
    pub pool_floor: usize,
    /// Paths inside the reading that are not made at all: more than this above
    /// the best path made at the same place, once `cutoff_floor` paths have
    /// reached it. See `docs/search-cutoff.md`.
    pub cutoff: Option<f64>,
    pub cutoff_floor: usize,
}

/// Room the reference search may use before it prunes a place again.
pub const FIRST_PRUNE: usize = 8192;

/// What the rest of a path's cost depends on, besides its own score.
type State = (u16, [u32; 2], u32, u32, u8, bool);

impl Engine {
    pub(crate) fn state(&self, n: &Node, reading: &[char]) -> State {
        (
            n.right,
            n.history,
            if self.weights[4] == 0.0 { 0 } else { n.last },
            if self.weights[8] == 0.0 {
                0
            } else if let Some(model) = &self.semantic {
                model.label(n.content_last) as u32
            } else {
                n.content_last
            },
            // The word before decides a few kana costs and a digit beside a number.
            kana::after(&n.word),
            after_digit(n, reading),
        )
    }
    /// The best `k` distinct spellings of each state; at the end, of all paths.
    pub(crate) fn prune_exactly(
        &self,
        ids: Vec<usize>,
        arena: &[Node],
        finals: bool,
        k: usize,
        reading: &[char],
    ) -> Vec<usize> {
        let ordered = ordered(ids, arena);
        let mut kept: FastMap<Option<State>, usize> = FastMap::default();
        let mut spelled: FastMap<(Option<State>, u64), Vec<usize>> = FastMap::default();
        let mut output = Vec::new();
        for id in ordered {
            let n = &arena[id];
            let state = (!finals).then(|| self.state(n, reading));
            let count = kept.entry(state).or_default();
            if *count == k {
                continue;
            }
            let same = spelled.entry((state, n.hash)).or_default();
            if same.iter().any(|other| same_text(arena, *other, id)) {
                continue;
            }
            same.push(id);
            *count += 1;
            output.push(id);
        }
        output
    }
    /// The cutoff's margin and floor, where it applies: never at a search held
    /// to one spelling or in the reference.
    pub(crate) fn cutoff(&self) -> Option<(f64, usize)> {
        if self.diagnosis.held() || self.exactness != Exactness::Beam {
            return None;
        }
        self.adaptive
            .cutoff
            .map(|m| (m, self.adaptive.cutoff_floor))
    }
    /// The beam's paths at one place, cut down to the margin of the best one.
    pub(crate) fn narrowed(&self, mut ids: Vec<usize>, arena: &[Node], finals: bool) -> Vec<usize> {
        let (margin, floor) = if finals {
            (self.adaptive.pool_margin, self.adaptive.pool_floor)
        } else {
            (self.adaptive.margin, self.adaptive.floor)
        };
        let (Some(margin), Some(best)) = (margin, ids.first()) else {
            return ids;
        };
        // A search held to one spelling keeps what it has, and so does the reference.
        if self.diagnosis.held() || self.exactness != Exactness::Beam {
            return ids;
        }
        let limit = arena[*best].score + margin;
        let within = ids.iter().position(|id| arena[*id].score > limit);
        let keep = within.unwrap_or(ids.len()).max(floor).min(ids.len());
        if keep < ids.len() {
            self.narrowings.set(self.narrowings.get() + 1);
            ids.truncate(keep);
        }
        ids
    }
}

/// Every path in score order, the same way each time.
fn ordered(ids: Vec<usize>, arena: &[Node]) -> Vec<usize> {
    let mut ordered: Vec<(f64, usize)> = ids.iter().map(|id| (arena[*id].score, *id)).collect();
    ordered.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    ordered.into_iter().map(|(_, id)| id).collect()
}

/// Every path inside the reading; the best `k` distinct spellings at the end.
#[cfg(test)]
pub(crate) fn every(ids: Vec<usize>, arena: &[Node], finals: bool, k: usize) -> Vec<usize> {
    let ordered = ordered(ids, arena);
    if !finals {
        return ordered;
    }
    let mut output: Vec<usize> = Vec::new();
    for id in ordered {
        if output.len() == k {
            break;
        }
        if !output.iter().any(|other| same_text(arena, *other, id)) {
            output.push(id);
        }
    }
    output
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::tests::{fixture, weights};
    use crate::{Features, CANCELLED};
    use std::sync::atomic::Ordering;

    /// Homophones with costs and grammar that make the order hard to guess.
    pub(crate) fn lattice() -> crate::tests::Fixture {
        let mut sql = String::from("INSERT INTO lexicon VALUES ('か','可',0,0,3,0,1)");
        let words = [
            ("か", "化"),
            ("か", "科"),
            ("か", "下"),
            ("かん", "感"),
            ("かん", "缶"),
            ("かん", "間"),
            ("ん", "ン"),
            ("じ", "字"),
            ("じ", "時"),
            ("じ", "次"),
            ("んじ", "ンジ"),
            ("かんじ", "漢字"),
            ("かんじ", "感じ"),
            ("かんじ", "幹事"),
            ("じか", "時価"),
            ("じか", "直"),
            ("か", "日"),
            ("かんか", "感化"),
            ("かんか", "閑暇"),
            ("じかん", "時間"),
        ];
        for (i, (reading, surface)) in words.iter().enumerate() {
            sql += &format!(
                ",('{reading}','{surface}',{},{},{},{},{})",
                i % 2,
                (i / 2) % 2,
                (i * 7 % 11) as f64 * 0.7,
                (i % 3) as f64 * 0.3,
                i + 2
            );
        }
        fixture(&(sql + ";"))
    }
    fn mixed() -> Features {
        // Negative weights too: a later word can make a path cheaper again.
        [1.0, 1.0, 1.0, 0.0, 0.0, 0.3, -0.8, 0.0, 0.0]
    }
    fn best(e: &mut Engine, reading: &str, exactness: Exactness) -> Vec<(String, f64)> {
        e.exactness = exactness;
        let found = e.candidate_paths(reading, 100).unwrap().1;
        e.exactness = Exactness::Beam;
        found.into_iter().map(|a| (a.surface, a.score)).collect()
    }
    fn same(a: &[(String, f64)], b: &[(String, f64)]) -> bool {
        a.len() == b.len()
            && a.iter()
                .zip(b)
                .all(|(x, y)| x.0 == y.0 && (x.1 - y.1).abs() < 1e-9)
    }

    #[test]
    fn the_reference_finds_what_every_path_finds() {
        let f = lattice();
        for w in [weights(), mixed()] {
            let mut e = Engine::open(&f.path, w, 32, 100).unwrap();
            for reading in [
                "かんじ",
                "かんじかん",
                "じかんかんじ",
                "かかんじか",
                "かんかんじかんか",
                "かんかんじかんかんじ",
            ] {
                for k in [1, 3, 10, 40, 100] {
                    let every = best(&mut e, reading, Exactness::Every(k));
                    let reference = best(&mut e, reading, Exactness::Reference(k));
                    assert!(
                        same(&every, &reference),
                        "{reading} {k}\n{every:?}\n{reference:?}"
                    );
                    assert!(every.len() <= k);
                }
            }
        }
    }

    #[test]
    fn the_reference_finds_more_than_a_narrow_beam_and_never_less() {
        let f = lattice();
        let mut e = Engine::open(&f.path, mixed(), 32, 100).unwrap();
        let reading = "かんかんじかんかんじかんか";
        let reference = best(&mut e, reading, Exactness::Reference(100));
        let beam = best(&mut e, reading, Exactness::Beam);
        // The beam's best can only be as good as the exact best.
        assert!(reference[0].1 <= beam[0].1 + 1e-9);
        for (surface, score) in &reference {
            if let Some((_, found)) = beam.iter().find(|(s, _)| s == surface) {
                assert!(*found >= score - 1e-9);
            }
        }
        // This beam is narrow enough to lose some of the best 100, and the
        // reference is what tells it.
        let lost = reference
            .iter()
            .filter(|(s, _)| !beam.iter().any(|(b, _)| b == s));
        assert!(lost.count() > 0);
    }

    #[test]
    fn the_adaptive_beam_keeps_the_exact_best_and_is_the_same_each_time() {
        let f = lattice();
        let mut e = Engine::open(&f.path, mixed(), 32, 100).unwrap();
        e.adaptive = Adaptive {
            margin: Some(6.0),
            floor: 4,
            pool_margin: Some(12.0),
            pool_floor: 100,
            ..Adaptive::default()
        };
        for reading in [
            "かんじ",
            "かんじかん",
            "じかんかんじ",
            "かんかんじかんかんじかんか",
        ] {
            let reference = best(&mut e, reading, Exactness::Reference(1));
            let first = best(&mut e, reading, Exactness::Beam);
            assert_eq!(first[0].0, reference[0].0, "{reading}");
            assert!((first[0].1 - reference[0].1).abs() < 1e-9);
            assert!(same(&first, &best(&mut e, reading, Exactness::Beam)));
        }
        // A narrower beam does fewer paths; with no margin it is the fixed beam.
        let narrowed = e.candidates("かんかんじかんかんじかんか", 100).unwrap().0;
        assert!(e.narrowings.get() > 0);
        e.adaptive = Adaptive::default();
        let fixed = e.candidates("かんかんじかんかんじかんか", 100).unwrap().0;
        assert_eq!(e.narrowings.get(), 0);
        assert_eq!(narrowed[0], fixed[0]);
    }

    #[test]
    fn the_cutoff_keeps_the_exact_best_and_is_off_where_it_must_be() {
        let f = lattice();
        let mut e = Engine::open(&f.path, mixed(), 32, 100).unwrap();
        let long = "かんかんじかんかんじかんか";
        let readings = ["かんじ", "かんじかん", "じかんかんじ", long];
        let fixed: Vec<_> = readings
            .iter()
            .map(|r| best(&mut e, r, Exactness::Beam))
            .collect();
        let exact: Vec<_> = readings
            .iter()
            .map(|r| best(&mut e, r, Exactness::Reference(100)))
            .collect();
        let cutoff = |margin, floor| Adaptive {
            cutoff: Some(margin),
            cutoff_floor: floor,
            ..Adaptive::default()
        };
        // A margin wider than any difference, or a floor never reached, changes nothing.
        for adaptive in [cutoff(1000.0, 1), cutoff(0.0, 8192)] {
            e.adaptive = adaptive;
            for (reading, fixed) in readings.iter().zip(&fixed) {
                assert!(same(fixed, &best(&mut e, reading, Exactness::Beam)));
            }
        }
        // A narrow one keeps the exact best, the same way each time, and makes fewer paths.
        e.adaptive = cutoff(2.0, 2);
        for (reading, exact) in readings.iter().zip(&exact) {
            let first = best(&mut e, reading, Exactness::Beam);
            assert_eq!(first[0].0, exact[0].0, "{reading}");
            assert!((first[0].1 - exact[0].1).abs() < 1e-9);
            assert!(same(&first, &best(&mut e, reading, Exactness::Beam)));
        }
        e.adaptive.pool_floor = 1;
        e.peak_nodes = 0;
        e.candidates(long, 100).unwrap();
        assert!(e.narrowings.get() > 0);
        let cut = e.peak_nodes;
        e.adaptive = Adaptive::default();
        e.peak_nodes = 0;
        e.candidates(long, 100).unwrap();
        assert_eq!(e.narrowings.get(), 0);
        assert!(cut < e.peak_nodes, "{cut} {}", e.peak_nodes);
        // The reference never cuts: it is what the cutoff is measured against.
        e.adaptive = cutoff(0.0, 1);
        for (reading, exact) in readings.iter().zip(&exact) {
            assert!(same(
                exact,
                &best(&mut e, reading, Exactness::Reference(100))
            ));
        }
    }

    #[test]
    fn too_few_candidates_search_again_with_the_fixed_beam() {
        let f = lattice();
        let mut e = Engine::open(&f.path, mixed(), 32, 100).unwrap();
        let fixed = e.candidate_paths("かんじかん", 100).unwrap().1;
        // Nothing but the best path inside the reading, so the end is short.
        e.adaptive = Adaptive {
            margin: Some(0.0),
            floor: 1,
            pool_margin: None,
            pool_floor: 100,
            ..Adaptive::default()
        };
        let again = e.candidate_paths("かんじかん", 100).unwrap().1;
        assert!(e.widened);
        let surfaces =
            |a: &[crate::Alternative]| a.iter().map(|a| a.surface.clone()).collect::<Vec<_>>();
        assert_eq!(surfaces(&again), surfaces(&fixed));
    }

    #[test]
    fn the_reference_stops_when_given_up_and_says_when_it_runs_out_of_room() {
        let f = lattice();
        let mut e = Engine::open(&f.path, mixed(), 32, 100).unwrap();
        e.exactness = Exactness::Reference(100);
        e.request = 3;
        e.given_up.store(3, Ordering::Relaxed);
        assert_eq!(e.candidates("かんじかん", 100).err().unwrap(), CANCELLED);
        e.request = 4;
        assert!(e.candidates("かんじかん", 100).is_ok());
        // Out of room, the reference says so instead of answering with a smaller beam.
        e.nodes = 10;
        assert_eq!(
            e.candidates(&"かんじ".repeat(30), 100).err().unwrap(),
            crate::TOO_LARGE
        );
        assert!(!e.diagnosis.reduced);
    }
}
