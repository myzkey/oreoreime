//! What a candidate changes of the first one, in numbers that do not grow with
//! the length of the reading: v1 counted over whole sentences, and doubted half
//! of the right spellings of long ones (docs/validity-analysis.md).
use super::super::features::{kind, typed, Kind, Tools, SAID};
use super::super::{Result, ValidityError};
use crate::{models::WordModel, python::hiragana};
use std::path::Path;

/// Fields of UniDic.
const PART_OF_SPEECH: usize = 0;
const LEMMA: usize = 7;
/// The numbers that the search gives each path.
pub const SEARCHED: usize = 9;
/// From this many kana on, a word that is cut was probably one word.
const LONG: usize = 3;

pub const COUNT: usize = 51;
/// The order of the model's inputs. `d_` is held against the first candidate, and
/// `new_` is about the words that the first one does not have.
pub const NAMES: [&str; COUNT] = [
    "logrank",
    "readok",
    "first_readok",
    "minlog",
    "meanlog",
    "pairs",
    "kanji",
    "kana",
    "words_per_char",
    "switches_per_char",
    "d_minlog",
    "d_meanlog",
    "d_pairs",
    "d_words",
    "d_single",
    "d_katakana",
    "d_unknown",
    "d_switches",
    "d_chars",
    "same_first",
    "same_higher",
    "new_share",
    "new_words",
    "new_minlog",
    "new_meanlog",
    "d_new_minlog",
    "d_new_meanlog",
    "new_unknown",
    "new_single",
    "new_katakana",
    "new_kana_switches",
    "new_lone_pairs",
    "d_new_lone_pairs",
    "new_found_pairs",
    "cut_words",
    "cut_to_single",
    "new_phrases",
    "lost_phrases",
    "neural",
    "neural_per_char",
    "lexical",
    "connection",
    "spelling",
    "characters",
    "words_lm",
    "search_words",
    "search_unknown",
    "content_lm",
    "new_script_pieces",
    "d_local_words",
    "d_local_content",
];
/// Features that came after models were trained: a model may lack them (#137).
pub const LATER: [&str; 3] = ["new_script_pieces", "d_local_words", "d_local_content"];

/// Where `name` is in `NAMES`; wrong names do not compile when used in a constant.
const fn place(name: &str) -> usize {
    let (name, mut at) = (name.as_bytes(), 0);
    while at < COUNT {
        let other = NAMES[at].as_bytes();
        let mut same = other.len() == name.len();
        let mut i = 0;
        while same && i < name.len() {
            same = other[i] == name[i];
            i += 1;
        }
        if same {
            return at;
        }
        at += 1;
    }
    panic!("no such feature")
}

struct Word {
    surface: String,
    /// 0 if it is not known.
    id: u32,
    log: f64,
    unknown: bool,
    /// One kanji by itself.
    single: bool,
    katakana: bool,
    /// Equal for spellings of the same word.
    lemma: String,
    /// Kana that it reads.
    kana: usize,
    /// A particle or an auxiliary verb, which leans on the word before.
    leans: bool,
    /// What the model of content words has: not a particle, an auxiliary verb,
    /// a suffix or a symbol.
    content: bool,
}

/// One spelling, taken apart.
pub struct Spelled {
    words: Vec<Word>,
    kinds: Vec<Kind>,
    /// Whether each word was ever found before the next. None if either is unknown.
    pairs: Vec<Option<bool>>,
    /// It reads as what was typed, so the words' places in the reading are known.
    fits: bool,
}

