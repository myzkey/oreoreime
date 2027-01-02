//! Slips of the fingers when romaji is typed, as edges of the lattice: a key
//! next to the one meant, a key left out, a key typed twice, or two keys
//! typed the other way round. Off unless asked for (`--v2-corrections on`).
//!
//! Which kana a slip turns into which is worked out once from the standard
//! romaji table (the kana of `RomanTable.standardOutputs` in the app), for
//! the keys of one kana meant: a slip whose keys are left over as letters is
//! not one this generator knows. Words are looked up through `Lexicon`, so
//! nothing here knows of the engine or of a file.
//!
//! The same model makes typing mistakes for measuring (`typos`): a reading
//! spelled with romaji keys, one slip, and the keys turned back into kana.
use super::{
    analysis::Analysis,
    candidate::{EdgeFeatures, EdgeId, Lattice, LatticeEdge, Offer, Pos, Source},
    generators::Lexicon,
    request::{ConversionRequest, Privacy},
    stages::{Cancel, Generator},
    V2Error,
};
use std::{
    collections::{HashMap, HashSet},
    sync::OnceLock,
};

/// What a corrected word costs more than the word typed right. Chosen before
/// it was measured (see `docs/corpus-ime-v2.md`); not tuned on any set.
pub const SLIP_COST: f64 = 12.0;
/// The most words of one corrected reading.
pub const HOMOPHONES: usize = 3;
/// The most dictionary lookups for one request.
pub const MOST_LOOKUPS: usize = 4_000;
/// The most edges of corrected words in one lattice.
pub const MOST_EDGES: usize = 256;
/// How far before a slip a word may start, and after it end, in kana.
pub const BEFORE: usize = 4;
pub const AFTER: usize = 6;
/// The longest kana a slip may have been typed as.
const LONGEST_TYPED: usize = 3;

/// The kinds of slip, as they are named in fixtures.
pub const KINDS: [&str; 4] = ["neighbour", "dropped", "doubled", "swapped"];

fn is_roman(c: char) -> bool {
    c.is_ascii_lowercase()
}
fn is_hiragana(c: char) -> bool {
    ('ぁ'..='ゖ').contains(&c) || c == 'ー'
}

