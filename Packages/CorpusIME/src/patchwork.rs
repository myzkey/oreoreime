//! Leaves out spellings that cut a borrowed word up: 「サー鼻ス」 or 「プロジェ区と」
//! beside 「サービス」 and 「プロジェクト」.
//!
//! The best path says which part of the reading is one word in katakana. A path
//! that puts the same part together from pieces, some of them katakana, is only
//! what the search tried on its way. Words of the dictionary are never cut up,
//! and where another reading is better, as in 「パン屋」 or 「バス停」, nothing is
//! left out.

/// One word of a path: where it starts and ends in the reading.
pub struct Piece<'a> {
    pub start: usize,
    pub end: usize,
    pub surface: &'a str,
    /// What it adds to the cost of the path.
    pub cost: f64,
    /// From the dictionary, not letters that nothing is known about.
    pub known: bool,
}
/// A part of the reading that is written in katakana, and what that costs.
pub struct Borrowed {
    pub start: usize,
    pub end: usize,
    pub cost: f64,
    /// A 「ー」 before the end, as only borrowed words have.
    drawn: bool,
}
/// Shorter ones are too often a part of something else.
const SHORTEST: usize = 3;
/// Words that the dictionary does not have in one piece are taken for one up to
/// this length. Longer ones are rather sentences that the search made nothing of.
const LONGEST: usize = 10;
/// 「プレゼンと」 is as good as 「プレゼント」.
const PARTICLES: &str = "はがをにでとものやかへね";
/// Dictionary words side by side may be meant: 「コピー機」 costs 4 more than
/// 「コピーキ」 and 「データ化」 5 more than 「データカ」, but 「ゲー都」 27 more than
/// 「ゲート」.
const MEANT: f64 = 20.0;

fn is_katakana(c: char) -> bool {
    ('ァ'..='ヺ').contains(&c)
}
fn is_drawn(text: &str) -> bool {
    text.trim_end_matches('ー').contains('ー')
}
/// How much more than the best path a spelling with a katakana letter on its own
/// may cost, or nothing if it has none. 「イ短調」 and 「サ変動詞」 are words, and
/// names have 「ノ」 and 「ツ」 between kanji.
pub fn lone_katakana(text: &str) -> Option<f64> {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() < 2 {
        return None;
    }
    let kanji = |c: Option<&char>| c.is_some_and(|c| ('\u{3400}'..='\u{9fff}').contains(c));
    let foreign = |c: Option<&char>| {
        c.is_some_and(|c| is_katakana(*c) || *c == 'ー' || c.is_ascii_alphanumeric())
    };
    let mut allowed: Option<f64> = None;
    for (i, c) in chars.iter().enumerate() {
        let before = i.checked_sub(1).and_then(|i| chars.get(i));
        let after = chars.get(i + 1);
        if !is_katakana(*c) || "ヶヵ".contains(*c) || foreign(before) || foreign(after) {
            continue;
        }
        let joins = "ノツ".contains(*c) && kanji(before) && kanji(after);
        if joins || chars[i + 1..].starts_with(&['の', '字']) {
            continue;
        }
        let limit = if kanji(before) || kanji(after) {
            20.0
        } else {
            15.0
        };
        allowed = Some(allowed.map_or(limit, |a| a.min(limit)));
    }
    allowed
}
fn is_borrowed(text: &str) -> bool {
    text.chars().all(|c| is_katakana(c) || c == 'ー')
}

/// The parts that the best path writes in katakana: each word, and neighbours
/// together, since 「プロジェクト」 may be known only as 「プロジェ」 and 「クト」.
pub fn borrowed(best: &[Piece]) -> Vec<Borrowed> {
    let mut found: Vec<Borrowed> = Vec::new();
    for run in best.split(|p| !is_borrowed(p.surface)) {
        let words = run.iter().map(std::slice::from_ref);
        let whole = (run.len() > 1).then_some(run);
        for part in words.chain(whole) {
            let text: String = part.iter().map(|p| p.surface).collect();
            found.push(Borrowed {
                start: part[0].start,
                end: part[part.len() - 1].end,
                cost: part.iter().map(|p| p.cost).sum(),
                drawn: is_drawn(&text),
            });
        }
    }
    let single =
        |b: &Borrowed| (best.iter()).any(|p| p.known && (p.start, p.end) == (b.start, b.end));
    found.retain(|b| b.end - b.start >= SHORTEST && (b.end - b.start <= LONGEST || single(b)));
    found
}

/// Words that make sense side by side: 「ストレスで胃」, and 「ホーム頁」, whose
/// parts are all too long to be there by chance.
fn is_composed(pieces: &[Piece]) -> bool {
    let long = |p: &Piece| p.known && p.end - p.start >= SHORTEST;
    let particle =
        |p: &Piece| p.known && p.surface.chars().count() == 1 && PARTICLES.contains(p.surface);
    match pieces {
        [word, next, ..] if long(word) && is_borrowed(word.surface) && particle(next) => true,
        _ => pieces.iter().all(long),
    }
}