pub fn spelled(tools: &mut Tools, reading: &str, surface: &str) -> Result<Spelled> {
    let tokens = tools.analyser.analyse(surface, &mut tools.lattice)?;
    let mut words = Vec::with_capacity(tokens.len());
    let mut said = String::new();
    for token in &tokens {
        let piece = &surface[token.start..token.end];
        let features = tools.analyser.features(token)?;
        let field = |at: usize| match features.get(at).map(String::as_str) {
            None | Some("*" | "") => None,
            found => found,
        };
        let kana = field(SAID).unwrap_or(piece);
        said += kana;
        let id = tools.lexicon.known(piece);
        let mut characters = piece.chars();
        let alone = characters.next().filter(|_| characters.next().is_none());
        let part = features.get(PART_OF_SPEECH).map(String::as_str);
        words.push(Word {
            content: !matches!(
                part,
                Some("助詞" | "助動詞" | "接尾辞" | "補助記号" | "記号" | "空白")
            ),
            id,
            log: tools.lexicon.log(id),
            unknown: token.unknown || id == 0,
            single: alone.is_some_and(|c| kind(c) == Kind::Kanji),
            katakana: piece.chars().all(|c| kind(c) == Kind::Katakana),
            lemma: match field(LEMMA) {
                Some(lemma) => format!("{}\t{lemma}", features[PART_OF_SPEECH]),
                None => piece.to_owned(),
            },
            kana: kana.chars().count(),
            leans: matches!(
                features.get(PART_OF_SPEECH).map(String::as_str),
                Some("助詞" | "助動詞")
            ),
            surface: piece.to_owned(),
        });
    }
    let said = hiragana(&said);
    let pair = |two: &[Word]| {
        let known = two[0].id != 0 && two[1].id != 0;
        known.then(|| tools.lexicon.pair(two[0].id, two[1].id))
    };
    Ok(Spelled {
        pairs: words.windows(2).map(pair).collect(),
        kinds: surface.chars().map(kind).collect(),
        fits: said == reading || said == typed(reading),
        words,
    })
}

fn is_kana_switch(two: &[Kind]) -> bool {
    matches!(
        two,
        [Kind::Hiragana, Kind::Katakana] | [Kind::Katakana, Kind::Hiragana]
    )
}

fn least(values: impl Iterator<Item = f64>) -> f64 {
    let least = values.fold(f64::INFINITY, f64::min);
    if least.is_finite() {
        least
    } else {
        0.0
    }
}
fn mean(values: impl ExactSizeIterator<Item = f64>) -> f64 {
    let count = values.len().max(1) as f64;
    values.sum::<f64>() / count
}

impl Spelled {
    /// Whether these are the same words, however they are written.
    pub fn same_words(&self, other: &Self) -> bool {
        let lemmas = |s: &Self| s.words.iter().map(|w| w.lemma.clone()).collect::<Vec<_>>();
        self.words.len() == other.words.len() && lemmas(self) == lemmas(other)
    }
    fn chars(&self) -> usize {
        self.kinds.len()
    }
    fn minlog(&self) -> f64 {
        least(self.words.iter().map(|w| w.log))
    }
    fn meanlog(&self) -> f64 {
        mean(self.words.iter().map(|w| w.log))
    }
    /// How many of the pairs of known words were found; all when there is none.
    fn paired(&self) -> f64 {
        let known: Vec<bool> = self.pairs.iter().copied().flatten().collect();
        if known.is_empty() {
            return 1.0;
        }
        mean(known.into_iter().map(f64::from))
    }
    fn count(&self, wanted: impl Fn(&Word) -> bool) -> f64 {
        self.words.iter().filter(|w| wanted(w)).count() as f64
    }
    fn switches(&self) -> f64 {
        self.kinds.windows(2).filter(|k| k[0] != k[1]).count() as f64
    }
    fn share(&self, wanted: Kind) -> f64 {
        mean(self.kinds.iter().map(|k| f64::from(*k == wanted)))
    }
    /// Where each word ends in the reading.
    fn ends(&self) -> Vec<usize> {
        let mut end = 0;
        let ends = self.words.iter().map(|word| {
            end += word.kana;
            end
        });
        ends.collect()
    }
}