/// The standard romaji table of the app, kana only: keys to kana.
fn table() -> &'static HashMap<String, String> {
    static TABLE: OnceLock<HashMap<String, String>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut result = HashMap::new();
        let mut put = |keys: String, kana: &str| {
            result.insert(keys, kana.to_string());
        };
        put("-".into(), "ー");
        let rows = [
            ("", "あいうえお"),
            ("k", "かきくけこ"),
            ("g", "がぎぐげご"),
            ("s", "さしすせそ"),
            ("z", "ざじずぜぞ"),
            ("t", "たちつてと"),
            ("d", "だぢづでど"),
            ("n", "なにぬねの"),
            ("h", "はひふへほ"),
            ("b", "ばびぶべぼ"),
            ("p", "ぱぴぷぺぽ"),
            ("m", "まみむめも"),
            ("r", "らりるれろ"),
        ];
        for (prefix, row) in rows {
            for (vowel, kana) in "aiueo".chars().zip(row.chars()) {
                put(format!("{prefix}{vowel}"), &kana.to_string());
            }
        }
        let palatal = [
            ("ky", "き"),
            ("gy", "ぎ"),
            ("sy", "し"),
            ("sh", "し"),
            ("zy", "じ"),
            ("jy", "じ"),
            ("j", "じ"),
            ("ty", "ち"),
            ("ch", "ち"),
            ("cy", "ち"),
            ("dy", "ぢ"),
            ("ny", "に"),
            ("hy", "ひ"),
            ("by", "び"),
            ("py", "ぴ"),
            ("my", "み"),
            ("ry", "り"),
        ];
        for (prefix, kana) in palatal {
            for (vowel, small) in [("a", "ゃ"), ("u", "ゅ"), ("o", "ょ")] {
                put(format!("{prefix}{vowel}"), &format!("{kana}{small}"));
            }
        }
        let others = [
            ("ya", "や"),
            ("yu", "ゆ"),
            ("yo", "よ"),
            ("wa", "わ"),
            ("wi", "うぃ"),
            ("we", "うぇ"),
            ("wo", "を"),
            ("shi", "し"),
            ("chi", "ち"),
            ("tsu", "つ"),
            ("fu", "ふ"),
            ("ji", "じ"),
            ("ye", "いぇ"),
            ("she", "しぇ"),
            ("je", "じぇ"),
            ("che", "ちぇ"),
            ("fa", "ふぁ"),
            ("fi", "ふぃ"),
            ("fe", "ふぇ"),
            ("fo", "ふぉ"),
            ("fyu", "ふゅ"),
            ("tsa", "つぁ"),
            ("tsi", "つぃ"),
            ("tse", "つぇ"),
            ("tso", "つぉ"),
            ("thi", "てぃ"),
            ("thu", "てゅ"),
            ("dhi", "でぃ"),
            ("dhu", "でゅ"),
            ("twu", "とぅ"),
            ("dwu", "どぅ"),
            ("va", "ゔぁ"),
            ("vi", "ゔぃ"),
            ("vu", "ゔ"),
            ("ve", "ゔぇ"),
            ("vo", "ゔぉ"),
            ("qa", "くぁ"),
            ("qi", "くぃ"),
            ("qu", "く"),
            ("qe", "くぇ"),
            ("qo", "くぉ"),
            ("kwa", "くぁ"),
            ("gwa", "ぐぁ"),
        ];
        for (keys, kana) in others {
            put(keys.into(), kana);
        }
        for prefix in ["x", "l"] {
            for (suffix, kana) in [
                ("a", "ぁ"),
                ("i", "ぃ"),
                ("u", "ぅ"),
                ("e", "ぇ"),
                ("o", "ぉ"),
                ("ya", "ゃ"),
                ("yu", "ゅ"),
                ("yo", "ょ"),
                ("tu", "っ"),
                ("tsu", "っ"),
                ("wa", "ゎ"),
                ("ka", "ゕ"),
                ("ke", "ゖ"),
            ] {
                put(format!("{prefix}{suffix}"), kana);
            }
        }
        result
    })
}

/// What keys become, as `CompiledRomanTable.convert` without the user's own
/// sequences: the kana, and whether a final "nn" may still take a vowel.
fn convert(input: &[char]) -> (Vec<char>, bool) {
    let table = table();
    let (mut result, mut i, mut carry) = (Vec::new(), 0, false);
    while i < input.len() {
        let current = input[i];
        if current == 'n' && i + 1 < input.len() {
            let next = input[i + 1];
            if next == 'n' || next == '\'' {
                result.push('ん');
                i += 2;
                carry = next == 'n' && i == input.len();
                continue;
            }
            if !"aiueoy".contains(next) {
                result.push('ん');
                i += 1;
                continue;
            }
        }
        if i + 1 < input.len()
            && current == input[i + 1]
            && is_roman(current)
            && !"aiueonxl".contains(current)
        {
            result.push('っ');
            i += 1;
            continue;
        }
        let found = (1..=3.min(input.len() - i)).rev().find_map(|length| {
            let keys: String = input[i..i + length].iter().collect();
            table.get(&keys).map(|kana| (kana, length))
        });
        match found {
            Some((kana, length)) => {
                result.extend(kana.chars());
                i += length;
            }
            None => {
                result.push(current);
                i += 1;
            }
        }
    }
    (result, carry)
}

/// What typing these keys one by one gives, as `RomanInput` does, with a
/// last "n" as ん. Letters that make no kana stay letters.
pub fn typed(keys: &str) -> String {
    let (mut text, mut carry): (Vec<char>, bool) = (Vec::new(), false);
    for c in keys.chars() {
        let mut start = text.len();
        while start > 0 && is_roman(text[start - 1]) {
            start -= 1;
        }
        let mut pending = text[start..].to_vec();
        // The second "n" already belongs to the ん before it.
        if carry && "aiueoy".contains(c) {
            pending.push('n');
        }
        pending.push(c);
        let (converted, more) = convert(&pending);
        text.truncate(start);
        text.extend(converted);
        carry = more;
    }
    if text.last() == Some(&'n') {
        text.pop();
        text.push('ん');
    }
    text.into_iter().collect()
}

