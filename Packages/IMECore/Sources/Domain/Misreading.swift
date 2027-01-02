import Foundation

/// Readings that may have been meant instead of the one that was typed. This only
/// says which mistakes are likely; whether one makes better sense is for the engine.
public enum Misreading {
    public static let preferenceKey = Preferences.correctionCandidates.key
    /// Longer text would take noticeable time to compare.
    public static let longest = 16
    /// At most this many readings are compared for one conversion.
    public static let most = 140

    public struct Correction: Equatable, Sendable {
        public let reading: String
        /// 0 for a widespread mistake that is no word of its own; more for less likely ones.
        public let cost: Double
        /// The word that was meant, when the mistake is known for that one.
        public let surface: String?
        public init(reading: String, cost: Double, surface: String? = nil) { self.reading = reading; self.cost = cost; self.surface = surface }
    }

    /// `typed` are the keys behind the reading, and `spelled` turns keys into kana.
    public static func corrections(of reading: String, typed: String? = nil, spelled: (String) -> String? = { _ in nil }) -> [Correction] {
        let text = Array(reading)
        // Nearly any two kana are one slip away from some word.
        guard (3...longest).contains(text.count), text.allSatisfy({ isKana($0) || isLetter($0) }) else { return [] }
        var found: [String: Double] = [:]
        func add(_ value: String, _ cost: Double) {
            guard value != reading, let first = value.first, !"ーっんゃゅょぁぃぅぇぉ".contains(first), value.count <= longest + 1, value.allSatisfy(isKana) else { return }
            found[value] = min(cost, found[value] ?? .infinity)
        }
        for (wrong, right, _) in known where reading.contains(wrong) { add(reading.replacingOccurrences(of: wrong, with: right), 0) }
        if text.allSatisfy(isKana) { kana(text, add) }
        if let typed { keys(Array(typed), leftover: text.contains(where: isLetter)) { keys, cost in if let value = spelled(keys) { add(value, cost) } } }
        let surface = known.first { $0.wrong == reading }
        return found.map { Correction(reading: $0.key, cost: $0.value, surface: $0.key == surface?.right ? surface?.surface : nil) }.sorted { ($0.cost, $0.reading) < ($1.cost, $1.reading) }.prefix(most).map { $0 }
    }
    static func isKana(_ character: Character) -> Bool { ("ぁ"..."ゖ").contains(character) || character == "ー" }
    static func isLetter(_ character: Character) -> Bool { character.isASCII && character.isLetter }

    /// Common misreadings and misspellings. The wrong ones are not words that anybody
    /// would mean, though a dictionary may list some of them as variants.
    public static let known: [(wrong: String, right: String, surface: String)] = [
        ("ふいんき", "ふんいき", "雰囲気"), ("うるおぼえ", "うろおぼえ", "うろ覚え"), ("だいがえ", "だいたい", "代替"), ("ぞくがら", "つづきがら", "続柄"),
        ("しゅつのう", "すいとう", "出納"), ("じゅんぷうまんぽ", "じゅんぷうまんぱん", "順風満帆"), ("きじゃく", "ぜいじゃく", "脆弱"), ("ぼんれい", "はんれい", "凡例"),
        ("かんつい", "かんすい", "完遂"), ("ひとだんらく", "いちだんらく", "一段落"), ("みぞうゆう", "みぞう", "未曽有"), ("しゅみれーしょん", "しみゅれーしょん", "シミュレーション"),
        ("こみにゅけーしょん", "こみゅにけーしょん", "コミュニケーション"), ("あぼがど", "あぼかど", "アボカド"), ("ばとみんとん", "ばどみんとん", "バドミントン"),
        ("でぃすくとっぷ", "ですくとっぷ", "デスクトップ"), ("こんにちわ", "こんにちは", "こんにちは"), ("こんばんわ", "こんばんは", "こんばんは")
    ]

