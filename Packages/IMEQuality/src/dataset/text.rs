//! Text as the sets have it: one normal form, sentences apart, and nothing that
//! could tell who somebody is.
use unicode_normalization::UnicodeNormalization;

pub fn is_kanji(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '々')
}

/// Letters of the spelling before 1946 and 1949: the kana ゐ and ゑ, and the old forms of
/// kanji that have a new one. Not every old form is here, only those that are met.
const OLD: &str = "ゐゑヰヱ亞惡壓圍醫爲壹隱營榮衞驛圓鹽應歐毆櫻假價畫會囘壞懷繪擴殼覺學嶽樂勸卷歡罐觀關陷巖顏歸氣龜僞戲犧舊據擧峽挾狹曉區驅勳徑惠揭溪經繼莖螢輕鷄藝擊缺儉劍圈檢權獻縣險顯驗嚴效廣恆鑛號國濟碎齋劑雜參慘棧蠶贊殘絲齒兒辭濕實舍寫釋壽收從澁獸縱肅處敍將稱燒證奬條乘淨剩疊孃讓釀囑觸寢愼眞晉盡圖粹醉隨髓數樞聲靜齊攝竊專戰淺潛纖踐錢禪雙壯搜插爭總莊裝騷藏臟屬續墮體對帶滯臺瀧擇澤單擔膽團彈斷癡遲晝蟲鑄廳聽敕鎭遞鐵轉點傳黨盜燈當鬪獨讀屆繩貳惱腦霸廢拜賣麥發髮拔蠻祕濱甁拂佛倂竝變邊辨辯瓣舖步寶豐襃沒飜萬滿默譯藥與豫餘譽搖樣謠來賴亂覽兩獵綠淚壘勵禮隸靈齡曆歷戀爐勞樓祿錄灣虛卽旣槪敎靑淸黑德奧";

pub fn is_old_spelling(c: char) -> bool {
    OLD.contains(c)
}

pub fn is_hiragana(c: char) -> bool {
    matches!(c, 'ぁ'..='ゖ' | 'ー')
}

pub fn is_katakana(c: char) -> bool {
    matches!(c, 'ァ'..='ヶ' | 'ー')
}

/// Katakana as hiragana; everything else stays.
pub fn hiragana(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'ァ'..='ヶ' => char::from_u32(c as u32 - 0x60).unwrap_or(c),
            _ => c,
        })
        .collect()
}

/// Marks that the earlier sets leave out of a sentence (`sentences._bare`).
pub fn is_mark(c: char) -> bool {
    matches!(c, '。' | '、' | '！' | '？' | '「' | '」')
}

/// What may stand beside kana and kanji in the mixed inputs.
pub fn is_symbol(c: char) -> bool {
    matches!(
        c,
        '%' | '.' | ',' | '・' | '-' | '&' | '+' | '/' | ':' | '~'
    )
}

pub fn is_plain(c: char) -> bool {
    is_kanji(c) || is_hiragana(c) || is_katakana(c)
}

/// NFKC, but with the marks as a Japanese keyboard gives them, and no spaces.
pub fn tidy(text: &str) -> String {
    text.nfkc()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '!' => '！',
            '?' => '？',
            '｡' => '。',
            '､' => '、',
            _ => c,
        })
        .collect()
}

pub fn bare(text: &str) -> String {
    text.chars().filter(|&c| !is_mark(c)).collect()
}

/// The same for readings that differ only in how they are written: `skeleton` of
/// generate.py.
pub fn skeleton(reading: &str) -> String {
    let kana: String = hiragana(reading).nfc().filter(|&c| c != 'ー').collect();
    kana.chars()
        .map(|c| match c {
            'ぁ' => 'あ',
            'ぃ' => 'い',
            'ぅ' => 'う',
            'ぇ' => 'え',
            'ぉ' => 'お',
            'ゃ' => 'や',
            'ゅ' => 'ゆ',
            'ょ' => 'よ',
            'っ' => 'つ',
            'ゎ' => 'わ',
            'ゔ' => 'ぶ',
            'づ' => 'ず',
            'ぢ' => 'じ',
            _ => c,
        })
        .collect()
}