/// The keys of each kana: Hepburn where the table has it (shi, chi, tsu, fu,
/// ji, sha, cha, ja), else the shortest.
fn spellings() -> &'static HashMap<String, String> {
    static SPELLINGS: OnceLock<HashMap<String, String>> = OnceLock::new();
    SPELLINGS.get_or_init(|| {
        let mut result: HashMap<String, String> = HashMap::new();
        for (keys, kana) in table() {
            let better = |known: &String| (known.len(), known) <= (keys.len(), keys);
            if result.get(kana).is_some_and(better) {
                continue;
            }
            result.insert(kana.clone(), keys.clone());
        }
        for (kana, keys) in [
            ("し", "shi"),
            ("ち", "chi"),
            ("つ", "tsu"),
            ("ふ", "fu"),
            ("じ", "ji"),
            ("しゃ", "sha"),
            ("しゅ", "shu"),
            ("しょ", "sho"),
            ("ちゃ", "cha"),
            ("ちゅ", "chu"),
            ("ちょ", "cho"),
            ("じゃ", "ja"),
            ("じゅ", "ju"),
            ("じょ", "jo"),
        ] {
            result.insert(kana.into(), keys.into());
        }
        result
    })
}

/// The kana of a reading, one unit each (きょ is one), with their keys.
/// `None` for anything but hiragana and ー.
pub fn units(reading: &str) -> Option<Vec<(String, String)>> {
    let spellings = spellings();
    let chars: Vec<char> = reading.chars().collect();
    let mut found: Vec<(String, String)> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == 'っ' || chars[i] == 'ん' {
            found.push((chars[i].to_string(), String::new()));
            i += 1;
            continue;
        }
        let (kana, keys) = (1..=2.min(chars.len() - i)).rev().find_map(|length| {
            let kana: String = chars[i..i + length].iter().collect();
            spellings.get(&kana).map(|keys| (kana, keys.clone()))
        })?;
        i += kana.chars().count();
        found.push((kana, keys));
    }
    // っ doubles the key after it; ん is "n" only where it joins nothing after it.
    for i in 0..found.len() {
        let next = found.get(i + 1).map(|(_, keys)| keys.clone());
        let first = next.as_deref().and_then(|k| k.chars().next());
        found[i].1 = match found[i].0.as_str() {
            "っ" => match first {
                Some(c) if is_roman(c) && !"aiueonxl".contains(c) => c.to_string(),
                _ => "xtu".into(),
            },
            // "nn" and a vowel would be ん and a kana of the n row.
            "ん" => match first {
                Some(c) if "aiueoy".contains(c) => "n'".into(),
                Some(c) if c != 'n' => "n".into(),
                _ => "nn".into(),
            },
            _ => continue,
        };
    }
    Some(found)
}

/// The keys around each on a QWERTY keyboard, rows shifted by half a key.
pub fn neighbours(key: char) -> Vec<char> {
    let keyboard: Vec<Vec<char>> = ["qwertyuiop", "asdfghjkl", "zxcvbnm"]
        .iter()
        .map(|row| row.chars().collect())
        .collect();
    for (row, keys) in keyboard.iter().enumerate() {
        let Some(column) = keys.iter().position(|&k| k == key) else {
            continue;
        };
        let (row, column) = (row as isize, column as isize);
        let near = [
            (row, column - 1),
            (row, column + 1),
            (row - 1, column),
            (row - 1, column + 1),
            (row + 1, column - 1),
            (row + 1, column),
        ];
        return near
            .iter()
            .filter(|(r, c)| *r >= 0 && *c >= 0)
            .filter_map(|(r, c)| keyboard.get(*r as usize)?.get(*c as usize).copied())
            .collect();
    }
    Vec::new()
}

