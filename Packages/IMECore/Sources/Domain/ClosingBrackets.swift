import Foundation

/// Which closing bracket answers the one opened last (#277). It only ever moves a
/// candidate that is there already to the front; it never adds or inserts one.
/// See docs/closing-brackets.md.
public enum ClosingBrackets {
    /// How much of the text written just before is kept to tell it.
    public static let contextLimitUTF16 = 200
    /// Japanese and half-width brackets, and the curly quotes, which also open and
    /// close differently. `<` and `>` are left out: they are as often signs.
    static let pairs: [Character: Character] = [
        "「": "」", "『": "』", "（": "）", "(": ")", "［": "］", "[": "]", "｛": "｝", "{": "}",
        "【": "】", "〔": "〕", "〈": "〉", "《": "》", "〖": "〗", "〘": "〙", "〚": "〛", "｢": "｣",
        "“": "”", "‘": "’",
    ]
    static let closing = Set(pairs.values)
    /// Quotes that open and close alike: where one is left open, nobody can tell
    /// what is inside what.
    static let even: Set<Character> = ["\"", "'", "`", "＂", "＇"]

    /// Whether `reading` is one closing bracket, the only reading this reorders for.
    public static func isClosing(_ reading: String) -> Bool {
        reading.count == 1 && reading.first.map { closing.contains($0) && !even.contains($0) } == true
    }

    /// The closing bracket for the innermost bracket that `text` leaves open, or nil
    /// when none is open or it cannot be told: a bracket closed out of order, or a
    /// quote that opens and closes alike left open.
    public static func expected(after text: String) -> Character? {
        var open: [Character] = [], quotes: [Character: Int] = [:]
        for character in text {
            if let close = pairs[character] { open.append(close) }
            else if closing.contains(character) {
                guard open.last == character else { return nil }
                open.removeLast()
            } else if even.contains(character) { quotes[character, default: 0] += 1 }
        }
        guard quotes.values.allSatisfy({ $0 % 2 == 0 }) else { return nil }
        return open.last
    }

    /// `candidates` with the closing bracket that `text` expects first, when the
    /// reading is a closing bracket and that one is among them; otherwise as given.
    public static func preferring(_ candidates: [Candidate], reading: String, after text: String) -> [Candidate] {
        guard isClosing(reading), let close = expected(after: text).map(String.init),
              let index = candidates.firstIndex(where: { $0.key.surface == close }), index > 0 else { return candidates }
        var result = candidates
        result.insert(result.remove(at: index), at: 0)
        return result
    }

    /// The end of `text` within the limit, cut between characters.
    public static func recent(_ text: String) -> String {
        var length = 0, kept = Substring(text).endIndex
        for index in text.indices.reversed() {
            length += text[index].utf16.count
            guard length <= contextLimitUTF16 else { break }
            kept = index
        }
        return String(text[kept...])
    }
}