/// The words that only one of the two has, for each: what is left of them beside
/// the longest row of words that both have.
fn changed(a: &[Word], b: &[Word]) -> (Vec<bool>, Vec<bool>) {
    let (mut in_a, mut in_b) = (vec![true; a.len()], vec![true; b.len()]);
    let same = |i: usize, j: usize| a[i].surface == b[j].surface;
    let shorter = a.len().min(b.len());
    let start = (0..shorter).take_while(|i| same(*i, *i)).count();
    let end = (0..shorter - start)
        .take_while(|i| same(a.len() - 1 - i, b.len() - 1 - i))
        .count();
    in_a[..start].fill(false);
    in_b[..start].fill(false);
    let (a_end, b_end) = (a.len() - end, b.len() - end);
    in_a[a_end..].fill(false);
    in_b[b_end..].fill(false);
    let width = b_end - start + 1;
    // For what is left from (i, j) on, how many words both have.
    let mut common = vec![0u32; (a_end - start + 1) * width];
    let at = |i: usize, j: usize| (i - start) * width + (j - start);
    for i in (start..a_end).rev() {
        for j in (start..b_end).rev() {
            common[at(i, j)] = if same(i, j) {
                common[at(i + 1, j + 1)] + 1
            } else {
                common[at(i + 1, j)].max(common[at(i, j + 1)])
            };
        }
    }
    let (mut i, mut j) = (start, start);
    while i < a_end && j < b_end {
        if same(i, j) {
            (in_a[i], in_b[j]) = (false, false);
            (i, j) = (i + 1, j + 1);
        } else if common[at(i + 1, j)] >= common[at(i, j + 1)] {
            i += 1;
        } else {
            j += 1;
        }
    }
    (in_a, in_b)
}

/// What one spelling has that the other has not.
#[derive(Default)]
struct New {
    words: f64,
    chars: f64,
    minlog: f64,
    meanlog: f64,
    unknown: f64,
    single: f64,
    katakana: f64,
    kana_switches: f64,
    /// Pairs with one of these words, never found and found.
    lone_pairs: f64,
    found_pairs: f64,
}
impl New {
    fn of(spelled: &Spelled, is_new: &[bool]) -> Self {
        let words: Vec<&Word> = (spelled.words.iter().zip(is_new))
            .filter_map(|(word, new)| new.then_some(word))
            .collect();
        let count = |wanted: &dyn Fn(&Word) -> bool| words.iter().filter(|w| wanted(w)).count();
        let beside = |i: usize| is_new[i] || is_new[i + 1];
        let pairs = |wanted: bool| {
            let pairs = spelled.pairs.iter().enumerate();
            let pairs = pairs.filter(|(i, found)| **found == Some(wanted) && beside(*i));
            pairs.count() as f64
        };
        // From the character before each word to the first one after it.
        let (mut start, mut switches) = (0, 0);
        let mut counted = 0;
        for (word, new) in spelled.words.iter().zip(is_new) {
            let end = start + word.surface.chars().count();
            if *new {
                let from = start.saturating_sub(1).max(counted);
                let to = (end + 1).min(spelled.kinds.len());
                if let Some(kinds) = spelled.kinds.get(from..to) {
                    switches += kinds.windows(2).filter(|two| is_kana_switch(two)).count();
                }
                counted = to.saturating_sub(1);
            }
            start = end;
        }
        Self {
            words: words.len() as f64,
            chars: words
                .iter()
                .map(|w| w.surface.chars().count())
                .sum::<usize>() as f64,
            minlog: least(words.iter().map(|w| w.log)),
            meanlog: mean(words.iter().map(|w| w.log)),
            unknown: count(&|w| w.unknown) as f64,
            single: count(&|w| w.single) as f64,
            katakana: count(&|w| w.katakana) as f64,
            kana_switches: switches as f64,
            lone_pairs: pairs(false),
            found_pairs: pairs(true),
        }
    }
}