/// Every one slip of some keys, with its kind.
fn slips(keys: &[char]) -> Vec<(String, &'static str)> {
    let mut found = Vec::new();
    for at in 0..keys.len() {
        for other in neighbours(keys[at]) {
            let mut changed = keys.to_vec();
            changed[at] = other;
            found.push((changed.iter().collect(), KINDS[0]));
        }
        let mut without = keys.to_vec();
        without.remove(at);
        found.push((without.iter().collect(), KINDS[1]));
        let mut twice = keys.to_vec();
        twice.insert(at, keys[at]);
        found.push((twice.iter().collect(), KINDS[2]));
        if at + 1 < keys.len() && keys[at] != keys[at + 1] {
            let mut swapped = keys.to_vec();
            swapped.swap(at, at + 1);
            found.push((swapped.iter().collect(), KINDS[3]));
        }
    }
    found
}

/// What one kana meant may have been typed as, by one slip: typed kana to
/// the kana meant. Slips that leave letters, or give what was meant, are not
/// in it.
fn confusions() -> &'static HashMap<String, Vec<String>> {
    static CONFUSIONS: OnceLock<HashMap<String, Vec<String>>> = OnceLock::new();
    CONFUSIONS.get_or_init(|| {
        let mut meant: Vec<(String, String)> = spellings()
            .iter()
            .filter(|(kana, _)| kana.chars().all(is_hiragana))
            .map(|(kana, keys)| (kana.clone(), keys.clone()))
            .collect();
        let doubled: Vec<(String, String)> = meant
            .iter()
            .filter_map(|(kana, keys)| {
                let first = keys.chars().next()?;
                (is_roman(first) && !"aiueonxl".contains(first))
                    .then(|| (format!("っ{kana}"), format!("{first}{keys}")))
            })
            .collect();
        meant.extend(doubled);
        meant.sort();
        let mut result: HashMap<String, Vec<String>> = HashMap::new();
        for (kana, keys) in &meant {
            let keys: Vec<char> = keys.chars().collect();
            for (slipped, _) in slips(&keys) {
                let text = typed(&slipped);
                let count = text.chars().count();
                if text == *kana
                    || !(1..=LONGEST_TYPED).contains(&count)
                    || !text.chars().all(is_hiragana)
                {
                    continue;
                }
                let list = result.entry(text).or_default();
                if !list.contains(kana) {
                    list.push(kana.clone());
                }
            }
        }
        result
    })
}

/// One slip in the keys of a reading, after its first kana, as a typing
/// mistake to measure with: the kana typed, the kind, and where in the keys.
/// `pick(purpose, count)` chooses one of `count`, from a seed. `None` when no
/// try of `tries` gives kana other than the reading, with no letters left.
pub fn slip_reading(
    reading: &str,
    tries: usize,
    pick: &mut dyn FnMut(&str, usize) -> usize,
) -> Option<(String, &'static str, usize)> {
    let units = units(reading)?;
    let first = units.first()?.1.chars().count();
    let keys: Vec<char> = units.iter().flat_map(|(_, keys)| keys.chars()).collect();
    if keys.len() <= first + 1 {
        return None;
    }
    for attempt in 0..tries {
        let kind = KINDS[pick(&format!("kind {attempt}"), KINDS.len())];
        let at = first + pick(&format!("at {attempt}"), keys.len() - first);
        let mut changed = keys.clone();
        match kind {
            "neighbour" => {
                let near = neighbours(keys[at]);
                if near.is_empty() {
                    continue;
                }
                changed[at] = near[pick(&format!("key {attempt}"), near.len())];
            }
            "dropped" => {
                changed.remove(at);
            }
            "doubled" => changed.insert(at, keys[at]),
            _ => {
                if at + 1 >= keys.len() || keys[at] == keys[at + 1] {
                    continue;
                }
                changed.swap(at, at + 1);
            }
        }
        let text = typed(&changed.iter().collect::<String>());
        if text != reading && text.chars().all(is_hiragana) {
            return Some((text, kind, at));
        }
    }
    None
}

