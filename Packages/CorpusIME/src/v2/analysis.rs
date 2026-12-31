//! What the input may be, before any word is looked up: runs of one kind of
//! character, and for each run every kind of word it may be. An ambiguous run
//! keeps all of its hypotheses; none of them is chosen here, and none forbids
//! an edge. Nothing here knows of the engine.
use super::{
    candidate::{AnalyzedInput, Span},
    request::ConversionRequest,
};
use unicode_normalization::UnicodeNormalization;

/// The kind of one character of the normalized reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CharClass {
    Hiragana,
    /// Katakana that has no hiragana, such as ヷ or ・, kept by normalization.
    Katakana,
    /// ー, which belongs to the kana around it.
    LongVowel,
    Digit,
    /// ASCII letters, and the . _ - that letters keep as one run.
    Latin,
    Han,
    Symbol,
    /// Anything else, with the marks that belong to the character before.
    Other,
}
impl CharClass {
    pub fn of(c: char) -> Self {
        match c {
            'ぁ'..='ゖ' | 'ゝ' | 'ゞ' => Self::Hiragana,
            'ー' => Self::LongVowel,
            'ァ'..='ヺ' | 'ヽ' | 'ヾ' | 'ㇰ'..='ㇿ' => Self::Katakana,
            '0'..='9' | '０'..='９' => Self::Digit,
            'a'..='z' | 'A'..='Z' => Self::Latin,
            '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '々' => Self::Han,
            c if c.is_ascii_punctuation() || c.is_whitespace() => Self::Symbol,
            c if ('\u{2000}'..='\u{2bff}').contains(&c)
                || ('\u{3000}'..='\u{303f}').contains(&c) =>
            {
                Self::Symbol
            }
            _ => Self::Other,
        }
    }
    fn is_kana(self) -> bool {
        matches!(self, Self::Hiragana | Self::Katakana | Self::LongVowel)
    }
}

/// What a run of the input may be meant as. More than one may hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum InputKind {
    /// Ordinary words, compounds and inflected forms, looked up in a dictionary.
    General,
    /// A borrowed word, written in katakana.
    Loanword,
    /// A number.
    Number,
    /// Letters typed as letters, such as a name of a file or a word in English.
    Letters,
    /// Symbols, kept or converted by the special candidates.
    Symbols,
    /// Romaji typed but not yet made into kana, at the end of the input.
    Pending,
}

/// Characters of one class, as many as follow one another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub span: Span,
    pub class: CharClass,
}

/// One thing a part of the input may be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hypothesis {
    pub span: Span,
    pub kind: InputKind,
    /// Why, in a word: "drawn" for a ー inside, "typed" for katakana typed.
    pub because: &'static str,
}

/// The input with its runs and hypotheses.
#[derive(Clone, Debug, PartialEq)]
pub struct Analysis {
    pub input: AnalyzedInput,
    pub runs: Vec<Run>,
    pub hypotheses: Vec<Hypothesis>,
    /// Characters that were typed in katakana, before normalization.
    pub katakana_typed: Vec<bool>,
}

/// Small kana that mostly follow a syllable of a borrowed word: ファ, ティ, ウィ.
fn borrowed_pair(a: char, b: char) -> bool {
    matches!(
        (a, b),
        ('ふ', 'ぁ' | 'ぃ' | 'ぇ' | 'ぉ')
            | ('て' | 'で', 'ぃ' | 'ゅ')
            | ('う', 'ぃ' | 'ぇ' | 'ぉ')
            | ('ゔ', _)
            | ('し' | 'じ' | 'ち', 'ぇ')
            | ('と' | 'ど', 'ぅ')
    )
}