/// Words of the first candidate that this one cuts, and how many of them have a
/// single kanji in their place. Nothing when either does not read as typed: then
/// nobody knows where its words are.
fn cuts(own: &Spelled, first: &Spelled) -> (f64, f64) {
    if !own.fits || !first.fits {
        return (0.0, 0.0);
    }
    let (ends, mut start) = (own.ends(), 0);
    let (mut cut, mut single) = (0.0, 0.0);
    for (word, end) in first.words.iter().zip(first.ends()) {
        let inside = |at: &usize| start < *at && *at < end;
        if word.kana >= LONG && ends.iter().any(inside) {
            cut += 1.0;
            let mut from = 0;
            let touches = own.words.iter().zip(&ends).any(|(word, to)| {
                let over = from < end && *to > start;
                from = *to;
                over && word.single
            });
            single += f64::from(touches);
        }
        start = end;
    }
    (cut, single)
}

/// Which of the scripts of words a character is in, if any.
fn script(c: Option<char>) -> Option<Kind> {
    let kind = kind(c?);
    matches!(kind, Kind::Kanji | Kind::Hiragana | Kind::Katakana).then_some(kind)
}

/// Whether two words side by side switch scripts, and not to a particle or an
/// auxiliary verb in kana.
fn switches(two: &[Word]) -> bool {
    let (a, b) = (&two[0], &two[1]);
    let (left, right) = (
        script(a.surface.chars().last()),
        script(b.surface.chars().next()),
    );
    let (Some(left), Some(right)) = (left, right) else {
        return false;
    };
    let kana = |kind: Kind| kind != Kind::Kanji;
    let leans = (kana(left) && a.leans) || (kana(right) && b.leans);
    left != right && !leans
}

/// The share of the characters that are in pieces of a word: words of this one
/// that meet inside a word of two kana or more of the first candidate, in scripts
/// that switch there between kanji and kana, or hiragana and katakana, as in 年ない
/// for 年内 and ブッ法 for 仏法. A particle or an auxiliary verb in kana is a word of
/// its own (家で for 家出), and no piece. Nothing when either does not read as typed.
fn script_pieces(own: &Spelled, first: &Spelled) -> f64 {
    if !own.fits || !first.fits {
        return 0.0;
    }
    // Where the words of the first that have two kana or more begin and end.
    let mut start = 0;
    let mut inside = Vec::new();
    for (word, end) in first.words.iter().zip(first.ends()) {
        if word.kana >= 2 {
            inside.push(start + 1..end);
        }
        start = end;
    }
    let ends = own.ends();
    let mut pieces = vec![false; own.words.len()];
    for at in 0..own.words.len().saturating_sub(1) {
        let within = inside.iter().any(|range| range.contains(&ends[at]));
        if within && switches(&own.words[at..at + 2]) {
            pieces[at] = true;
            pieces[at + 1] = true;
        }
    }
    let chars = |word: &Word| word.surface.chars().count();
    let words = own.words.iter().zip(pieces);
    let count: usize = words
        .filter(|(_, piece)| *piece)
        .map(|(w, _)| chars(w))
        .sum();
    count as f64 / own.chars().max(1) as f64
}

/// Where phrases of A end and none of B does.
fn phrases_only_in(a: &[(usize, String)], b: &[(usize, String)]) -> f64 {
    let ends = |phrases: &[(usize, String)]| {
        let mut end = 0;
        let ends = phrases.iter().map(|(kana, _)| {
            end += kana;
            end
        });
        ends.collect::<Vec<usize>>()
    };
    let b = ends(b);
    ends(a).iter().filter(|end| !b.contains(end)).count() as f64
}

/// The everyday word models that the search scores paths with: of all words, and
/// of content words only. Their words are the lexicon's.
pub struct Associations {
    words: WordModel,
    content: WordModel,
    /// Found this many times fewer: 1 for sentences that the models learned from,
    /// so that they say what the other sentences say.
    less: f64,
}

impl Associations {
    pub fn open(words: &Path, content: &Path) -> Result<Self> {
        let open = |path: &Path, what: &str| {
            WordModel::open(path).map_err(|e| ValidityError::Corrupt(format!("{what}: {e}")))
        };
        Ok(Self {
            words: open(words, "word model")?,
            content: open(content, "content word model")?,
            less: 0.0,
        })
    }
    /// The same for sentences that the models learned from.
    pub fn held(mut self) -> Self {
        self.less = 1.0;
        self
    }