/// Which spans of the kana typed dictionary words cover, one after another
/// with no gap (rule C of `docs/corpus-ime-v2.md`): kana that read as words
/// are not corrected. A one-kana word may be one of them, but not two such in
/// a row, or nearly any kana would be covered.
struct Covered {
    /// Where the words that start at each position end.
    ends: HashMap<usize, Vec<usize>>,
    /// Where words from a start can reach, found when first asked.
    reach: HashMap<usize, HashSet<usize>>,
}
impl Covered {
    fn of(lattice: &Lattice) -> Self {
        let mut ends: HashMap<usize, Vec<usize>> = HashMap::new();
        for e in lattice.edges().filter(|e| e.source.is_word()) {
            let list = ends.entry(e.span.start()).or_default();
            if !list.contains(&e.span.end()) {
                list.push(e.span.end());
            }
        }
        Self {
            ends,
            reach: HashMap::new(),
        }
    }
    /// Whether words cover exactly `start..end`.
    fn covers(&mut self, start: usize, end: usize) -> bool {
        let ends = &self.ends;
        self.reach
            .entry(start)
            .or_insert_with(|| {
                // (position, whether the word before it was one kana)
                let mut seen: HashSet<(usize, bool)> = HashSet::new();
                let mut todo = vec![(start, false)];
                let limit = start + BEFORE + LONGEST_TYPED + AFTER;
                while let Some((at, single)) = todo.pop() {
                    for &to in ends.get(&at).into_iter().flatten() {
                        let one = to - at == 1;
                        if to > limit || (single && one) || !seen.insert((to, one)) {
                            continue;
                        }
                        todo.push((to, one));
                    }
                }
                seen.into_iter().map(|(at, _)| at).collect()
            })
            .contains(&end)
    }
}