/// The longest borrowed word looked for inside a run, as in `patchwork`.
const LONGEST_LOANWORD: usize = 10;
/// Parts of a kana run that may be a borrowed word. Which part is the word is
/// not known before the dictionary is asked, so each is a hypothesis of its
/// own: what was typed in katakana; around a ー inside, up to four kana before
/// it and five after; around the small kana of borrowed words, likewise.
fn loanword_spans(
    input: &AnalyzedInput,
    run: Span,
    text: &[char],
    typed: &[bool],
) -> Vec<(Span, &'static str)> {
    let (start, end) = (run.start(), run.end());
    let mut found: Vec<(Span, &'static str)> = Vec::new();
    let mut push = |a: usize, b: usize, because| {
        if let Ok(span) = input.span(a, b) {
            if !found.iter().any(|(s, _)| *s == span) {
                found.push((span, because));
            }
        }
    };
    let mut at = start;
    while at < end {
        if typed[at] {
            let from = at;
            while at < end && (typed[at] || text[at - start] == 'ー') {
                at += 1;
            }
            push(from, at, "typed");
        } else {
            at += 1;
        }
    }
    let mut around = |middle: usize, after: usize, because| {
        for a in middle.saturating_sub(4).max(start)..middle.max(start + 1).min(end) {
            for b in (middle + after).min(end)..=(middle + 5).min(end) {
                if b > a + 1 && b - a <= LONGEST_LOANWORD {
                    push(a, b, because);
                }
            }
        }
    };
    for i in 1..text.len() {
        if text[i] == 'ー' {
            around(start + i, 1, "drawn");
        }
        if borrowed_pair(text[i - 1], text[i]) {
            around(start + i - 1, 2, "paired");
        }
    }
    found
}

impl Analysis {
    pub fn of(request: &ConversionRequest) -> Self {
        Self::new(request.reading(), request.given())
    }
    /// `given` is the input before normalization; only its katakana is used.
    pub fn new(reading: &str, given: &str) -> Self {
        let input = AnalyzedInput::new(reading);
        let chars: Vec<char> = reading.chars().collect();
        // NFC first, as the reading: then one character of each is one of the other.
        let given: Vec<char> = given.nfc().collect();
        let katakana_typed: Vec<bool> = if given.len() == chars.len() {
            given.iter().map(|c| ('ァ'..='ヶ').contains(c)).collect()
        } else {
            vec![false; chars.len()]
        };
        let mut runs = Vec::new();
        let mut start = 0;
        while start < chars.len() {
            let class = CharClass::of(chars[start]);
            let mut end = start + 1;
            while end < chars.len() {
                let next = CharClass::of(chars[end]);
                let same = next == class
                    || (class.is_kana() && next.is_kana())
                    || (class == CharClass::Latin && matches!(chars[end], '.' | '_' | '-'))
                    || !input.is_boundary(end);
                if !same {
                    break;
                }
                end += 1;
            }
            // Marks that belong to a character keep its run; runs end on boundaries.
            while !input.is_boundary(end) {
                end += 1;
            }
            let class = if class.is_kana()
                && chars[start..end]
                    .iter()
                    .any(|c| CharClass::of(*c) == CharClass::Hiragana)
            {
                CharClass::Hiragana
            } else {
                class
            };
            runs.push(Run {
                span: input.span(start, end).expect("runs end on boundaries"),
                class,
            });
            start = end;
        }
        let mut hypotheses = Vec::new();
        for (index, run) in runs.iter().enumerate() {
            let text = &chars[run.span.start()..run.span.end()];
            let mut add = |kind, because| {
                hypotheses.push(Hypothesis {
                    span: run.span,
                    kind,
                    because,
                })
            };
            match run.class {
                CharClass::Hiragana | CharClass::Katakana | CharClass::LongVowel => {
                    add(InputKind::General, "kana");
                    for (span, because) in loanword_spans(&input, run.span, text, &katakana_typed) {
                        hypotheses.push(Hypothesis {
                            span,
                            kind: InputKind::Loanword,
                            because,
                        });
                    }
                }
                CharClass::Digit => add(InputKind::Number, "digits"),
                CharClass::Latin => {
                    add(InputKind::Letters, "letters");
                    // Romaji not yet kana: a few lower-case consonants after kana, at the end.
                    let last = index + 1 == runs.len();
                    let after_kana = index > 0 && runs[index - 1].class.is_kana();
                    let consonants = text.len() <= 3
                        && text
                            .iter()
                            .all(|c| c.is_ascii_lowercase() && !"aiueo".contains(*c));
                    if last && after_kana && consonants {
                        add(InputKind::Pending, "romaji");
                    }
                }
                CharClass::Symbol => add(InputKind::Symbols, "symbols"),
                CharClass::Han | CharClass::Other => add(InputKind::General, "written"),
            }
        }
        Self {
            input,
            runs,
            hypotheses,
            katakana_typed,
        }
    }
    /// The hypotheses of one kind.
    pub fn of_kind(&self, kind: InputKind) -> impl Iterator<Item = &Hypothesis> {
        self.hypotheses.iter().filter(move |h| h.kind == kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(reading: &str, given: &str) -> Vec<(String, InputKind)> {
        let analysis = Analysis::new(reading, given);
        analysis
            .hypotheses
            .iter()
            .map(|h| (analysis.input.text(h.span), h.kind))
            .collect()
    }
    #[test]
    fn runs_cover_the_input_and_keep_marks_with_their_characters() {
        let analysis = Analysis::new("ㇷ\u{309A}あ12abc.txt→", "ㇷ\u{309A}あ12abc.txt→");
        let mut at = 0;
        for run in &analysis.runs {
            assert_eq!(run.span.start(), at);
            at = run.span.end();
        }
        assert_eq!(at, analysis.input.len());
        let classes: Vec<CharClass> = analysis.runs.iter().map(|r| r.class).collect();
        assert_eq!(
            classes,
            [
                CharClass::Hiragana,
                CharClass::Digit,
                CharClass::Latin,
                CharClass::Symbol
            ]
        );
    }
    #[test]
    fn ambiguous_runs_keep_every_hypothesis() {
        use InputKind::*;
        // A ー inside: a borrowed word, or ordinary words all the same. The
        // part that is the word is one of several hypotheses.
        let drawn = kinds("このこーひーを", "このこーひーを");
        assert_eq!(drawn[0], ("このこーひーを".into(), General));
        for part in ["こーひー", "このこーひー", "こー"] {
            assert!(drawn.contains(&(part.into(), Loanword)), "{part} {drawn:?}");
        }
        assert!(drawn
            .iter()
            .all(|(t, k)| *k == General || t.chars().count() <= 10));
        // Typed in katakana, but normalized to hiragana: that part exactly.
        let typed = kinds("ぱんをかう", "パンをかう");
        assert_eq!(
            typed,
            [("ぱんをかう".into(), General), ("ぱん".into(), Loanword)]
        );
        assert!(kinds("ふぁいる", "ふぁいる").contains(&("ふぁいる".into(), Loanword)));
        assert_eq!(kinds("あめ", "あめ"), [("あめ".into(), General)]);
        assert_eq!(
            kinds("かんじk", "かんじk"),
            [
                ("かんじ".into(), General),
                ("k".into(), Letters),
                ("k".into(), Pending)
            ]
        );
        assert_eq!(kinds("abc", "abc"), [("abc".into(), Letters)]);
        assert_eq!(
            kinds("2025ねん", "2025ねん"),
            [("2025".into(), Number), ("ねん".into(), General)]
        );
        assert_eq!(kinds("→", "→"), [("→".into(), Symbols)]);
        // Text whose normalization changes its length tells nothing of katakana.
        assert_eq!(Analysis::new("が", "か\u{3099}x").katakana_typed, [false]);
    }
}