    /// What the pairs with a changed word cost, in the model of all words and in
    /// that of content words: only the changed words and the word on each side, so
    /// that one wrong word of a long sentence counts as much as of a short one.
    fn local(&self, spelled: &Spelled, is_new: &[bool]) -> [f64; 2] {
        let cost = |model: &WordModel, content: bool| {
            let words = spelled.words.iter().zip(is_new);
            let words: Vec<(u32, bool)> = words
                .filter(|(word, _)| !content || word.content)
                .map(|(word, new)| (word.id, *new))
                .collect();
            let pairs = words.windows(2).filter(|two| two[0].1 || two[1].1);
            pairs
                .map(|two| model.cost_without(two[0].0, two[1].0, self.less))
                .sum()
        };
        [cost(&self.words, false), cost(&self.content, true)]
    }
}

/// What the search and the character model said of a candidate.
#[derive(Clone, Copy, Debug)]
pub struct Costs<'a> {
    pub search: &'a [f64; SEARCHED],
    pub neural: f64,
    pub phrases: &'a [(usize, String)],
}

/// The candidate at RANK, counted from 1. HIGHER has the first one and all others
/// before it.
pub fn features(
    own: (&Spelled, Costs),
    rank: usize,
    first: (&Spelled, Costs),
    higher: &[&Spelled],
    associations: Option<&Associations>,
) -> [f64; COUNT] {
    let ((own, costs), (first, first_costs)) = (own, first);
    let (new, old) = changed(&own.words, &first.words);
    let local = associations.map_or([0.0; 2], |words| {
        let (own, first) = (words.local(own, &new), words.local(first, &old));
        [own[0] - first[0], own[1] - first[1]]
    });
    let (new, old) = (New::of(own, &new), New::of(first, &old));
    let (cut, cut_to_single) = cuts(own, first);
    let chars = own.chars().max(1) as f64;
    // What one path costs more than another is about what is different in them.
    let different = new.chars.max(old.chars).max(1.0);
    let more = |at: usize| costs.search[at] - first_costs.search[at];
    let neural = costs.neural - first_costs.neural;
    let count = |wanted: &dyn Fn(&Word) -> bool| own.count(wanted) - first.count(wanted);
    [
        (rank as f64).ln(),
        f64::from(own.fits),
        f64::from(first.fits),
        own.minlog(),
        own.meanlog(),
        own.paired(),
        own.share(Kind::Kanji),
        own.share(Kind::Hiragana),
        own.words.len() as f64 / chars,
        own.switches() / chars,
        own.minlog() - first.minlog(),
        own.meanlog() - first.meanlog(),
        own.paired() - first.paired(),
        count(&|_| true),
        count(&|w| w.single),
        count(&|w| w.katakana),
        count(&|w| w.unknown),
        own.switches() - first.switches(),
        own.chars() as f64 - first.chars() as f64,
        f64::from(own.same_words(first)),
        f64::from(higher.iter().any(|other| own.same_words(other))),
        new.chars / chars,
        new.words,
        new.minlog,
        new.meanlog,
        new.minlog - old.minlog,
        new.meanlog - old.meanlog,
        new.unknown,
        new.single,
        new.katakana,
        new.kana_switches,
        new.lone_pairs,
        new.lone_pairs - old.lone_pairs,
        new.found_pairs,
        cut,
        cut_to_single,
        phrases_only_in(costs.phrases, first_costs.phrases),
        phrases_only_in(first_costs.phrases, costs.phrases),
        neural,
        neural / different,
        more(0),
        more(1),
        more(2),
        more(3),
        more(4),
        more(5),
        more(7),
        more(8),
        script_pieces(own, first),
        local[0],
        local[1],
    ]
}

/// The words of two spellings as surface, lemma and whether only this one has
/// it, and whether both read as typed: for finding candidates to label.
pub struct Aligned {
    pub own: Vec<(String, String, bool)>,
    pub other: Vec<(String, String, bool)>,
    pub fits: bool,
}

