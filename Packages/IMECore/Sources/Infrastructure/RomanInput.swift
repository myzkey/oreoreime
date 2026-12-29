import Foundation

/// Incremental roman-to-kana editing, authored independently of any converter.
/// Cursor and deletion operate on visible graphemes; only pending roman letters
/// immediately before the cursor participate in the next transliteration.
public struct RomanInput {
    private var characters: [Character] = []
    /// Keys behind each character. A kana spelled by several characters keeps
    /// its keys on the first one; nil marks the characters that continue it.
    private var sources: [String?] = []
    private var cursor = 0
    private var nasalCarry: Int?
    public init() {}
    public var text: String { String(characters) }
    public var committedText: String { text.hasSuffix("n") ? String(text.dropLast()) + "ん" : text }
    public var typedText: String { sources.compactMap { $0 }.joined() }
    public var cursorUTF16: Int { String(characters.prefix(cursor)).utf16.count }

    public mutating func insert(_ value: String) {
        for character in value {
            var start = cursor
            while start > 0, Self.isRoman(characters[start - 1]) { start -= 1 }
            var pending = String(characters[start..<cursor])
            var keys = sources[start..<cursor].map { $0 ?? "" }
            // The second "n" already belongs to the preceding ん.
            if nasalCarry == cursor, "aiueoy".contains(character) { pending += "n"; keys.append("") }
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
            pending += mapped; keys.append(String(character))
            let converted = Self.convert(Array(pending))
            characters.replaceSubrange(start..<cursor, with: converted.output)
            sources.replaceSubrange(start..<cursor, with: converted.spans.flatMap { span -> [String?] in
                [keys[span.input].joined()] + Array(repeating: nil, count: span.output - 1)
            })
            cursor = start + converted.output.count
            if converted.carry { nasalCarry = cursor }
        }
    }
    public mutating func deleteBackward() {
        nasalCarry = nil
        guard cursor > 0 else { return }
        cursor -= 1
        var first = cursor, end = cursor + 1
        while sources[first] == nil { first -= 1 }
        while end < sources.count, sources[end] == nil { end += 1 }
        // Part of a multi-character kana is going; respell what remains.
        if end - first > 1 { for i in first..<end { sources[i] = Self.spelling(characters[i]) } }
        characters.remove(at: cursor); sources.remove(at: cursor)
    }
    public mutating func removeFirst(_ count: Int) {
        nasalCarry = nil
        let count = min(max(0, count), characters.count)
        // Respell a kana whose keys go away with its first character.
        var next = count
        while next < sources.count, sources[next] == nil { sources[next] = Self.spelling(characters[next]); next += 1 }
        characters.removeFirst(count); sources.removeFirst(count); cursor = max(0, cursor - count)
    }
    public mutating func move(_ delta: Int) {
        nasalCarry = nil
        // Avoid overflowing even for a client-provided extreme delta.
        if delta < 0 { cursor = delta < -cursor ? 0 : cursor + delta }
        else { cursor = delta > characters.count - cursor ? characters.count : cursor + delta }
    }
    public mutating func clear() { characters.removeAll(); sources.removeAll(); cursor = 0; nasalCarry = nil }

    private static func isRoman(_ character: Character) -> Bool {
        character.asciiValue.map { (97...122).contains($0) } ?? false
    }

    private static func convert(_ input: [Character]) -> (output: [Character], spans: [(input: Range<Int>, output: Int)], carry: Bool) {
        var result: [Character] = [], i = 0, carry = false
        var spans: [(input: Range<Int>, output: Int)] = []
        func emit(_ kana: String, _ length: Int) {
            result.append(contentsOf: kana); spans.append((i..<(i + length), kana.count)); i += length
        }
        while i < input.count {
            let current = input[i]
            if current == "n", i + 1 < input.count {
                let next = input[i + 1]
                if next == "n" {
                    emit("ん", 2); carry = i == input.count; continue
                }
                if next == "'" { emit("ん", 2); continue }
                if !"aiueoy".contains(next) { emit("ん", 1); continue }
            }
            if i + 1 < input.count, current == input[i + 1], isRoman(current), !"aiueonxl".contains(current) {
                emit("っ", 1); continue
            }
            var matched = false
            for length in stride(from: min(4, input.count - i), through: 1, by: -1) {
                if let kana = table[String(input[i..<(i + length)])] {
                    emit(kana, length); matched = true; break
                }
            }
            if matched { continue }
            emit(String(current), 1)
        }
        return (result, spans, carry)
    }

    private static func spelling(_ kana: Character) -> String { spellings[kana] ?? String(kana) }
    private static let spellings: [Character: String] = table.reduce(into: [:]) { result, entry in
        guard entry.value.count == 1, let kana = entry.value.first else { return }
        if let known = result[kana], (known.count, known) <= (entry.key.count, entry.key) { return }
        result[kana] = entry.key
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
