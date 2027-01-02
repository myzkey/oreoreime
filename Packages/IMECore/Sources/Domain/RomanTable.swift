import Foundation

/// Which keys spell which kana and symbols. Only the user's changes are kept:
/// an empty output switches a standard sequence off.
public struct RomanTable: Codable, Equatable, Sendable {
    public static let preferenceKey = Preferences.romanTable.key
    public static let standard = RomanTable()
    public static let maximumInput = 6, maximumOutput = 8, maximumEntries = 500
    public let version: Int
    public private(set) var custom: [String: String]
    public init(custom: [String: String] = [:], version: Int = 1) {
        self.custom = custom.filter { Self.standardOutputs[$0.key] != $0.value && !($0.value.isEmpty && Self.standardOutputs[$0.key] == nil) }
        self.version = version
    }
    public var outputs: [String: String] {
        // A symbol converts at once and would hide a longer sequence such as
        // 「zhe」 that someone added before there were symbols.
        let hiding = Self.symbols.keys.filter { symbol in custom[symbol] == nil && custom.contains { $0.key != symbol && $0.key.hasPrefix(symbol) && !$0.value.isEmpty } }
        return Self.standardOutputs.merging(custom) { $1 }.filter { !$0.value.isEmpty && !hiding.contains($0.key) }
    }
    /// The text a key gives on its own.
    public func symbol(_ key: String) -> String { outputs[key] ?? key }

    /// The table after a change, or why it cannot be made.
    public func setting(_ changes: [String: String]) throws(RomanTableError) -> RomanTable {
        let result = RomanTable(custom: custom.merging(changes) { $1 })
        if let error = result.validationError { throw error }
        return result
    }
    /// Return sequences to the standard.
    public func resetting(_ inputs: [String]) throws(RomanTableError) -> RomanTable {
        let result = RomanTable(custom: custom.filter { !inputs.contains($0.key) })
        if let error = result.validationError { throw error }
        return result
    }

    /// Conversion happens at once, so a sequence can hide longer ones, and the
    /// rules for ん and っ can hide a sequence. Typing with the table finds both.
    public var validationError: RomanTableError? {
        guard version == 1, custom.count <= Self.maximumEntries else { return .tooMany }
        for (input, output) in custom.sorted(by: { $0.key < $1.key }) {
            guard (1...Self.maximumInput).contains(input.count),
                  input.allSatisfy({ $0.isASCII && $0 > " " && $0 != "\u{7F}" && !$0.isUppercase }) else { return .invalidInput(input) }
            // A letter in the output would be read as the start of another sequence.
            guard output.count <= Self.maximumOutput, output.unicodeScalars.allSatisfy({
                !CharacterSet.controlCharacters.contains($0) && !CharacterSet.whitespacesAndNewlines.contains($0) && !(97...122).contains($0.value)
            }) else { return .invalidOutput(input) }
        }
        let compiled = CompiledRomanTable(self)
        func typed(_ keys: String, _ table: CompiledRomanTable) -> String {
            var input = RomanInput(table: table); input.insert(keys); return input.text
        }
        for (input, output) in custom.sorted(by: { $0.key < $1.key }) where !output.isEmpty {
            guard typed(input, compiled) == output else { return .unreachable(input) }
        }
        var hidden: [String: [String]] = [:]
        let available = outputs
        for input in Self.standardOutputs.keys.sorted() where custom[input] == nil && available[input] != nil {
            guard let first = input.first else { continue }
            var samples = [input]
            if RomanInput.isRoman(first), !"aiueonxl".contains(first) { samples += ["\(first)\(input)", "n\(input)"] }
            guard let broken = samples.first(where: { typed($0, compiled) != typed($0, .standard) }) else { continue }
            let cause = custom.keys.filter { broken.contains($0) }.min { ($0.count, $0) < ($1.count, $1) } ?? broken
            hidden[cause, default: []].append(broken)
        }
        return hidden.min { $0.key < $1.key }.map { .hides($0.key, $0.value) }
    }

