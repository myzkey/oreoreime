//! Grouping the words of a conversion into phrases (文節) that can be corrected
//! one at a time: a content word together with the particles that follow it.
use std::collections::HashSet;

/// One word of a path, in order.
pub struct Piece<'a> {
    pub surface: &'a str,
    /// Characters of the reading it covers.
    pub reading: usize,
    pub left: u16,
    /// 0 for a dictionary word, 1 for unknown kana, 2 for a literal, 3 for a digit.
    pub structural: u8,
}

/// Forms of 「する」 and 「できる」 that join the noun before them.
const LIGHT_VERBS: [&str; 12] = [
    "し",
    "する",
    "さ",
    "せ",
    "すれ",
    "しろ",
    "せよ",
    "しよう",
    "でき",
    "できる",
    "できれ",
    "できよう",
];

fn is_kana(text: &str) -> bool {
    text.chars()
        .all(|c| ('ぁ'..='ゖ').contains(&c) || c == 'ー')
}

fn opens(previous: &Piece, word: &Piece, grammar: &Grammar) -> bool {
    let content = |piece: &Piece| piece.structural == 0 && grammar.content.contains(&piece.left);
    let prefix = |piece: &Piece| piece.structural == 0 && grammar.prefixes.contains(&piece.left);
    let number = |piece: &Piece| {
        piece.structural == 3 || piece.structural == 0 && grammar.numbers.contains(&piece.left)
    };
    let latin = |piece: &Piece| {
        piece.structural == 2
            && piece
                .surface
                .starts_with(|c: char| c.is_ascii_alphanumeric())
    };
    if prefix(previous)
        || number(previous) && (number(word) || grammar.counters.contains(&word.left))
        || latin(previous) && latin(word)
    {
        return false;
    }
    if prefix(word) || number(word) || latin(word) {
        return true;
    }
    if !content(word) {
        // An unknown run stands on its own; its later characters follow along.
        return word.structural == 1 && previous.structural != 1;
    }
    // 「見ている」「持ってくる」 and 「確認します」 are single phrases.
    let auxiliary = matches!(previous.surface, "て" | "で") && is_kana(word.surface);
    let light = content(previous) && LIGHT_VERBS.contains(&word.surface);
    !(auxiliary || light)
}

#[derive(Default)]
pub struct Grammar {
    pub content: HashSet<u16>,
    pub prefixes: HashSet<u16>,
    pub numbers: HashSet<u16>,
    pub counters: HashSet<u16>,
}

/// The characters of reading and surface in each phrase.
pub fn split(pieces: &[Piece], grammar: &Grammar) -> Vec<(usize, String)> {
    let mut result: Vec<(usize, String)> = Vec::new();
    for (index, word) in pieces.iter().enumerate() {
        match result.last_mut() {
            Some(last) if !opens(&pieces[index - 1], word, grammar) => {
                last.0 += word.reading;
                last.1.push_str(word.surface);
            }
            _ => result.push((word.reading, word.surface.to_owned())),
        }
    }
    result
}

/// Phrases of a respelling that differs from `phrases` inside one phrase only.
pub fn respelled(phrases: &[(usize, String)], surface: &str) -> Option<Vec<(usize, String)>> {
    (0..phrases.len()).find_map(|i| {
        let join = |part: &[(usize, String)]| part.iter().map(|p| p.1.as_str()).collect::<String>();
        let middle = surface
            .strip_prefix(join(&phrases[..i]).as_str())?
            .strip_suffix(join(&phrases[i + 1..]).as_str())?;
        (!middle.is_empty()).then(|| {
            let mut result = phrases.to_vec();
            result[i].1 = middle.to_owned();
            result
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const PARTICLE: u16 = 1;
    const CONTENT: u16 = 2;
    const PREFIX: u16 = 3;
    const NUMBER: u16 = 4;
    const COUNTER: u16 = 5;
    fn phrases(words: &[(&str, u16)]) -> Vec<String> {
        let grammar = Grammar {
            content: HashSet::from([CONTENT, NUMBER]),
            prefixes: HashSet::from([PREFIX]),
            numbers: HashSet::from([NUMBER]),
            counters: HashSet::from([COUNTER]),
        };
        let pieces: Vec<Piece> = words
            .iter()
            .map(|(surface, left)| Piece {
                surface,
                reading: 1,
                left: *left,
                structural: 0,
            })
            .collect();
        let result = split(&pieces, &grammar);
        assert_eq!(result.iter().map(|p| p.0).sum::<usize>(), words.len());
        result.into_iter().map(|p| p.1).collect()
    }
    #[test]
    fn particles_follow_the_content_word() {
        let words = [
            ("今日", CONTENT),
            ("は", PARTICLE),
            ("会社", CONTENT),
            ("に", PARTICLE),
            ("行き", CONTENT),
            ("ます", PARTICLE),
        ];
        assert_eq!(phrases(&words), ["今日は", "会社に", "行きます"]);
    }
    #[test]
    fn prefixes_auxiliaries_numbers_and_light_verbs_stay_together() {
        let words = [
            ("件", CONTENT),
            ("の", PARTICLE),
            ("ご", PREFIX),
            ("確認", CONTENT),
            ("し", CONTENT),
            ("て", PARTICLE),
            ("いる", CONTENT),
            ("十", NUMBER),
            ("二", NUMBER),
            ("時", COUNTER),
        ];
        assert_eq!(phrases(&words), ["件の", "ご確認している", "十二時"]);
        assert_eq!(
            phrases(&[("見", CONTENT), ("て", PARTICLE), ("寝る", CONTENT)]),
            ["見て", "寝る"]
        );
    }
    #[test]
    fn respelling_replaces_one_phrase() {
        let original = vec![(3, "十二時に".to_owned()), (4, "集合".to_owned())];
        assert_eq!(
            respelled(&original, "12時に集合").unwrap(),
            [(3, "12時に".to_owned()), (4, "集合".to_owned())]
        );
        assert!(respelled(&original, "別の文").is_none());
    }
}
