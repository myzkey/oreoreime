import Foundation

/// Places in a text that are likely mistakes, each with a fix and the reason for it.
/// Nothing here changes text: the user is shown the fixes and chooses one or none.
/// The rules are written by hand for this project and need nothing but the text
/// itself. Every rule leaves alone what it cannot tell apart from correct Japanese,
/// so it rather misses a mistake than flags a right expression. See docs/proofreading.md.
public enum Proofreader {
    public static let preferenceKey = Preferences.proofreading.key
    /// Longer text is not looked at.
    public static let longest = 400

    public enum Kind: String, CaseIterable, Sendable { case repeated, particles, raNuki, redundant, misconversion }

    public struct Suggestion: Equatable, Sendable {
        public let kind: Kind
        /// In characters of the text that was checked.
        public let range: Range<Int>
        public let original: String
        public let replacement: String
        /// Short, in Japanese, for the user.
        public let reason: String
        public init(kind: Kind, range: Range<Int>, original: String, replacement: String, reason: String) {
            self.kind = kind; self.range = range; self.original = original; self.replacement = replacement; self.reason = reason
        }
        public func applied(to text: String) -> String { Proofreader.applying([self], to: text) }
    }

    /// A fixed phrase that is nearly always a mistake, and what to write instead.
    public struct Phrase: Sendable {
        public let kind: Kind, wrong: String, right: String, reason: String
        /// The phrase is right when one of these follows it.
        public var unlessFollowedBy: [String] = []
        /// Only at the start of the text or after punctuation.
        public var atStart = false
    }

    public static func suggestions(in text: String) -> [Suggestion] {
        let characters = Array(text)
        guard !characters.isEmpty, characters.count <= longest else { return [] }
        var found = repeatedParticles(characters) + particlePairs(characters) + raNuki(characters)
        for phrase in phrases { found += matches(of: phrase, in: characters) }
        var seen = Set<String>()
        return found.sorted { ($0.range.lowerBound, -$0.range.count, $0.replacement) < ($1.range.lowerBound, -$1.range.count, $1.replacement) }
            .filter { seen.insert("\($0.range)\($0.replacement)").inserted }
    }

    /// Each fix in turn, leaving out one that overlaps a fix before it.
    public static func applying(_ suggestions: [Suggestion], to text: String) -> String {
        var characters = Array(text), taken: [Range<Int>] = []
        let chosen = suggestions.sorted { $0.range.lowerBound < $1.range.lowerBound }.filter { suggestion in
            guard suggestion.range.upperBound <= characters.count, !taken.contains(where: { $0.overlaps(suggestion.range) }) else { return false }
            taken.append(suggestion.range); return true
        }
        for suggestion in chosen.reversed() { characters.replaceSubrange(suggestion.range, with: Array(suggestion.replacement)) }
        return String(characters)
    }

    static func isHiragana(_ character: Character) -> Bool { ("ぁ"..."ゖ").contains(character) || character == "ゝ" || character == "ゞ" }
    static func isPunctuation(_ character: Character) -> Bool { "、。，．,.!?！？「」『』（）()・…　 \n".contains(character) }

    private static let particles: Set<Character> = ["の", "が", "を", "に", "で", "は", "へ", "と", "も"]

    /// 「私のの本」「本をを読む」. A particle twice is a slip, but 「ののしる」
    /// 「それががんばる」「すもももももも」 are not, so what surrounds it has to be
    /// other than hiragana. を is never part of a word.
    static func repeatedParticles(_ text: [Character]) -> [Suggestion] {
        var result: [Suggestion] = []
        for index in text.indices.dropLast() where text[index] == text[index + 1] {
            let character = text[index], end = index + 2
            // Three or more, like 「ははは」 or 「、、、」, are meant.
            guard index == 0 || text[index - 1] != character, end == text.count || text[end] != character else { continue }
            let before = index > 0 ? text[index - 1] : nil, after = end < text.count ? text[end] : nil
            let reason: String
            if character == "、" {
                reason = "読点が続いています"
            } else if particles.contains(character) {
                guard let before, !isPunctuation(before) else { continue }
                let surrounded = !isHiragana(before) && (after.map { !isHiragana($0) } ?? true)
                let allowed = switch character {
                case "を": true
                case "が": after.map { !isHiragana($0) } ?? true
                default: surrounded
                }
                guard allowed else { continue }
                reason = "助詞「\(character)」が続いています"
            } else { continue }
            result.append(Suggestion(kind: .repeated, range: index..<end, original: String([character, character]), replacement: String(character), reason: reason))
        }
        return result
    }