    /// Kana that sound alike, or nearly so.
    private static let sounds: [Character: String] = ["は": "わ", "わ": "は", "を": "お", "お": "をう", "う": "お", "え": "いへ", "い": "え", "へ": "え",
                                                      "ず": "づ", "づ": "ず", "じ": "ぢ", "ぢ": "じ", "ー": "う"]
    private static let voices = ["かが", "きぎ", "くぐ", "けげ", "こご", "さざ", "しじ", "すず", "せぜ", "そぞ", "ただ", "ちぢ", "つづ", "てで", "とど",
                                 "はばぱ", "ひびぴ", "ふぶぷ", "へべぺ", "ほぼぽ", "やゃ", "ゆゅ", "よょ", "つっ", "あぁ", "いぃ", "うぅ", "えぇ", "おぉ"]
    private static let rows = ["あいうえお", "かきくけこ", "がぎぐげご", "さしすせそ", "ざじずぜぞ", "たちつてと", "だぢづでど", "なにぬねの", "はひふへほ",
                               "ばびぶべぼ", "ぱぴぷぺぽ", "まみむめも", "らりるれろ"]
    private static func related(_ groups: [String]) -> [Character: [Character]] {
        var result: [Character: [Character]] = [:]
        for group in groups { for character in group { result[character, default: []] += group.filter { $0 != character } } }
        return result
    }
    private static let marks = related(voices), vowels = related(rows)

    private static func kana(_ text: [Character], _ add: (String, Double) -> Void) {
        func replacing(_ range: Range<Int>, _ new: [Character]) -> String {
            var changed = text
            changed.replaceSubrange(range, with: new)
            return String(changed)
        }
        for (index, character) in text.enumerated() {
            let here = index..<(index + 1)
            for other in sounds[character] ?? "" { add(replacing(here, [other]), 0.5) }
            for other in marks[character] ?? [] { add(replacing(here, [other]), 2) }
            if "っーうん".contains(character) || index > 0 && text[index - 1] == character { add(replacing(here, []), 1.5) }
            if index + 1 < text.count { add(replacing(index..<(index + 2), [text[index + 1], character]), 2) }
            // In a longer text some other vowel nearly always makes some sense.
            if text.count <= 8 { for other in vowels[character] ?? [] { add(replacing(here, [other]), 3) } }
            for other in "っーうん" { add(replacing((index + 1)..<(index + 1), [other]), 1.5) }
        }
    }

    private static let neighbours: [Character: String] = {
        let keyboard = ["qwertyuiop", "asdfghjkl", "zxcvbnm"].map(Array.init)
        var result: [Character: String] = [:]
        for (row, keys) in keyboard.enumerated() {
            for (column, key) in keys.enumerated() {
                // Each row is shifted to the right by about half a key.
                let near = [(row, column - 1), (row, column + 1), (row - 1, column), (row - 1, column + 1), (row + 1, column - 1), (row + 1, column)]
                result[key] = String(near.compactMap { keyboard.indices.contains($0) && keyboard[$0].indices.contains($1) ? keyboard[$0][$1] : nil })
            }
        }
        return result
    }()
    /// Slips of the fingers. Letters left over show about where one happened.
    private static func keys(_ typed: [Character], leftover: Bool, _ add: (String, Double) -> Void) {
        guard typed.count <= longest * 3 else { return }
        for index in typed.indices {
            if index + 1 < typed.count, typed[index] != typed[index + 1] {
                var swapped = typed; swapped.swapAt(index, index + 1); add(String(swapped), leftover ? 1 : 2)
            }
            guard leftover else { continue }
            var without = typed; without.remove(at: index); add(String(without), 1.5)
            for other in neighbours[typed[index]] ?? "" { var changed = typed; changed[index] = other; add(String(changed), 1.5) }
            if !"aiueo".contains(typed[index]) { for vowel in "aiueo" { var more = typed; more.insert(vowel, at: index + 1); add(String(more), 2) } }
        }
    }
}