/// Whether a path cuts one of `words` up. `spelled` says if the dictionary has
/// this spelling for this part of the reading.
pub fn cuts(
    path: &[Piece],
    words: &[Borrowed],
    mut spelled: impl FnMut(usize, usize, &str) -> bool,
) -> bool {
    words.iter().any(|word| {
        let first = path.iter().position(|p| p.start == word.start);
        let last = path.iter().position(|p| p.end == word.end);
        // A piece that goes on past the word: only plain tearing counts there.
        let across = path
            .iter()
            .position(|p| p.start < word.end && p.end > word.end);
        if let (Some(first), None, Some(across)) = (first, last, across) {
            let inside = &path[first..=across];
            let text: String = inside.iter().map(|p| p.surface).collect();
            let torn = inside
                .windows(2)
                .any(|pair| is_torn(pair[0].surface, pair[1].surface));
            return torn && is_mixed(&text, inside, word.drawn);
        }
        let (Some(first), Some(last)) = (first, last) else {
            return false;
        };
        if first >= last {
            return false;
        }
        let inside = &path[first..=last];
        let text: String = inside.iter().map(|p| p.surface).collect();
        let more = inside.iter().map(|p| p.cost).sum::<f64>() - word.cost;
        is_mixed(&text, inside, word.drawn)
            && !is_composed(inside)
            && (more > MEANT
                || more > 0.0 && inside.iter().any(|p| !p.known)
                || inside
                    .windows(2)
                    .any(|pair| is_torn(pair[0].surface, pair[1].surface)))
            && !spelled(word.start, word.end, &text)
    })
}

