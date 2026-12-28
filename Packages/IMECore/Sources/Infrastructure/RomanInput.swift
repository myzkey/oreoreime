import Foundation

/// Incremental roman-to-kana editing, authored independently of any converter.
/// Cursor and deletion operate on visible graphemes; only pending roman letters
/// immediately before the cursor participate in the next transliteration.
public struct RomanInput {
    private var characters: [Character] = []
    private var cursor = 0
    private var nasalCarry: Int?
    public init() {}
    public var text: String { String(characters) }
    public var committedText: String { text.hasSuffix("n") ? String(text.dropLast()) + "ん" : text }
    public var cursorUTF16: Int { String(characters.prefix(cursor)).utf16.count }

    public mutating func insert(_ value: String) {
        for character in value {
            var start = cursor
            while start > 0, Self.isRoman(characters[start - 1]) { start -= 1 }
            var pending = String(characters[start..<cursor])
            if nasalCarry == cursor, "aiueoy".contains(character) { pending += "n" }
            nasalCarry = nil
            let mapped: String
            switch character {
            case "-": mapped = "ー"
            case ",": mapped = "、"
            case ".": mapped = "。"
            case "?": mapped = "？"
            case "!": mapped = "！"
            case "[": mapped = "「"
            case "]": mapped = "」"
            default: mapped = String(character)
            }
            pending += mapped
            let converted = Self.convert(Array(pending))
            characters.replaceSubrange(start..<cursor, with: converted.output)
            cursor = start + converted.output.count
            if converted.carry { nasalCarry = cursor }
        }
    }
    public mutating func deleteBackward() {
        nasalCarry = nil
        guard cursor > 0 else { return }
        cursor -= 1; characters.remove(at: cursor)
    }
    public mutating func move(_ delta: Int) {
        nasalCarry = nil
        // Avoid overflowing even for a client-provided extreme delta.
        if delta < 0 { cursor = delta < -cursor ? 0 : cursor + delta }
        else { cursor = delta > characters.count - cursor ? characters.count : cursor + delta }
    }
    public mutating func clear() { characters.removeAll(); cursor = 0; nasalCarry = nil }

    private static func isRoman(_ character: Character) -> Bool {
        character.asciiValue.map { (97...122).contains($0) } ?? false
    }

    private static func convert(_ input: [Character]) -> (output: [Character], carry: Bool) {
        var result: [Character] = [], i = 0, carry = false
        while i < input.count {
            let current = input[i]
            if current == "n", i + 1 < input.count {
                let next = input[i + 1]
                if next == "n" {
                    result.append("ん"); i += 2; carry = i == input.count; continue
                }
                if next == "'" { result.append("ん"); i += 2; continue }
                if !"aiueoy".contains(next) { result.append("ん"); i += 1; continue }
            }
            if i + 1 < input.count, current == input[i + 1], isRoman(current), !"aiueonxl".contains(current) {
                result.append("っ"); i += 1; continue
            }
            var matched = false
            for length in stride(from: min(4, input.count - i), through: 1, by: -1) {
                if let kana = table[String(input[i..<(i + length)])] {
                    result.append(contentsOf: kana); i += length; matched = true; break
                }
            }
            if matched { continue }
            result.append(current); i += 1
        }
        return (result, carry)
    }

    private static let table: [String: String] = {
        var result: [String: String] = [:]
        let vowels = Array("aiueo")
        let rows = ["": "あいうえお", "k": "かきくけこ", "g": "がぎぐげご", "s": "さしすせそ",
                    "z": "ざじずぜぞ", "t": "たちつてと", "d": "だぢづでど", "n": "なにぬねの",
                    "h": "はひふへほ", "b": "ばびぶべぼ", "p": "ぱぴぷぺぽ", "m": "まみむめも",
                    "r": "らりるれろ", "v": "ゔぁゔぃゔゔぇゔぉ"]
        for (prefix, row) in rows where prefix != "v" {
            for (vowel, kana) in zip(vowels, row) { result[prefix + String(vowel)] = String(kana) }
        }
        for (prefix, kana) in ["ky":"き", "gy":"ぎ", "sy":"し", "sh":"し", "zy":"じ", "jy":"じ", "j":"じ",
                               "ty":"ち", "ch":"ち", "cy":"ち", "dy":"ぢ", "ny":"に", "hy":"ひ", "by":"び",
                               "py":"ぴ", "my":"み", "ry":"り"] {
            for (vowel, suffix) in [("a","ゃ"), ("u","ゅ"), ("o","ょ")] { result[prefix + vowel] = kana + suffix }
        }
        for (key, value) in ["ya":"や", "yu":"ゆ", "yo":"よ", "wa":"わ", "wi":"うぃ", "we":"うぇ", "wo":"を",
            "shi":"し", "chi":"ち", "tsu":"つ", "fu":"ふ", "ji":"じ", "ye":"いぇ", "she":"しぇ", "je":"じぇ",
            "che":"ちぇ", "fa":"ふぁ", "fi":"ふぃ", "fe":"ふぇ", "fo":"ふぉ", "fyu":"ふゅ",
            "tsa":"つぁ", "tsi":"つぃ", "tse":"つぇ", "tso":"つぉ", "thi":"てぃ", "thu":"てゅ", "dhi":"でぃ",
            "dhu":"でゅ", "twu":"とぅ", "dwu":"どぅ", "va":"ゔぁ", "vi":"ゔぃ", "vu":"ゔ", "ve":"ゔぇ", "vo":"ゔぉ",
            "qa":"くぁ", "qi":"くぃ", "qu":"く", "qe":"くぇ", "qo":"くぉ", "kwa":"くぁ", "gwa":"ぐぁ"] {
            result[key] = value
        }
        for prefix in ["x", "l"] {
            for (suffix, kana) in ["a":"ぁ", "i":"ぃ", "u":"ぅ", "e":"ぇ", "o":"ぉ", "ya":"ゃ", "yu":"ゅ", "yo":"ょ",
                                    "tu":"っ", "tsu":"っ", "wa":"ゎ", "ka":"ゕ", "ke":"ゖ"] { result[prefix + suffix] = kana }
        }
        return result
    }()
}
