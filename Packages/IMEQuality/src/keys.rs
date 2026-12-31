//! Which keys give a reading, unit by unit, with the app's ordinary table.
use std::collections::HashMap;

const ROWS: [(&str, &str); 13] = [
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
const GLIDES: [(&str, &str); 11] = [
    ("ky", "き"),
    ("gy", "ぎ"),
    ("sh", "し"),
    ("j", "じ"),
    ("ch", "ち"),
    ("ny", "に"),
    ("hy", "ひ"),
    ("by", "び"),
    ("py", "ぴ"),
    ("my", "み"),
    ("ry", "り"),
];
/// Kana and keys by turns.
const OTHERS: &str = "や ya ゆ yu よ yo わ wa を wo ふぁ fa ふぃ fi ふぇ fe ふぉ fo てぃ thi でぃ dhi でゅ dhu \
    うぃ wi うぇ we うぉ uxo しぇ she じぇ je ちぇ che つぁ tsa ふゅ fyu ゔ vu ゔぁ va ゔぃ vi ゔぇ ve ゔぉ vo \
    どぅ dwu とぅ twu ぁ xa ぃ xi ぅ xu ぇ xe ぉ xo ゃ xya ゅ xyu ょ xyo \
    ー - 、 , 。 . ？ ? ！ ! 「 [ 」 ] ・ z/ … z. → zl ← zh ↑ zk ↓ zj 〜 z- 『 z[ 』 z]";

/// Kana with the keys for it.
pub type Unit = (String, String);

pub struct Keys(HashMap<String, String>);

impl Default for Keys {
    fn default() -> Self {
        let mut table = HashMap::new();
        for (consonant, row) in ROWS {
            for (kana, vowel) in row.chars().zip("aiueo".chars()) {
                table.insert(kana.to_string(), format!("{consonant}{vowel}"));
            }
        }
        for (keys, base) in GLIDES {
            for (small, vowel) in "ゃゅょ".chars().zip("auo".chars()) {
                table.insert(format!("{base}{small}"), format!("{keys}{vowel}"));
            }
        }
        let others: Vec<&str> = OTHERS.split_whitespace().collect();
        for pair in others.chunks_exact(2) {
            table.insert(pair[0].into(), pair[1].into());
        }
        for c in "0123456789+*/=()".chars() {
            table.insert(c.to_string(), c.to_string());
        }
        Self(table)
    }
}

impl Keys {
    /// Pieces of the reading with their keys; None when it cannot be typed so.
    pub fn units(&self, reading: &str) -> Option<Vec<Unit>> {
        let reading: Vec<char> = reading.chars().collect();
        let mut found: Vec<Unit> = Vec::new();
        let (mut at, mut doubled) = (0, false);
        while at < reading.len() {
            if reading[at] == 'っ' && !doubled {
                (at, doubled) = (at + 1, true);
                continue;
            }
            let kana = [2, 1]
                .into_iter()
                .filter_map(|length| Some(reading.get(at..at + length)?.iter().collect::<String>()))
                .find_map(|kana| Some((self.0.get(&kana)?, kana)));
            if doubled {
                doubled = false;
                match kana.filter(|(keys, _)| keys.starts_with(|c| "kgsztdhbpmrjcfw".contains(c))) {
                    None => found.push(("っ".into(), "xtu".into())),
                    Some((keys, kana)) => {
                        at += kana.chars().count();
                        found.push((format!("っ{kana}"), format!("{}{keys}", &keys[..1])));
                    }
                }
                continue;
            }
            if reading[at] == 'ん' {
                // The app takes n' for ん wherever another n or a vowel would join it.
                let alone = reading
                    .get(at + 1)
                    .is_some_and(|next| !"あいうえおなにぬねのやゆよん".contains(*next));
                found.push(("ん".into(), if alone { "n" } else { "n'" }.into()));
                at += 1;
                continue;
            }
            let (keys, kana) = kana?;
            at += kana.chars().count();
            found.push((kana, keys.clone()));
        }
        if doubled {
            found.push(("っ".into(), "xtu".into()));
        }
        Some(found)
    }
}

/// The reading and the keys of the pieces.
pub fn joined(pieces: &[Unit]) -> (String, String) {
    let kana = pieces.iter().map(|(kana, _)| kana.as_str()).collect();
    (kana, pieces.iter().map(|(_, keys)| keys.as_str()).collect())
}

/// Every point before the end where typing may stop: the reading so far, the keys
/// so far and those of them that are not kana yet.
pub fn beginnings(pieces: &[Unit]) -> Vec<(String, String, String)> {
    let mut found = Vec::new();
    for (at, (_, keys)) in pieces.iter().enumerate().skip(1) {
        let (reading, before) = joined(&pieces[..at]);
        // A single n would count as ん, and ' alone says nothing.
        let partly = !keys.starts_with('n')
            && keys.starts_with(|c: char| c.is_ascii_alphabetic())
            && !before.ends_with('n');
        found.push((reading.clone(), before.clone(), String::new()));
        if partly {
            for length in 1..keys.len() {
                let part = &keys[..length];
                found.push((reading.clone(), format!("{before}{part}"), part.into()));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readings_are_typed_as_the_app_takes_them() {
        let keys = Keys::default();
        for (reading, typed) in [
            ("きって", "kitte"),
            ("こんな", "kon'na"),
            ("かんい", "kan'i"),
            ("まっちゃ", "maccha"),
            ("ふぁいる", "fairu"),
            ("でーた", "de-ta"),
            ("あっ", "axtu"),
            ("3じ", "3zi"),
        ] {
            let found = joined(&keys.units(reading).unwrap());
            assert_eq!(found, (reading.to_owned(), typed.to_owned()));
        }
        assert!(keys.units("漢字").is_none());
        let found = beginnings(&keys.units("きって").unwrap());
        let wanted = [("き", "ki", ""), ("き", "kit", "t"), ("き", "kitt", "tt")];
        assert_eq!(found.len(), 3);
        for ((a, b, c), one) in found.iter().zip(wanted) {
            assert_eq!((a.as_str(), b.as_str(), c.as_str()), one);
        }
    }
}