/// No word begins with 「っ」 or 「ー」, and one that ends in 「ー」 inside a
/// borrowed word draws out what goes on: 「リハ」「っく」 and 「まー」「持して」 for
/// 「リハック」 and 「マージして」 are what the search tried, whatever they cost.
/// 「コピー」「機」 is two words.
fn is_torn(before: &str, after: &str) -> bool {
    let small = |c: char| "ぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮー".contains(c);
    let word = is_borrowed(before) && before.chars().count() >= SHORTEST;
    before.ends_with('ー') && !word || after.starts_with(small)
}
/// Katakana or letters beside something else, or a remainder that is no word. A
/// 「ー」 at the end only draws a word out, as in 「好きー」, but 「さー美す」 is a
/// piece of 「サービス」. Nothing but a borrowed word is read like 「りりーす」, so
/// 「李莉酢」 is none either; 「祖父と」 for 「そふと」 may well be meant.
fn is_mixed(text: &str, pieces: &[Piece], drawn: bool) -> bool {
    let hiragana = |c: char| ('ぁ'..='ゖ').contains(&c) || c == 'ー';
    if is_borrowed(text) || text.is_ascii() || text.chars().all(hiragana) {
        return false;
    }
    let foreign = |c: char| is_katakana(c) || c.is_ascii_alphabetic();
    let remainder = |p: &Piece| !p.known && p.surface != "ー";
    drawn || is_drawn(text) || text.chars().any(foreign) || pieces.iter().any(remainder)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// `(surface, characters of the reading, cost)`; a cost below 0 is that of
    /// letters that nothing is known about.
    fn path<'a>(words: &[(&'a str, usize, f64)]) -> Vec<Piece<'a>> {
        let mut end = 0;
        words
            .iter()
            .map(|&(surface, count, cost)| {
                end += count;
                Piece {
                    start: end - count,
                    end,
                    surface,
                    cost: cost.abs(),
                    known: cost >= 0.0,
                }
            })
            .collect()
    }
    fn is_cut(best: &[(&str, usize, f64)], other: &[(&str, usize, f64)]) -> bool {
        cuts(&path(other), &borrowed(&path(best)), |_, _, _| false)
    }
    #[test]
    fn pieces_of_one_word_are_left_out() {
        let service = [("サービス", 4, 10.0)];
        for other in [
            &[("サー", 2, 20.0), ("鼻", 1, 20.0), ("ス", 1, 20.0)][..],
            &[("さー", 2, 20.0), ("美す", 2, 20.0)],
            &[("サービ", 3, 9.0), ("す", 1, -9.0)],
            &[("SER", 2, 20.0), ("美酢", 2, 20.0)],
            &[("差", 1, 20.0), ("ーびす", 3, -20.0)],
        ] {
            assert!(is_cut(&service, other));
        }
        // Known in two parts, and with other words around it.
        let project = [("この", 2, 5.0), ("プロジェ", 4, 20.0), ("クト", 2, 20.0)];
        let other = [
            ("この", 2, 5.0),
            ("プロジェ", 4, 20.0),
            ("区", 1, 25.0),
            ("と", 1, 20.0),
        ];
        assert!(is_cut(&project, &other));
    }
    #[test]
    fn no_piece_begins_with_a_small_letter_or_follows_a_long_sound() {
        let hack = [("リハック", 4, 30.0)];
        assert!(is_cut(&hack, &[("リハ", 2, 15.0), ("っく", 2, 15.5)]));
        assert!(is_cut(
            &hack,
            &[("リハ", 2, 15.0), ("っ", 1, 8.0), ("区", 1, 8.0)]
        ));
        let merge = [("マージ", 3, 10.0), ("して", 2, 5.0)];
        assert!(is_cut(
            &merge,
            &[("まー", 2, 6.0), ("持", 1, 5.0), ("して", 2, 4.5)]
        ));
        // Also where a piece goes on past the word.
        assert!(is_cut(
            &merge,
            &[("まー", 2, 6.0), ("持し", 2, 5.0), ("て", 1, 4.5)]
        ));
        assert!(is_cut(
            &merge,
            &[("マ", 1, 9.0), ("ージし", 3, 9.0), ("て", 1, 4.5)]
        ));
        // Not cut where the word ends, nor in katakana alone.
        assert!(!is_cut(&merge, &[("マージ", 3, 10.0), ("して", 2, 6.0)]));
        assert!(!is_cut(
            &[("コーヒー", 4, 10.0)],
            &[("コー", 2, 6.0), ("ヒー", 2, 6.0)]
        ));
    }
    #[test]
    fn what_may_be_meant_stays() {
        let machine = [("コピー", 3, 10.0), ("機", 1, 4.0)];
        assert!(!is_cut(&[("コピーキ", 4, 10.0)], &machine));
        let present = [("プレゼン", 4, 20.0), ("と", 1, 20.0)];
        assert!(!is_cut(&[("プレゼント", 5, 10.0)], &present));
        let page = [("ホーム", 3, 30.0), ("頁", 3, 40.0)];
        assert!(!is_cut(&[("ホームページ", 6, 10.0)], &page));
        // Cheaper than the word itself, though part of it is unknown.
        assert!(!is_cut(
            &[("レポジ", 3, 30.0)],
            &[("レポ", 2, 5.0), ("字", 1, -5.0)]
        ));
        // One kind of kana, letters drawn out, and other words.
        for other in [
            &[("さー", 2, 40.0), ("びす", 2, 40.0)][..],
            &[("サー", 2, 40.0), ("ビス", 2, 40.0)],
            &[("service", 4, 40.0)],
        ] {
            assert!(!is_cut(&[("サービス", 4, 10.0)], other));
        }
    }
    #[test]
    fn kanji_may_be_meant_unless_the_sound_is_drawn_out() {
        let grandfather = [("祖父", 2, 20.0), ("と", 1, 20.0)];
        assert!(!is_cut(&[("ソフト", 3, 10.0)], &grandfather));
        let fond = [("好き", 2, 50.0), ("ー", 1, -8.0)];
        assert!(!is_cut(&[("スキー", 3, 10.0)], &fond));
        let names = [("李", 1, 20.0), ("莉", 2, 20.0), ("酢", 1, 20.0)];
        assert!(is_cut(&[("リリース", 4, 10.0)], &names));
    }
    #[test]
    fn a_katakana_letter_on_its_own_may_cost_little() {
        for text in ["アした", "忘れル", "雨でス", "オ疲れ様", "ア行", "サ変動詞"]
        {
            assert!(lone_katakana(text).is_some(), "{text}");
        }
        for text in [
            "井ノ上",
            "三ツ星",
            "霞ヶ関",
            "コの字",
            "パン屋",
            "Tシャツ",
            "明日は",
            "ア",
            "データ",
        ] {
            assert!(lone_katakana(text).is_none(), "{text}");
        }
    }
    #[test]
    fn neither_short_words_nor_whole_sentences_count() {
        assert!(!is_cut(
            &[("バス", 2, 5.0)],
            &[("バ", 1, 40.0), ("酢", 1, 40.0)]
        ));
        let sentence = [("ストレスデイニアナガアク", 12, -26.0)];
        assert!(borrowed(&path(&sentence)).is_empty());
        assert_eq!(
            borrowed(&path(&[("インターナショナライゼーション", 15, 26.0)])).len(),
            1
        );
    }
    #[test]
    fn spellings_of_the_dictionary_stay() {
        let other = path(&[("歯", 1, 40.0), ("ブラシ", 3, 40.0)]);
        let words = borrowed(&path(&[("ハブラシ", 4, 10.0)]));
        assert!(cuts(&other, &words, |_, _, _| false));
        assert!(!cuts(&other, &words, |start, end, text| (start, end, text)
            == (0, 4, "歯ブラシ")));
    }
}
