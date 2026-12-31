//! Small corrections to what single dictionary words cost (`docs/local-costs.md`).
//!
//! The ranking adds the numbers of a path with weights that are the same for every
//! word, so it cannot say that one spelling of a reading is usually meant where
//! another is about as cheap. This learns one correction for a few dictionary words,
//! each known by its reading, spelling and left context. The search adds it to the
//! word's lexical cost (`CorpusIME/src/local_costs.rs`).
//!
//! The loss is the negative log of the share of the right spellings in a softmax over
//! the candidates of the search (CRF-like over a fixed pool). Each right spelling is
//! one path, the best the search found for it, so the many paths of an answer count
//! as one. Nothing is learned for a word unless it tells right from wrong candidates
//! in enough sentences. Corrections are pulled to zero (L1 and L2) and capped.
use crate::Result;
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap};

pub type Word = (String, String, u16);

/// What the search finds for a sentence, as `local-costs-pools` writes it.
#[derive(Clone, Deserialize)]
pub struct Sentence {
    /// The weight of the lexical cost for a reading of this length.
    pub w0: f64,
    /// The cost before any correction, the spelling, and the words of the dictionary.
    pub candidates: Vec<(f64, String, Vec<Word>)>,
    pub right: Vec<usize>,
}

/// Words by number, in the order in which they were met.
#[derive(Default)]
pub struct Vocabulary {
    numbers: HashMap<Word, usize>,
}

impl Vocabulary {
    pub fn len(&self) -> usize {
        self.numbers.len()
    }
    pub fn is_empty(&self) -> bool {
        self.numbers.is_empty()
    }
    pub fn words(&self) -> impl Iterator<Item = (&Word, usize)> {
        self.numbers.iter().map(|(word, number)| (word, *number))
    }
}

struct Candidate {
    base: f64,
    /// The weight of what is added.
    scale: f64,
    sentence: usize,
    right: bool,
    surface: String,
    /// Where its words begin in `Pools::words`.
    words: usize,
}

/// Fixed pools in one list: the candidates of one sentence stand together.
pub struct Pools {
    candidates: Vec<Candidate>,
    words: Vec<usize>,
    /// Where each sentence begins, and the end.
    starts: Vec<usize>,
}

impl Pools {
    /// Sentences whose answer the search did not find are left out. With GROW, words
    /// that are not in the vocabulary yet are put there, and passed over otherwise.
    pub fn new(sentences: Vec<Sentence>, vocabulary: &mut Vocabulary, grow: bool) -> Self {
        let mut pools = Self {
            candidates: Vec::new(),
            words: Vec::new(),
            starts: vec![0],
        };
        let found = sentences.into_iter().filter(|s| !s.right.is_empty());
        for (sentence, found) in found.enumerate() {
            for (at, (base, surface, words)) in found.candidates.into_iter().enumerate() {
                pools.candidates.push(Candidate {
                    base,
                    scale: found.w0,
                    sentence,
                    right: found.right.contains(&at),
                    surface,
                    words: pools.words.len(),
                });
                for word in words {
                    let next = vocabulary.numbers.len();
                    let known = match grow {
                        true => Some(*vocabulary.numbers.entry(word).or_insert(next)),
                        false => vocabulary.numbers.get(&word).copied(),
                    };
                    pools.words.extend(known);
                }
            }
            pools.starts.push(pools.candidates.len());
        }
        pools
    }

    pub fn sentences(&self) -> usize {
        self.starts.len() - 1
    }

    /// The words of the candidate at a place.
    fn words(&self, at: usize) -> &[usize] {
        let end = self.candidates.get(at + 1).map(|next| next.words);
        &self.words[self.candidates[at].words..end.unwrap_or(self.words.len())]
    }

    fn costs(&self, corrections: &[f64]) -> Vec<f64> {
        let cost = |(at, candidate): (usize, &Candidate)| {
            let added: f64 = self.words(at).iter().map(|word| corrections[*word]).sum();
            candidate.base + candidate.scale * added
        };
        self.candidates.iter().enumerate().map(cost).collect()
    }

