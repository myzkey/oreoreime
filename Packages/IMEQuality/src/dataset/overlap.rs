//! What makes two inputs alike, and which of them therefore belong together.
//!
//! - the same sentence or reading, or nearly the same (pieces of three letters):
//!   only the first is kept;
//! - the same words, or the same sentence with other nouns: one family;
//! - the same conversation, article or mail: one family.
//!
//! A family is never divided between sets. What is like a set that exists already
//! is not used at all.
use super::reading::Word;
use std::collections::{HashMap, HashSet};

pub struct Marks {
    pub sentence: String,
    pub reading: String,
    /// The words and the pattern, as names of a family.
    links: Vec<String>,
    pieces: Vec<u64>,
}

const SHORTEST_NEAR: usize = 6;

pub fn marks(sentence: &str, skeleton: &str, words: &[Word]) -> Marks {
    Marks {
        sentence: sentence.into(),
        reading: skeleton.into(),
        links: links(words),
        pieces: pieces(sentence),
    }
}

impl Marks {
    /// The same sentence taken apart in another way, as it is without its marks:
    /// what is alike in either way belongs together.
    pub fn also(mut self, words: &[Word]) -> Self {
        for link in links(words) {
            if !self.links.contains(&link) {
                self.links.push(link);
            }
        }
        self
    }
}

fn links(words: &[Word]) -> Vec<String> {
    let mut lemmas: Vec<&str> = words
        .iter()
        .filter(|w| w.is_content())
        .map(|w| w.lemma.as_str())
        .collect();
    lemmas.sort_unstable();
    lemmas.dedup();
    let mut links = Vec::new();
    if !lemmas.is_empty() {
        links.push(format!("words {}", lemmas.join(" ")));
    }
    links.extend(pattern(words).map(|pattern| format!("pattern {pattern}")));
    links
}

/// The sentence with every noun and figure taken out. Only if enough is left to
/// know it by: a verb or the like, and four words in all.
fn pattern(words: &[Word]) -> Option<String> {
    let (mut parts, mut kept, mut holes, mut content) = (Vec::new(), 0, 0, false);
    for word in words.iter().filter(|word| word.kind[0] != "補助記号") {
        if matches!(
            word.kind[0].as_str(),
            "名詞" | "代名詞" | "接頭辞" | "接尾辞"
        ) || word.is_number()
        {
            if parts.last() != Some(&"N") {
                parts.push("N");
                holes += 1;
            }
        } else {
            parts.push(&word.lemma);
            kept += 1;
            content |= word.is_content();
        }
    }
    (holes > 0 && content && kept >= 4).then(|| parts.join(" "))
}