/// Words the input may have meant where a slip changed some of its kana.
/// Each edge is the word of the reading meant, over the kana typed, at the
/// word's cost and `SLIP_COST` more. Bounded by `MOST_LOOKUPS` and
/// `MOST_EDGES`; protected input is not corrected, nor kana that dictionary
/// words cover as they were typed (`Covered`).
pub struct Slips<'a> {
    pub lexicon: &'a mut dyn Lexicon,
    pub offer: Offer,
    /// Added to the word's lexical cost: `SLIP_COST` unless set otherwise.
    pub cost: f64,
}
/// What one request has spent.
#[derive(Default)]
struct Spent {
    lookups: usize,
    edges: usize,
}
impl Slips<'_> {
    /// Words of `key` and whether longer readings start with it, counted.
    fn look_up(
        &mut self,
        key: &str,
        spent: &mut Spent,
    ) -> Result<Option<super::generators::Entries>, V2Error> {
        if spent.lookups >= MOST_LOOKUPS {
            return Ok(None);
        }
        spent.lookups += 1;
        self.lexicon.words(key).map(Some)
    }
}
impl Generator for Slips<'_> {
    fn name(&self) -> &'static str {
        "slips"
    }
    fn generate(
        &mut self,
        request: &ConversionRequest,
        analysis: &Analysis,
        lattice: &mut Lattice,
        cancel: &dyn Cancel,
    ) -> Result<(), V2Error> {
        if request.privacy() == Privacy::Protected {
            return Ok(());
        }
        let input = &analysis.input;
        let chars: Vec<char> = request.reading().chars().collect();
        let confusions = confusions();
        let mut spent = Spent::default();
        // Whether longer readings start with the kana before a slip.
        let mut open: HashMap<(usize, usize), bool> = HashMap::new();
        let mut added: HashSet<(usize, usize, String)> = HashSet::new();
        // Kana that dictionary words, as typed, cover are not corrected.
        let mut words = Covered::of(lattice);
        for pos in 0..chars.len() {
            if cancel.cancelled() {
                return Err(V2Error::Cancelled);
            }
            if request.budget().expired() {
                return Err(V2Error::Timeout);
            }
            if spent.lookups >= MOST_LOOKUPS || spent.edges >= MOST_EDGES {
                break;
            }
            if !input.is_boundary(pos) || !is_hiragana(chars[pos]) {
                continue;
            }
            for length in 1..=LONGEST_TYPED {
                let end = pos + length;
                if end > chars.len() || !chars[pos..end].iter().all(|&c| is_hiragana(c)) {
                    break;
                }
                if !input.is_boundary(end) {
                    continue;
                }
                let typed: String = chars[pos..end].iter().collect();
                let Some(meant) = confusions.get(&typed) else {
                    continue;
                };
                for kana in meant {
                    let first = pos.saturating_sub(BEFORE);
                    for start in first..=pos {
                        let before = &chars[start..pos];
                        if !input.is_boundary(start) || !before.iter().all(|&c| is_hiragana(c)) {
                            continue;
                        }
                        if start < pos {
                            let key: String = before.iter().collect();
                            let known = match open.get(&(start, pos)) {
                                Some(&known) => known,
                                None => match self.look_up(&key, &mut spent)? {
                                    Some(found) => *open.entry((start, pos)).or_insert(found.more),
                                    None => false,
                                },
                            };
                            if !known {
                                continue;
                            }
                        }
                        let mut key: String = before.iter().collect();
                        key.push_str(kana);
                        let mut last = end;
                        loop {
                            let Some(found) = self.look_up(&key, &mut spent)? else {
                                break;
                            };
                            let fresh = added.insert((start, last, key.clone()));
                            let typed_word = words.covers(start, last);
                            if fresh
                                && !typed_word
                                && key.chars().count() >= 2
                                && input.is_boundary(last)
                            {
                                for (rank, w) in found.words.iter().take(HOMOPHONES).enumerate() {
                                    if spent.edges >= MOST_EDGES {
                                        break;
                                    }
                                    let span = input.span(start, last)?;
                                    let before = lattice.len();
                                    lattice.add(LatticeEdge {
                                        id: EdgeId(0),
                                        span,
                                        surface: w.surface.clone(),
                                        corrected: Some(key.as_str().into()),
                                        source: Source::Correction,
                                        generator: "slips",
                                        word: Some(w.word),
                                        pos: Some(Pos {
                                            left: w.left,
                                            right: w.right,
                                            label: None,
                                        }),
                                        rank,
                                        fallback: false,
                                        offer: self.offer,
                                        cost: w.lexical + self.cost,
                                        features: EdgeFeatures {
                                            prior: w.prior,
                                            kana: w.kana,
                                        },
                                    })?;
                                    spent.edges += usize::from(lattice.len() > before);
                                }
                            }
                            let beyond = last >= chars.len()
                                || last - end >= AFTER
                                || !is_hiragana(chars[last]);
                            if !found.more || beyond {
                                break;
                            }
                            key.push(chars[last]);
                            last += 1;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::{
        generators::{self, tests::Table, AsTyped, Lexical},
        request::Fields,
    };

    #[test]
    fn keys_become_kana_as_the_app_types_them() {
        for (keys, kana) in [
            ("kanji", "かんじ"),
            ("konnichiha", "こんにちは"),
            ("kanna", "かんな"),
            ("kitte", "きって"),
            ("kyou", "きょう"),
            ("shinbun", "しんぶん"),
            ("ko-hi-", "こーひー"),
            ("kta", "kた"),
            ("tsu", "つ"),
        ] {
            assert_eq!(typed(keys), kana, "{keys}");
        }
    }
    /// The app's `RomanTableTests` checks its standard table against the same
    /// file, so the two copies cannot drift apart.
    #[test]
    fn the_table_is_the_kana_of_the_apps_standard_table() {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../Tests/Fixtures/standard-roman-kana.tsv");
        let text = std::fs::read_to_string(file).unwrap();
        let expected: HashMap<String, String> = text
            .lines()
            .filter(|line| !line.starts_with('#') && !line.is_empty())
            .map(|line| {
                let (keys, kana) = line.split_once('\t').expect(line);
                (keys.to_string(), kana.to_string())
            })
            .collect();
        assert_eq!(table(), &expected);
    }
    #[test]
    fn readings_are_spelled_with_keys_that_type_them() {
        for reading in [
            "かんじ",
            "こんにちは",
            "きって",
            "きょうはあめがふる",
            "しんぶんや",
            "こーひー",
            "ぎゅうにゅう",
            "ふぁいる",
            "かんい",
        ] {
            let keys: String = units(reading)
                .unwrap()
                .iter()
                .map(|(_, keys)| keys.as_str())
                .collect();
            assert_eq!(typed(&keys), reading, "{keys}");
        }
        assert!(units("漢字").is_none());
        assert_eq!(neighbours('a'), ['s', 'q', 'w', 'z']);
        assert_eq!(neighbours('p'), ['o', 'l']);
        assert!(neighbours('-').is_empty());
    }
    #[test]
    fn slips_of_one_kana_say_what_was_meant() {
        let meant = |typed: &str| confusions().get(typed).cloned().unwrap_or_default();
        // ka typed as ja or ma (neighbours of k), a alone, kka, kaa.
        assert!(meant("じゃ").contains(&"か".to_string()));
        assert!(meant("ま").contains(&"か".to_string()));
        assert!(meant("あ").contains(&"か".to_string()));
        assert!(meant("かあ").contains(&"か".to_string()));
        assert!(meant("っか").contains(&"か".to_string()));
        // te for tte: the doubled key left out.
        assert!(meant("て").contains(&"って".to_string()));
        // kyo with u for y.
        assert!(meant("くお").contains(&"きょ".to_string()));
        for (typed, list) in confusions() {
            assert!(typed.chars().all(is_hiragana), "{typed}");
            assert!(!list.contains(typed) && !list.is_empty());
        }
    }
    #[test]
    fn a_slip_to_measure_with_is_kana_after_the_first() {
        let mut n = 1u64;
        let mut pick = |_: &str, count: usize| {
            n = n
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((n >> 33) % count as u64) as usize
        };
        let mut kinds = HashSet::new();
        for _ in 0..40 {
            let (text, kind, at) = slip_reading("きょうはあめがふる", 8, &mut pick).unwrap();
            assert!(text != "きょうはあめがふる" && text.chars().all(is_hiragana));
            assert!(at >= 3, "{text} {kind} {at}");
            kinds.insert(kind);
        }
        assert_eq!(kinds.len(), 4);
        assert!(slip_reading("あ", 8, &mut pick).is_none());
        assert!(slip_reading("漢字", 8, &mut pick).is_none());
    }

    fn build(reading: &str, table: &mut Table, fields: &Fields) -> Lattice {
        let request = ConversionRequest::new(0, reading, 10, fields).unwrap();
        let analysis = Analysis::of(&request);
        let cell = std::cell::RefCell::new(table);
        let (mut a, mut b) = (&cell, &cell);
        generators::build(
            &request,
            &analysis,
            &mut [
                &mut Lexical {
                    lexicon: &mut a,
                    homophones: 10,
                },
                &mut AsTyped,
                &mut Slips {
                    lexicon: &mut b,
                    offer: Offer::Always,
                    cost: SLIP_COST,
                },
            ],
            &|| false,
        )
        .unwrap()
    }
    #[test]
    fn a_word_one_slip_away_is_an_edge_with_the_reading_meant() {
        let mut table = Table::of(&[
            ("きょう", "今日", 1.0),
            ("あめ", "雨", 1.0),
            ("ふる", "降る", 1.0),
            ("は", "は", 0.5),
            ("が", "が", 0.5),
        ]);
        // あめ typed with the m left out: "ae".
        let lattice = build("きょうはあえがふる", &mut table, &Fields::default());
        let rain: Vec<_> = lattice.edges().filter(|e| &*e.surface == "雨").collect();
        assert_eq!(rain.len(), 1);
        let rain = rain[0];
        assert_eq!((rain.span.start(), rain.span.end()), (4, 6));
        assert_eq!(rain.source, Source::Correction);
        assert_eq!(rain.corrected.as_deref(), Some("あめ"));
        assert_eq!(rain.cost, 1.0 + SLIP_COST);
        assert!(lattice.spell("今日は雨が降る", |_| true).is_some());
        // Words typed right stay words, with no correction over them.
        let lattice = build("きょうはあめがふる", &mut table, &Fields::default());
        let over = |e: &&LatticeEdge| e.source == Source::Correction && &*e.surface == "雨";
        assert_eq!(lattice.edges().filter(over).count(), 0);
        let path = lattice.spell("今日は雨が降る", |_| true).unwrap();
        assert!(path
            .iter()
            .all(|id| lattice.edge(*id).unwrap().source == Source::Dictionary));
        // Kana that are a word as typed are not corrected to another word:
        // ああ could be じゃあ with the j left out, but ああ is a word.
        let mut table = Table::of(&[("じゃあ", "じゃあ", 1.0), ("ああ", "ああ", 5.0)]);
        let lattice = build("ああ", &mut table, &Fields::default());
        assert!(lattice.edges().all(|e| e.source != Source::Correction));
        let mut table = Table::of(&[("じゃあ", "じゃあ", 1.0)]);
        let lattice = build("ああ", &mut table, &Fields::default());
        assert!(lattice
            .edges()
            .any(|e| e.source == Source::Correction && &*e.surface == "じゃあ"));
        // Nor kana that words typed right cover one after another: ははし could
        // be はなし with h for n, but は and はし are words (rule C).
        let correction = |e: &LatticeEdge| e.source == Source::Correction && &*e.surface == "話";
        let mut table = Table::of(&[
            ("は", "は", 0.5),
            ("はし", "橋", 1.0),
            ("はなし", "話", 1.0),
        ]);
        let lattice = build("ははし", &mut table, &Fields::default());
        assert!(!lattice.edges().any(correction));
        // Two one-kana words in a row do not cover kana: は, は and し are
        // words, but ははし is still corrected.
        let mut table = Table::of(&[("は", "は", 0.5), ("し", "死", 1.0), ("はなし", "話", 1.0)]);
        let lattice = build("ははし", &mut table, &Fields::default());
        assert!(lattice.edges().any(correction));
        // Protected input is not corrected.
        let protected: Fields = serde_json::from_str(r#"{"protected":true}"#).unwrap();
        let lattice = build("きょうはあえがふる", &mut table, &protected);
        assert!(lattice.edges().all(|e| e.source != Source::Correction));
    }
    #[test]
    fn corrections_are_bounded_and_cancelled() {
        let words: Vec<(String, &'static str, f64)> = ["か", "あ", "さ", "た", "な", "ま"]
            .iter()
            .flat_map(|a| ["か", "あ", "さ", "た", "な", "ま"].map(move |b| (*a, b)))
            .map(|(a, b)| (format!("{a}{b}"), "語", 1.0))
            .collect();
        let borrowed: Vec<(&str, &'static str, f64)> =
            words.iter().map(|(r, s, c)| (r.as_str(), *s, *c)).collect();
        let mut table = Table::of(&borrowed);
        let reading = "かあさたなまかあさたなまかあさたなま".repeat(8);
        let lattice = build(&reading, &mut table, &Fields::default());
        let corrected = lattice
            .edges()
            .filter(|e| e.source == Source::Correction)
            .count();
        assert!(corrected > 0 && corrected <= MOST_EDGES, "{corrected}");
        let request = ConversionRequest::new(0, &reading, 10, &Fields::default()).unwrap();
        let analysis = Analysis::of(&request);
        let mut lattice = Lattice::new(analysis.input.clone());
        let mut slips = Slips {
            lexicon: &mut table,
            offer: Offer::Always,
            cost: SLIP_COST,
        };
        let given_up = slips.generate(&request, &analysis, &mut lattice, &|| true);
        assert_eq!(given_up, Err(V2Error::Cancelled));
    }
}