/// The sentences of a text, each with the mark that ends it. A mark inside of
/// brackets ends nothing. With `whole`, what has no such end is left out.
pub fn sentences(text: &str, whole: bool) -> Vec<String> {
    let mut found = Vec::new();
    for line in text.lines() {
        let (mut current, mut depth) = (String::new(), 0i32);
        let mut rest = line.chars().peekable();
        while let Some(c) = rest.next() {
            current.push(c);
            match c {
                '「' | '『' | '（' | '(' => depth += 1,
                '」' | '』' | '）' | ')' => depth -= 1,
                '。' | '！' | '？' | '!' | '?' if depth <= 0 => {
                    // ！？ and 。」 stay together.
                    if rest.peek().is_none_or(|next| !"。！？!?".contains(*next)) {
                        found.push(std::mem::take(&mut current));
                        depth = 0;
                    }
                }
                _ => {}
            }
        }
        if !whole && !current.trim().is_empty() {
            found.push(current);
        }
    }
    found
        .iter()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Signs that a text could lead to somebody: addresses, numbers to call, handles.
pub fn has_contact(text: &str) -> bool {
    let plain: String = text.nfkc().collect::<String>().to_lowercase();
    let digits = plain
        .split(|c: char| !(c.is_ascii_digit() || c == '-'))
        .map(|run| run.chars().filter(char::is_ascii_digit).count())
        .max();
    let words = [
        "http",
        "www.",
        "@",
        "〒",
        ".com",
        ".jp",
        ".net",
        ".org",
        "電話番号は",
        "住所は",
    ];
    digits.unwrap_or(0) >= 7 || words.iter().any(|word| plain.contains(word))
}

/// 「 and 」 in pairs.
pub fn balanced(text: &str) -> bool {
    let mut depth = 0;
    for c in text.chars() {
        depth += match c {
            '「' => 1,
            '」' => -1,
            _ => 0,
        };
        if !(0..=1).contains(&depth) {
            return false;
        }
    }
    depth == 0
}

/// Kana with the small ones that belong to them: what a finger slip drops, doubles
/// or swaps.
pub fn moras(reading: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for c in reading.chars() {
        match found.last_mut() {
            Some(last) if "ぁぃぅぇぉゃゅょゎ".contains(c) => last.push(c),
            _ => found.push(c.to_string()),
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_has_one_form() {
        assert_eq!(tidy("ﾃｽﾄ です!　１０％"), "テストです！10%");
        assert_eq!(bare("「はい、そうです。」"), "はいそうです");
        assert_eq!(skeleton("コーヒー"), "こひ");
        assert_eq!(moras("きょうはっか"), ["きょ", "う", "は", "っ", "か"]);
    }

    #[test]
    fn the_old_spelling_is_known() {
        assert!("うちくだかれてゐる".chars().any(is_old_spelling));
        assert!("同條".chars().any(is_old_spelling));
        assert!(!"同条に定める学校".chars().any(is_old_spelling));
    }

    #[test]
    fn sentences_end_at_marks_outside_of_brackets() {
        let text = "「行く。帰る。」と言った。本当？！まだ";
        assert_eq!(
            sentences(text, false),
            ["「行く。帰る。」と言った。", "本当？！", "まだ"]
        );
        assert_eq!(sentences(text, true).len(), 2);
        assert!(balanced("「あ」い") && !balanced("あ」い") && !balanced("「あ"));
    }

    #[test]
    fn contacts_are_seen() {
        for text in [
            "０９０-1234-5678です",
            "a@example.com",
            "https://example.com/",
            "〒100",
        ] {
            assert!(has_contact(text), "{text}");
        }
        assert!(!has_contact("2026年12月31日に3,000円"));
    }
}