fn pieces(sentence: &str) -> Vec<u64> {
    let letters: Vec<u64> = sentence.chars().map(|c| u64::from(c as u32)).collect();
    if letters.len() < SHORTEST_NEAR {
        return Vec::new();
    }
    let mut found: Vec<u64> = letters
        .windows(3)
        .map(|w| w[0] << 42 | w[1] << 21 | w[2])
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

/// How much two sentences share, from 0 to 1 (Jaccard).
fn alike(one: &[u64], other: &[u64]) -> f64 {
    let (mut i, mut j, mut both) = (0, 0, 0usize);
    while i < one.len() && j < other.len() {
        match one[i].cmp(&other[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                both += 1;
                i += 1;
                j += 1;
            }
        }
    }
    both as f64 / (one.len() + other.len() - both).max(1) as f64
}

/// Finds every earlier sentence that is alike enough. Two of them must share one of
/// their rarest pieces, so only those are looked up.
struct Near {
    least: f64,
    often: HashMap<u64, u32>,
    places: HashMap<u64, Vec<u32>>,
    kept: Vec<Vec<u64>>,
}

impl Near {
    fn rarest(&self, pieces: &[u64]) -> Vec<u64> {
        let mut order = pieces.to_vec();
        order.sort_by_key(|piece| (self.often.get(piece).copied().unwrap_or(0), *piece));
        order.truncate(pieces.len() + 1 - (self.least * pieces.len() as f64).ceil() as usize);
        order
    }

    fn known(&self, pieces: &[u64]) -> bool {
        self.alike(pieces, &mut |_| true)
    }

    /// Gives the place of each that is alike enough, until `see` says it is enough.
    fn alike(&self, pieces: &[u64], see: &mut dyn FnMut(usize) -> bool) -> bool {
        if pieces.is_empty() {
            return false;
        }
        let mut seen = HashSet::new();
        self.rarest(pieces)
            .iter()
            .filter_map(|piece| self.places.get(piece))
            .flatten()
            .any(|&at| {
                let other = &self.kept[at as usize];
                let (small, large) = (pieces.len().min(other.len()), pieces.len().max(other.len()));
                small as f64 >= self.least * large as f64
                    && seen.insert(at)
                    && alike(pieces, other) >= self.least
                    && see(at as usize)
            })
    }

    fn add(&mut self, pieces: &[u64]) {
        if pieces.is_empty() {
            return;
        }
        let at = self.kept.len() as u32;
        for piece in self.rarest(pieces) {
            self.places.entry(piece).or_default().push(at);
        }
        self.kept.push(pieces.to_vec());
    }
}

/// Sentences to be compared with a text that is too large to be kept.
pub struct Index {
    near: Near,
    /// Those that are long enough to be compared, by their place.
    places: Vec<usize>,
}

impl Index {
    pub fn new<'a>(least: f64, sentences: impl Iterator<Item = &'a str>) -> Self {
        let all: Vec<Vec<u64>> = sentences.map(pieces).collect();
        let mut near = Near {
            least,
            often: HashMap::new(),
            places: HashMap::new(),
            kept: Vec::new(),
        };
        for piece in all.iter().flatten() {
            *near.often.entry(*piece).or_insert(0) += 1;
        }
        let mut places = Vec::new();
        for (at, pieces) in all.iter().enumerate().filter(|(_, p)| !p.is_empty()) {
            near.add(pieces);
            places.push(at);
        }
        Self { near, places }
    }

    pub fn alike(&self, sentence: &str) -> Vec<usize> {
        let mut found = Vec::new();
        self.near.alike(&pieces(sentence), &mut |at| {
            found.push(self.places[at]);
            false
        });
        found
    }
}

/// Where a family may go. The sets that exist are a side of their own.
pub type Side = u8;
pub const EXISTING: Side = 0;

pub struct Families {
    near: Near,
    sentences: HashSet<String>,
    readings: HashSet<String>,
    links: HashMap<String, usize>,
    /// The groups, joined into families.
    parent: Vec<usize>,
    groups: Vec<usize>,
    side: Vec<Side>,
    most: usize,
}

impl Families {
    /// `all`: the marks of everything that will be added, to know which pieces are rare.
    pub fn new<'a>(least: f64, most: usize, all: impl Iterator<Item = &'a Marks>) -> Self {
        let mut often = HashMap::new();
        for piece in all.flat_map(|marks| &marks.pieces) {
            *often.entry(*piece).or_insert(0) += 1;
        }
        Self {
            near: Near {
                least,
                often,
                places: HashMap::new(),
                kept: Vec::new(),
            },
            sentences: HashSet::new(),
            readings: HashSet::new(),
            links: HashMap::new(),
            // The first group is all that exists.
            parent: vec![0],
            groups: vec![1],
            side: vec![EXISTING],
            most,
        }
    }

    pub fn add_existing(&mut self, marks: &Marks) {
        self.sentences.insert(marks.sentence.clone());
        self.readings.insert(marks.reading.clone());
        for link in &marks.links {
            self.links.insert(link.clone(), 0);
        }
        self.near.add(&marks.pieces);
    }

    /// A conversation, article or the like, from which sentences will be added.
    pub fn group(&mut self, side: Side) -> usize {
        self.parent.push(self.parent.len());
        self.groups.push(1);
        self.side.push(side);
        self.parent.len() - 1
    }

    pub fn find(&self, mut group: usize) -> usize {
        while self.parent[group] != group {
            group = self.parent[group];
        }
        group
    }

    /// Adds a sentence of a group, or says why it is left out. `shared` is what its
    /// group has in common with others.
    pub fn add(
        &mut self,
        group: usize,
        marks: &Marks,
        shared: Option<&str>,
    ) -> Result<(), &'static str> {
        if self.sentences.contains(&marks.sentence) {
            return Err("same-sentence");
        }
        if self.readings.contains(&marks.reading) {
            return Err("same-reading");
        }
        if self.near.known(&marks.pieces) {
            return Err("near-duplicate");
        }
        let shared = shared.map(|name| format!("shared {name}"));
        let links = || marks.links.iter().chain(&shared);
        let mut roots = vec![self.find(group)];
        for link in links() {
            if let Some(&other) = self.links.get(link) {
                let root = self.find(other);
                if !roots.contains(&root) {
                    roots.push(root);
                }
            }
        }
        if roots.iter().any(|&root| self.side[root] == EXISTING) {
            return Err("family-of-an-existing-set");
        }
        if roots
            .iter()
            .any(|&root| self.side[root] != self.side[roots[0]])
        {
            return Err("family-of-the-other-zone");
        }
        // What is shared by the groups themselves always holds them together.
        let bound = shared
            .as_ref()
            .and_then(|name| self.links.get(name))
            .map(|&g| self.find(g));
        let size: usize = roots.iter().map(|&root| self.groups[root]).sum();
        if size > self.most && roots[1..].iter().any(|&root| Some(root) != bound) {
            return Err("family-too-large");
        }
        let first = roots.iter().copied().min().unwrap_or(group);
        for root in roots {
            self.parent[root] = first;
        }
        self.groups[first] = size;
        for link in links() {
            self.links.insert(link.clone(), first);
        }
        self.sentences.insert(marks.sentence.clone());
        self.readings.insert(marks.reading.clone());
        self.near.add(&marks.pieces);
        Ok(())
    }
}