    /// How many sentences have a right spelling first; ties by spelling, as in the
    /// ranking.
    pub fn first(&self, corrections: &[f64]) -> usize {
        let costs = self.costs(corrections);
        let right = |ends: &&[usize]| {
            let best = (ends[0]..ends[1]).min_by(|a, b| {
                let spelling = |at: &usize| &self.candidates[*at].surface;
                let order = costs[*a].total_cmp(&costs[*b]);
                order.then_with(|| spelling(a).cmp(spelling(b)))
            });
            best.is_some_and(|at| self.candidates[at].right)
        };
        self.starts.windows(2).filter(right).count()
    }

    /// How the loss changes with each correction, and the loss.
    pub fn slope(&self, corrections: &[f64], temperature: f64) -> (f64, Vec<f64>) {
        let mut scores = self.costs(corrections);
        scores
            .iter_mut()
            .for_each(|cost| *cost = -*cost / temperature);
        let mut top = vec![f64::NEG_INFINITY; self.sentences()];
        for (score, candidate) in scores.iter().zip(&self.candidates) {
            top[candidate.sentence] = top[candidate.sentence].max(*score);
        }
        // How likely each is next to the best of its sentence: of all, and of the right.
        let (mut all, mut good) = (vec![0.0; top.len()], vec![0.0; top.len()]);
        for (score, candidate) in scores.iter_mut().zip(&self.candidates) {
            *score = (*score - top[candidate.sentence]).exp();
            all[candidate.sentence] += *score;
            good[candidate.sentence] += if candidate.right { *score } else { 0.0 };
        }
        let mut slope = vec![0.0; corrections.len()];
        for (at, (likely, candidate)) in scores.iter().zip(&self.candidates).enumerate() {
            let mut share = likely / all[candidate.sentence];
            if candidate.right {
                share -= likely / good[candidate.sentence];
            }
            let each = -share * candidate.scale / temperature;
            for word in self.words(at) {
                slope[*word] += each;
            }
        }
        let loss = all
            .iter()
            .zip(&good)
            .map(|(all, good)| all.ln() - good.ln());
        (loss.sum(), slope)
    }