    public static func decode(_ raw: String?) -> RomanTable {
        guard let raw, let data = raw.data(using: .utf8), let value = try? JSONDecoder().decode(Self.self, from: data) else { return .standard }
        let table = RomanTable(custom: value.custom, version: value.version)
        return table.validationError == nil ? table : .standard
    }
    public func encoded() -> String {
        guard validationError == nil, let data = try? JSONEncoder().encode(self) else { return "" }
        return String(decoding: data, as: UTF8.self)
    }

    /// Symbols that need no conversion.
    public static let symbols = ["zh": "←", "zj": "↓", "zk": "↑", "zl": "→", "z.": "…", "z,": "‥", "z/": "・", "z-": "〜", "z[": "『", "z]": "』"]
    public static let standardOutputs: [String: String] = {
        var result = [",": "、", ".": "。", "?": "？", "!": "！", "[": "「", "]": "」", "-": "ー"]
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
        return result.merging(symbols) { $1 }
    }()
}

public enum RomanTableError: Error, Equatable, Sendable {
    case invalidInput(String), invalidOutput(String), unreachable(String), tooMany
    /// The first sequence keeps the others from being typed.
    case hides(String, [String])
}

/// A table prepared for typing.
public final class CompiledRomanTable: Sendable {
    public static let standard = CompiledRomanTable(.standard)
    private let outputs: [String: String], custom: [String: String]
    private let longest: Int
    private let spellings: [Character: String]
    public init(_ table: RomanTable) {
        outputs = table.outputs; custom = table.custom.filter { !$0.value.isEmpty }
        longest = outputs.keys.map(\.count).max() ?? 1
        spellings = outputs.reduce(into: [:]) { result, entry in
            guard entry.value.count == 1, let kana = entry.value.first else { return }
            if let known = result[kana], (known.count, known) <= (entry.key.count, entry.key) { return }
            result[kana] = entry.key
        }
    }
    func spelling(_ kana: Character) -> String { spellings[kana] ?? String(kana) }
    private func match(_ table: [String: String], _ input: [Character], at i: Int) -> (String, Int)? {
        guard !table.isEmpty else { return nil }
        for length in stride(from: min(longest, input.count - i), through: 1, by: -1) {
            if let kana = table[String(input[i..<(i + length)])] { return (kana, length) }
        }
        return nil
    }
    func convert(_ input: [Character]) -> (output: [Character], spans: [(input: Range<Int>, output: Int)], carry: Bool) {
        var result: [Character] = [], i = 0, carry = false
        var spans: [(input: Range<Int>, output: Int)] = []
        func emit(_ kana: String, _ length: Int) {
            result.append(contentsOf: kana); spans.append((i..<(i + length), kana.count)); i += length
        }
        while i < input.count {
            // What the user added comes before the rules for ん and っ.
            if let (kana, length) = match(custom, input, at: i) { emit(kana, length); continue }
            let current = input[i]
            if current == "n", i + 1 < input.count {
                let next = input[i + 1]
                if next == "n" {
                    emit("ん", 2); carry = i == input.count; continue
                }
                if next == "'" { emit("ん", 2); continue }
                if !"aiueoy".contains(next) { emit("ん", 1); continue }
            }
            if i + 1 < input.count, current == input[i + 1], RomanInput.isRoman(current), !"aiueonxl".contains(current) {
                emit("っ", 1); continue
            }
            if let (kana, length) = match(outputs, input, at: i) { emit(kana, length); continue }
            emit(String(current), 1)
        }
        return (result, spans, carry)
    }
}

/// The table in the preferences, prepared again only when it changes.
public final class RomanTablePreference {
    private let read: () -> String?
    private var raw: String?
    private var compiled = CompiledRomanTable.standard
    public init(read: @escaping () -> String? = { UserDefaults.standard.string(forKey: RomanTable.preferenceKey) }) { self.read = read }
    public func current() -> CompiledRomanTable {
        let value = read()
        if value != raw { raw = value; compiled = CompiledRomanTable(RomanTable.decode(value)) }
        return compiled
    }
}