    /// 「本がを読む」: two case particles in a row, of which one is too many. Which
    /// one is meant cannot be told, so both ways are offered. Only between words that
    /// are not hiragana: 「年をとる」「家をでる」「痛みをがまん」 are right.
    static func particlePairs(_ text: [Character]) -> [Suggestion] {
        var result: [Suggestion] = []
        guard text.count >= 3 else { return [] }
        for index in 1..<(text.count - 1) {
            let first = text[index], second = text[index + 1], end = index + 2
            guard first != second, wrongPairs[first]?.contains(second) == true, !isHiragana(text[index - 1]), !isPunctuation(text[index - 1]),
                  end == text.count || !isHiragana(text[end]) else { continue }
            let reason = "助詞「\(first)」「\(second)」が続いています"
            for kept in [first, second] {
                result.append(Suggestion(kind: .particles, range: index..<end, original: String([first, second]), replacement: String(kept), reason: reason))
            }
        }
        return result
    }
    /// The particles that cannot follow each other. 「には」「での」「へも」 can.
    private static let wrongPairs: [Character: Set<Character>] = [
        "が": ["を", "に", "で", "へ", "は"], "を": ["が", "に", "で", "へ", "は"],
        "に": ["が", "を"], "で": ["が", "を"], "へ": ["が", "を"]
    ]

    /// 「見れる」 for 「見られる」. Only verbs that end in -iru or -eru and are
    /// written with their kanji: 「見れば」 is right, and kana alone say too little.
    static func raNuki(_ text: [Character]) -> [Suggestion] {
        var result: [Suggestion] = []
        for stem in raNukiStems {
            let wrong = Array(stem + "れ")
            for start in occurrences(of: wrong, in: text) {
                let end = start + wrong.count
                guard end < text.count, "るなまたて".contains(text[end]) else { continue }
                // 「出来れる」 is no word, and 「出来」 is not 「来」.
                if stem == "来", start > 0, text[start - 1] == "出" { continue }
                result.append(Suggestion(kind: .raNuki, range: start..<end, original: String(wrong), replacement: stem + "られ",
                                         reason: "ら抜き言葉（\(stem)られる）"))
            }
        }
        return result
    }
    static let raNukiStems = [
        "見", "来", "着", "寝", "出", "生き", "起き", "借り", "降り", "浴び", "信じ", "感じ", "閉じ",
        "食べ", "調べ", "比べ", "逃げ", "投げ", "覚え", "考え", "教え", "答え", "変え", "決め", "止め", "辞め", "始め",
        "集め", "続け", "受け", "助け", "見せ", "乗せ"
    ]

    private static func occurrences(of pattern: [Character], in text: [Character]) -> [Int] {
        guard !pattern.isEmpty, pattern.count <= text.count else { return [] }
        return (0...(text.count - pattern.count)).filter { start in text[start..<(start + pattern.count)].elementsEqual(pattern) }
    }
    static func matches(of phrase: Phrase, in text: [Character]) -> [Suggestion] {
        let wrong = Array(phrase.wrong)
        return occurrences(of: wrong, in: text).compactMap { start in
            let end = start + wrong.count, rest = String(text[end...])
            if phrase.unlessFollowedBy.contains(where: rest.hasPrefix) { return nil }
            if phrase.atStart, start > 0, !isPunctuation(text[start - 1]) { return nil }
            return Suggestion(kind: phrase.kind, range: start..<end, original: phrase.wrong, replacement: phrase.right, reason: phrase.reason)
        }
    }