    /// In how many sentences each word is in the cheapest right candidate or the
    /// cheapest wrong one, but not in both: only those can be learned.
    pub fn support(&self, size: usize) -> Vec<usize> {
        let mut counts = vec![0; size];
        for ends in self.starts.windows(2) {
            let cheapest = |right: bool| {
                let places = (ends[0]..ends[1]).filter(|at| self.candidates[*at].right == right);
                let place = places.min_by(|a, b| {
                    let base = |at: &usize| self.candidates[*at].base;
                    base(a).total_cmp(&base(b))
                });
                place.map(|at| self.words(at).iter().copied().collect::<BTreeSet<_>>())
            };
            if let (Some(right), Some(wrong)) = (cheapest(true), cheapest(false)) {
                for word in right.symmetric_difference(&wrong) {
                    counts[*word] += 1;
                }
            }
        }
        counts
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub temperature: f64,
    pub l1: f64,
    pub l2: f64,
    /// The largest correction.
    pub cap: f64,
    /// The fewest sentences that a word has to decide.
    pub support: usize,
    pub steps: usize,
    pub rate: f64,
}

/// Adam: a step, then the L1 pull to zero, then the cap. SUPPORT is that of the pools.
pub fn fit(pools: &Pools, support: &[usize], settings: Settings) -> Result<Vec<f64>> {
    let Settings { rate, cap, .. } = settings;
    // The moments of the slope, and the correction; only of words that may be learned.
    let mut moments = vec![(0.0, 0.0); support.len()];
    let mut corrections = vec![0.0; support.len()];
    for step in 1..=settings.steps {
        let (loss, slope) = pools.slope(&corrections, settings.temperature);
        if !loss.is_finite() {
            return Err("A right answer is out of reach: use a higher temperature".into());
        }
        let (one, two) = (
            1.0 - 0.9f64.powf(step as f64),
            1.0 - 0.999f64.powf(step as f64),
        );
        for (word, value) in corrections.iter_mut().enumerate() {
            if support[word] < settings.support {
                continue;
            }
            let slope = slope[word] / pools.sentences() as f64 + settings.l2 * *value;
            let (mean, square) = &mut moments[word];
            *mean = 0.9 * *mean + 0.1 * slope;
            *square = 0.999 * *square + 0.001 * (slope * slope);
            let moved = *value - rate * (*mean / one) / ((*square / two).sqrt() + 1e-8);
            let pulled = (moved.abs() - rate * settings.l1).max(0.0).copysign(moved);
            *value = pulled.clamp(-cap, cap);
        }
    }
    Ok(corrections)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: Settings = Settings {
        temperature: 1.0,
        l1: 0.0,
        l2: 0.0,
        cap: 3.0,
        support: 1,
        steps: 100,
        rate: 0.05,
    };

    fn word(text: &str) -> Word {
        (text.into(), text.into(), 5)
    }

    fn sentence(candidates: &[(f64, &str, &[&str])], right: &[usize], w0: f64) -> Sentence {
        let candidate = |(cost, surface, words): &(f64, &str, &[&str])| {
            let words = words.iter().map(|text| word(text)).collect();
            (*cost, surface.to_string(), words)
        };
        Sentence {
            w0,
            candidates: candidates.iter().map(candidate).collect(),
            right: right.to_vec(),
        }
    }

    fn pools(sentences: Vec<Sentence>) -> (Pools, Vocabulary) {
        let mut vocabulary = Vocabulary::default();
        let pools = Pools::new(sentences, &mut vocabulary, true);
        (pools, vocabulary)
    }

    fn learned(pools: &Pools, vocabulary: &Vocabulary, settings: Settings) -> Vec<f64> {
        fit(pools, &pools.support(vocabulary.len()), settings).unwrap()
    }

    #[test]
    fn a_spelling_that_loses_again_and_again_gets_cheaper_and_is_capped() {
        let one = sentence(
            &[
                (10.0, "下さい", &["下さい"]),
                (10.5, "ください", &["ください"]),
            ],
            &[1],
            0.5,
        );
        let (pools, vocabulary) = pools(vec![one.clone(), one.clone(), one]);
        assert_eq!(pools.first(&[0.0; 2]), 0);
        assert_eq!(pools.support(2), [3, 3]);
        let settings = Settings {
            cap: 0.8,
            support: 2,
            steps: 300,
            ..SETTINGS
        };
        let costs = learned(&pools, &vocabulary, settings);
        assert_eq!(pools.first(&costs), 3);
        assert!(costs.iter().all(|cost| cost.abs() <= 0.8));
        // The lexical weight of the ranking scales what a correction does.
        let [kanji, kana] =
            ["下さい", "ください"].map(|text| costs[vocabulary.numbers[&word(text)]]);
        assert_eq!(
            pools.costs(&costs)[..2],
            [10.0 + 0.5 * kanji, 10.5 + 0.5 * kana]
        );
    }

    #[test]
    fn too_little_support_or_no_answer_learns_nothing() {
        let found: [(f64, &str, &[&str]); 2] = [(1.0, "亜", &["亜"]), (2.0, "阿", &["阿"])];
        let sentences = vec![sentence(&found, &[1], 1.0), sentence(&found, &[], 1.0)];
        let (pools, vocabulary) = pools(sentences);
        assert_eq!(pools.sentences(), 1);
        let settings = Settings {
            support: 2,
            ..SETTINGS
        };
        assert_eq!(learned(&pools, &vocabulary, settings), [0.0; 2]);
    }

    #[test]
    fn words_that_are_on_every_candidate_do_not_move() {
        let one = sentence(
            &[(1.0, "亜は", &["亜", "は"]), (1.2, "阿は", &["阿", "は"])],
            &[1],
            1.0,
        );
        let (pools, vocabulary) = pools(vec![one.clone(), one]);
        let costs = learned(&pools, &vocabulary, SETTINGS);
        let cost = |text: &str| costs[vocabulary.numbers[&word(text)]];
        assert_eq!(cost("は"), 0.0);
        assert!(cost("亜") > 0.0 && cost("阿") < 0.0);
        // Words that training did not meet are passed over.
        let other = sentence(
            &[(1.0, "亜", &["亜", "伊"]), (1.0, "阿", &["阿"])],
            &[1],
            1.0,
        );
        let mut vocabulary = vocabulary;
        let other = Pools::new(vec![other], &mut vocabulary, false);
        assert_eq!((vocabulary.len(), other.first(&costs)), (3, 1));
    }

    #[test]
    fn the_slope_is_that_of_the_loss() {
        let one = sentence(
            &[
                (1.0, "a", &["x", "y"]),
                (1.4, "b", &["x", "z", "z"]),
                (0.7, "c", &["y"]),
            ],
            &[0, 1],
            0.6,
        );
        let two = sentence(&[(2.0, "d", &["z"]), (1.0, "e", &["y", "x"])], &[0], 1.5);
        let (pools, _) = pools(vec![one, two]);
        let costs = [0.3, -0.2, 0.5];
        let (_, slope) = pools.slope(&costs, 2.0);
        for at in 0..3 {
            let moved = |by: f64| {
                let mut costs = costs;
                costs[at] += by;
                pools.slope(&costs, 2.0).0
            };
            let measured = (moved(1e-5) - moved(-1e-5)) / 2e-5;
            assert!(
                (slope[at] - measured).abs() < 1e-8,
                "{at}: {} {measured}",
                slope[at]
            );
        }
    }

    /// What `train_local_costs.py` learned from made-up pools.
    #[test]
    fn a_fit_is_that_of_python() {
        let found = include_str!("../../../Tests/Fixtures/trainer/ranking.json");
        let found: serde_json::Value = serde_json::from_str(found).unwrap();
        let found = &found["local costs"];
        let sentences: Vec<Sentence> = serde_json::from_value(found["sentences"].clone()).unwrap();
        let (pools, vocabulary) = pools(sentences);
        let support = pools.support(vocabulary.len());
        let number = |name: &str| found["settings"][name].as_f64().unwrap();
        let settings = Settings {
            temperature: number("temperature"),
            l1: number("l1"),
            l2: number("l2"),
            cap: number("cap"),
            support: number("support") as usize,
            steps: number("steps") as usize,
            rate: number("rate"),
        };
        let costs = fit(&pools, &support, settings).unwrap();
        let words: Vec<(String, String, u16, f64)> =
            serde_json::from_value(found["words"].clone()).unwrap();
        assert_eq!(words.len(), vocabulary.len());
        for (reading, surface, left, wanted) in words {
            let got = costs[vocabulary.numbers[&(reading, surface, left)]];
            assert!((got - wanted).abs() < 1e-9, "{got} {wanted}");
        }
        assert_eq!(serde_json::json!(support), found["support"]);
        let first = [pools.first(&vec![0.0; costs.len()]), pools.first(&costs)];
        assert_eq!(serde_json::json!(first), found["first"]);
    }

    #[test]
    fn an_answer_out_of_reach_is_an_error_and_no_table() {
        let far = sentence(&[(0.0, "亜", &["亜"]), (9e3, "阿", &["阿"])], &[1], 1.0);
        let (pools, vocabulary) = pools(vec![far]);
        assert!(fit(&pools, &pools.support(vocabulary.len()), SETTINGS).is_err());
    }
}