/// Looks at finished sets alone, without knowing how they were made: what two of
/// them share, by kind. `sets` are the marks of each set with the family.
pub fn shared_between(least: f64, sets: &[Vec<(Marks, String)>]) -> HashMap<&'static str, usize> {
    let mut found = HashMap::new();
    let mut count = |kind, hit: bool| {
        if hit {
            *found.entry(kind).or_insert(0) += 1;
        }
    };
    let all = || sets.iter().flatten().map(|(marks, _)| marks);
    let mut before = Families::new(least, usize::MAX, all());
    let mut families = HashSet::new();
    for set in sets {
        for (marks, family) in set {
            count("sentence", before.sentences.contains(&marks.sentence));
            count("reading", before.readings.contains(&marks.reading));
            count("near-duplicate", before.near.known(&marks.pieces));
            count(
                "words-or-pattern",
                marks
                    .links
                    .iter()
                    .any(|link| before.links.contains_key(link)),
            );
            count("family", families.contains(family));
        }
        for (marks, family) in set {
            before.add_existing(marks);
            families.insert(family.clone());
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::{reading::tests::word, text::skeleton};

    fn of(sentence: &str, reading: &str, nouns: &[&str], verb: &str) -> Marks {
        let mut words: Vec<Word> = nouns
            .iter()
            .map(|n| word(n, "名詞", "普通名詞", "x"))
            .collect();
        words.push(word("を", "助詞", "格助詞", "を"));
        words.push(word(verb, "動詞", "一般", "x"));
        words.push(word("たい", "助動詞", "", "たい"));
        words.push(word("です", "助動詞", "", "です"));
        marks(sentence, &skeleton(reading), &words)
    }

    #[test]
    fn alike_is_left_out_and_related_is_joined() {
        let known = of("本を読みたいです", "ほんをよみたいです", &["本"], "読む");
        let first = of("水を飲みたいです", "みずをのみたいです", &["水"], "飲む");
        let pattern = of(
            "アイスコーヒーを飲みたいです",
            "あいすこーひーをのみたいです",
            &["コーヒー"],
            "飲む",
        );
        let near = of(
            "水を飲みたいですね",
            "みずをのみたいですね",
            &["水"],
            "飲む",
        );
        let other = of("靴を買いたいです", "くつをかいたいです", &["靴"], "買う");
        let existing = of(
            "古く分厚い雑誌を読みたいです",
            "ふるくぶあついざっしをよみたいです",
            &["雑誌"],
            "読む",
        );
        let all = [&known, &first, &pattern, &near, &other, &existing];
        let mut families = Families::new(0.6, 2, all.into_iter());
        families.add_existing(&known);
        let (a, b, c, d) = (
            families.group(1),
            families.group(1),
            families.group(1),
            families.group(2),
        );
        assert_eq!(families.add(a, &first, None), Ok(()));
        assert_eq!(families.add(b, &first, None), Err("same-sentence"));
        assert_eq!(families.add(b, &near, None), Err("near-duplicate"));
        assert_eq!(
            families.add(b, &existing, None),
            Err("family-of-an-existing-set")
        );
        assert_eq!(
            families.add(d, &pattern, None),
            Err("family-of-the-other-zone")
        );
        assert_eq!(families.add(b, &pattern, None), Ok(()));
        assert_eq!(families.find(a), families.find(b));
        assert_eq!(families.add(c, &other, None), Ok(()));
        assert_ne!(families.find(a), families.find(c));
    }

    #[test]
    fn a_family_has_a_limit_but_a_team_holds_together() {
        let sentences =
            ["水", "茶", "酒", "湯"].map(|n| of(&format!("{n}を飲みたいです"), n, &[n], "飲む"));
        let mut families = Families::new(0.95, 2, sentences.iter());
        let groups = [0; 4].map(|_| families.group(1));
        assert_eq!(families.add(groups[0], &sentences[0], None), Ok(()));
        assert_eq!(families.add(groups[1], &sentences[1], None), Ok(()));
        assert_eq!(
            families.add(groups[2], &sentences[2], None),
            Err("family-too-large")
        );
        let others = ["石", "岩", "砂"].map(|n| of(n, n, &[n], n));
        for (group, sentence) in groups.iter().zip(&others) {
            assert_eq!(families.add(*group, sentence, Some("team")), Ok(()));
        }
        assert_eq!(families.find(groups[0]), families.find(groups[2]));
    }

    #[test]
    fn every_near_sentence_is_found_as_by_comparing_all() {
        let letters = ["あ", "い", "う", "え"];
        let texts: Vec<String> = (0..300usize)
            .map(|n| {
                (0..9)
                    .map(|at| letters[(n * 7 + at * at * (n % 13 + 1)) / (at + 1) % 4])
                    .collect()
            })
            .collect();
        let all: Vec<Marks> = texts.iter().map(|t| marks(t, t, &[])).collect();
        let mut near = Families::new(0.6, 9, all.iter()).near;
        for (at, one) in all.iter().enumerate() {
            let slow = all[..at]
                .iter()
                .any(|other| alike(&one.pieces, &other.pieces) >= 0.6);
            assert_eq!(near.known(&one.pieces), slow, "{at}");
            near.add(&one.pieces);
        }
    }

    #[test]
    fn a_long_text_is_compared_sentence_by_sentence() {
        let kept = ["短い", "今日はとても良い天気です", "明日は雪が降るでしょう"];
        let index = Index::new(0.6, kept.into_iter());
        assert_eq!(index.alike("今日はとても良い天気でした"), [1]);
        assert!(index.alike("短い").is_empty() && index.alike("昨日の試合は中止").is_empty());
    }

    #[test]
    fn either_way_of_taking_a_sentence_apart_joins_it() {
        let apart = [word("雨", "名詞", "普通名詞", "あめ")];
        let other = [word("雨音", "名詞", "普通名詞", "あまおと")];
        let both = marks("雨音", "あまおと", &apart).also(&other);
        assert_eq!(both.links, ["words 雨", "words 雨音"]);
        assert_eq!(both.also(&apart).links.len(), 2);
    }

    #[test]
    fn a_finished_set_is_looked_at_alone() {
        let one = || of("水を飲みたいです", "みずをのみたいです", &["水"], "飲む");
        let other = of("靴を買いましょう", "くつをかいましょう", &["靴"], "買う");
        let apart = shared_between(0.6, &[vec![(one(), "a".into())], vec![]]);
        assert!(apart.is_empty());
        let mixed = shared_between(
            0.6,
            &[
                vec![(one(), "a".into())],
                vec![(one(), "b".into()), (other, "a".into())],
            ],
        );
        assert_eq!((mixed["sentence"], mixed["family"]), (1, 1));
    }
}