    /// Written for this project. A phrase that is also right in some sentence is
    /// either guarded or left out.
    public static let phrases: [Phrase] = [
        // The same word twice.
        Phrase(kind: .repeated, wrong: "ですです", right: "です", reason: "「です」が続いています"),
        Phrase(kind: .repeated, wrong: "でしたでした", right: "でした", reason: "「でした」が続いています"),
        Phrase(kind: .repeated, wrong: "ましたました", right: "ました", reason: "「ました」が続いています"),
        Phrase(kind: .repeated, wrong: "ませんません", right: "ません", reason: "「ません」が続いています"),
        // Saying the same thing twice. Some are said for emphasis, so they are only offered.
        Phrase(kind: .redundant, wrong: "頭痛が痛", right: "頭が痛", reason: "重ね言葉（頭痛＝頭が痛い）"),
        Phrase(kind: .redundant, wrong: "馬から落馬", right: "落馬", reason: "重ね言葉（落馬＝馬から落ちる）"),
        Phrase(kind: .redundant, wrong: "後で後悔", right: "後悔", reason: "重ね言葉（後悔＝後で悔やむ）"),
        Phrase(kind: .redundant, wrong: "一番最初", right: "最初", reason: "重ね言葉（最＝一番）"),
        Phrase(kind: .redundant, wrong: "一番最後", right: "最後", reason: "重ね言葉（最＝一番）"),
        Phrase(kind: .redundant, wrong: "まず最初に", right: "最初に", reason: "重ね言葉（まず＝最初に）"),
        Phrase(kind: .redundant, wrong: "まず初めに", right: "初めに", reason: "重ね言葉（まず＝初めに）"),
        Phrase(kind: .redundant, wrong: "必ず必要", right: "必要", reason: "重ね言葉（必＝必ず）"),
        Phrase(kind: .redundant, wrong: "今の現状", right: "現状", reason: "重ね言葉（現状＝今の状態）"),
        Phrase(kind: .redundant, wrong: "違和感を感じ", right: "違和感を覚え", reason: "重ね言葉（感が重なる）"),
        Phrase(kind: .redundant, wrong: "被害を被る", right: "被害を受ける", reason: "重ね言葉（被が重なる）"),
        Phrase(kind: .redundant, wrong: "被害を被っ", right: "被害を受け", reason: "重ね言葉（被が重なる）"),
        Phrase(kind: .redundant, wrong: "被害を被り", right: "被害を受け", reason: "重ね言葉（被が重なる）"),
        Phrase(kind: .redundant, wrong: "犯罪を犯", right: "罪を犯", reason: "重ね言葉（犯が重なる）"),
        Phrase(kind: .redundant, wrong: "返事を返す", right: "返事をする", reason: "重ね言葉（返が重なる）"),
        Phrase(kind: .redundant, wrong: "返事を返し", right: "返事をし", reason: "重ね言葉（返が重なる）"),
        Phrase(kind: .redundant, wrong: "過半数を超え", right: "過半数を占め", reason: "重ね言葉（過＝超える）"),
        Phrase(kind: .redundant, wrong: "製造メーカー", right: "メーカー", reason: "重ね言葉（メーカー＝製造元）"),
        Phrase(kind: .redundant, wrong: "炎天下の下", right: "炎天下", reason: "重ね言葉（下が重なる）", unlessFollowedBy: ["町", "旬", "地", "部"]),
        Phrase(kind: .redundant, wrong: "元旦の朝", right: "元旦", reason: "重ね言葉（旦＝朝）"),
        Phrase(kind: .redundant, wrong: "古来から", right: "古来", reason: "重ね言葉（古来＝昔から）"),
        Phrase(kind: .redundant, wrong: "募金を募", right: "寄付を募", reason: "重ね言葉（募が重なる）"),
        Phrase(kind: .redundant, wrong: "挙式を挙げ", right: "式を挙げ", reason: "重ね言葉（挙が重なる）"),
        Phrase(kind: .redundant, wrong: "各位様", right: "各位", reason: "重ね言葉（各位は敬称）"),
        Phrase(kind: .redundant, wrong: "各位殿", right: "各位", reason: "重ね言葉（各位は敬称）"),
        Phrase(kind: .redundant, wrong: "お体をご自愛", right: "ご自愛", reason: "重ね言葉（自愛＝体を大切に）"),
        Phrase(kind: .redundant, wrong: "お体ご自愛", right: "ご自愛", reason: "重ね言葉（自愛＝体を大切に）"),
        Phrase(kind: .redundant, wrong: "すべて全部", right: "全部", reason: "重ね言葉（すべて＝全部）"),
        Phrase(kind: .redundant, wrong: "あらかじめ予約", right: "予約", reason: "重ね言葉（予＝あらかじめ）"),
        Phrase(kind: .redundant, wrong: "あらかじめ予告", right: "予告", reason: "重ね言葉（予＝あらかじめ）"),
        // Misconversions and misused idioms.
        Phrase(kind: .misconversion, wrong: "始めまして", right: "初めまして", reason: "あいさつは「初めまして」"),
        Phrase(kind: .misconversion, wrong: "以外と", right: "意外と", reason: "「思いのほか」なら「意外と」", atStart: true),
        Phrase(kind: .misconversion, wrong: "的を得", right: "的を射", reason: "慣用句は「的を射る」"),
        Phrase(kind: .misconversion, wrong: "汚名挽回", right: "汚名返上", reason: "「汚名返上」か「名誉挽回」"),
        Phrase(kind: .misconversion, wrong: "熱にうなされ", right: "熱に浮かされ", reason: "慣用句は「熱に浮かされる」"),
        Phrase(kind: .misconversion, wrong: "足元をすくわれ", right: "足をすくわれ", reason: "慣用句は「足をすくわれる」"),
        Phrase(kind: .misconversion, wrong: "怒り心頭に達", right: "怒り心頭に発", reason: "慣用句は「怒り心頭に発する」"),
        Phrase(kind: .misconversion, wrong: "取りつく暇", right: "取りつく島", reason: "慣用句は「取りつく島もない」"),
        Phrase(kind: .misconversion, wrong: "取り付く暇", right: "取り付く島", reason: "慣用句は「取り付く島もない」"),
        Phrase(kind: .misconversion, wrong: "押しも押されぬ", right: "押しも押されもせぬ", reason: "慣用句は「押しも押されもせぬ」"),
        Phrase(kind: .misconversion, wrong: "愛想を振りま", right: "愛嬌を振りま", reason: "慣用句は「愛嬌を振りまく」"),
        Phrase(kind: .misconversion, wrong: "一同に会す", right: "一堂に会す", reason: "「一堂（同じ場所）に会する」"),
        Phrase(kind: .misconversion, wrong: "絶対絶命", right: "絶体絶命", reason: "四字熟語は「絶体絶命」"),
        Phrase(kind: .misconversion, wrong: "五里夢中", right: "五里霧中", reason: "四字熟語は「五里霧中」"),
        Phrase(kind: .misconversion, wrong: "短刀直入", right: "単刀直入", reason: "四字熟語は「単刀直入」"),
        Phrase(kind: .misconversion, wrong: "危機一発", right: "危機一髪", reason: "四字熟語は「危機一髪」"),
        Phrase(kind: .misconversion, wrong: "異句同音", right: "異口同音", reason: "四字熟語は「異口同音」"),
        Phrase(kind: .misconversion, wrong: "心気一転", right: "心機一転", reason: "四字熟語は「心機一転」"),
        Phrase(kind: .misconversion, wrong: "自我自賛", right: "自画自賛", reason: "四字熟語は「自画自賛」"),
        Phrase(kind: .misconversion, wrong: "無我無中", right: "無我夢中", reason: "四字熟語は「無我夢中」"),
        Phrase(kind: .misconversion, wrong: "温古知新", right: "温故知新", reason: "四字熟語は「温故知新」"),
        Phrase(kind: .misconversion, wrong: "厚顔無知", right: "厚顔無恥", reason: "四字熟語は「厚顔無恥」"),
        Phrase(kind: .misconversion, wrong: "興味深深", right: "興味津々", reason: "四字熟語は「興味津々」"),
        Phrase(kind: .misconversion, wrong: "責任転化", right: "責任転嫁", reason: "「転嫁」（ほかへなすりつける）"),
        Phrase(kind: .misconversion, wrong: "完壁", right: "完璧", reason: "「璧」は玉の意味（壁ではない）"),
        Phrase(kind: .misconversion, wrong: "専問", right: "専門", reason: "「専門」の誤字"),
        Phrase(kind: .misconversion, wrong: "講議", right: "講義", reason: "「講義」の誤字"),
        // Kana spelling.
        Phrase(kind: .misconversion, wrong: "こんにちわ", right: "こんにちは", reason: "「は」と書くのが一般的"),
        Phrase(kind: .misconversion, wrong: "こんばんわ", right: "こんばんは", reason: "「は」と書くのが一般的"),
        Phrase(kind: .misconversion, wrong: "ずらい", right: "づらい", reason: "「〜しづらい」（辛い）"),
        Phrase(kind: .misconversion, wrong: "とうり", right: "とおり", reason: "「通り」は「とおり」", unlessFollowedBy: ["ょ", "ゅ", "ん"]),
        Phrase(kind: .misconversion, wrong: "づつ", right: "ずつ", reason: "本則は「ずつ」", unlessFollowedBy: ["み"])
    ]
}