pub fn aligned(own: &Spelled, other: &Spelled) -> Aligned {
    let (a, b) = changed(&own.words, &other.words);
    let words = |spelled: &Spelled, new: Vec<bool>| {
        let words = spelled.words.iter().zip(new);
        let words = words.map(|(w, new)| (w.surface.clone(), w.lemma.clone(), new));
        words.collect()
    };
    Aligned {
        fits: own.fits && other.fits,
        own: words(own, a),
        other: words(other, b),
    }
}

/// From here on, what the pairs with the changed words cost more than those of the
/// first candidate speaks against it.
pub const LOCAL_GROUND: f64 = 2.0;

/// Whether anything speaks against it but the model: a word that was cut, a
/// reading that does not fit, words that were never found side by side, or a
/// spelling between the scripts, or a word in pieces of scripts. A word nobody
/// knows is no such thing. Only what the model HAS counts.
pub fn has_grounds(row: &[f64; COUNT], has: &[bool; COUNT]) -> bool {
    const READS: usize = place("readok");
    const LOCAL: usize = place("d_local_words");
    const GROUNDS: [usize; 5] = [
        place("cut_words"),
        place("new_lone_pairs"),
        place("new_kana_switches"),
        place("new_single"),
        place("new_script_pieces"),
    ];
    row[READS] == 0.0
        || GROUNDS.iter().any(|at| has[*at] && row[*at] > 0.0)
        || has[LOCAL] && row[LOCAL] >= LOCAL_GROUND
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words as surface, kana that it reads, and whether it leans.
    fn spelled(words: &[(&str, usize, bool)]) -> Spelled {
        let words: Vec<Word> = (words.iter())
            .map(|(surface, kana, leans)| Word {
                surface: (*surface).into(),
                id: 0,
                log: 0.0,
                unknown: false,
                single: false,
                katakana: false,
                lemma: (*surface).into(),
                kana: *kana,
                leans: *leans,
                content: !*leans,
            })
            .collect();
        let surface: String = words.iter().map(|w| w.surface.as_str()).collect();
        Spelled {
            pairs: vec![None; words.len().saturating_sub(1)],
            kinds: surface.chars().map(kind).collect(),
            fits: true,
            words,
        }
    }

    #[test]
    fn a_word_in_pieces_of_scripts_is_found() {
        let first = spelled(&[("年内", 4, false), ("に", 1, true)]);
        let own = spelled(&[("年", 2, false), ("ない", 2, false), ("に", 1, true)]);
        assert!((script_pieces(&own, &first) - 3.0 / 4.0).abs() < 1e-9);
        let first = spelled(&[("仏法", 4, false)]);
        let own = spelled(&[("ブッ", 2, false), ("法", 2, false)]);
        assert_eq!(script_pieces(&own, &first), 1.0);
    }

    #[test]
    fn particles_whole_words_and_what_does_not_fit_are_no_pieces() {
        // 家出 and 家で: で is a word of its own.
        let first = spelled(&[("家出", 3, false)]);
        let own = spelled(&[("家", 2, false), ("で", 1, true)]);
        assert_eq!(script_pieces(&own, &first), 0.0);
        // A word of its own in kana, between words of the first.
        let first = spelled(&[("時計", 3, false), ("を", 1, true), ("買う", 2, false)]);
        let own = spelled(&[("とけい", 3, false), ("を", 1, true), ("買う", 2, false)]);
        assert_eq!(script_pieces(&own, &first), 0.0);
        // Cut, but in one script.
        let first = spelled(&[("部分", 3, false)]);
        let own = spelled(&[("部", 1, false), ("分", 2, false)]);
        assert_eq!(script_pieces(&own, &first), 0.0);
        let mut own = spelled(&[("年", 2, false), ("ない", 2, false)]);
        own.fits = false;
        assert_eq!(script_pieces(&own, &spelled(&[("年内", 4, false)])), 0.0);
    }
}
