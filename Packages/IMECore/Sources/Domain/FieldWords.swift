import Foundation

/// Text on both sides of the composition in the field being typed in. It is read
/// only when the user asks for words of the field, and never kept. See docs/field-words.md.
public struct SurroundingText: Equatable, Sendable {
    /// Ends where the composition begins.
    public let before: String
    /// Begins where the composition ends.
    public let after: String
    /// The field goes on beyond what was read, so a word at that edge may be cut.
    public let beforeIsCut: Bool, afterIsCut: Bool
    public init(before: String, after: String, beforeIsCut: Bool = false, afterIsCut: Bool = false) {
        self.before = before; self.after = after; self.beforeIsCut = beforeIsCut; self.afterIsCut = afterIsCut
    }
}

/// Identifiers and English words of the field that complete what was typed (#269).
/// Nothing here keeps anything: the words found live only as long as the list.
public enum FieldWords {
    /// How much is read on each side of the composition.
    public static let readLimitUTF16 = 1_000
    public static let queryLength = 2...64, wordLength = 4...64
    /// Distinct words looked at, and parts of one word; what is beyond is left out.
    public static let maximumWords = 400, maximumParts = 16
    public static let maximumCandidates = 8

    /// Keys typed that can stand for the beginning of a word.
    public static func isQuery(_ keys: String) -> Bool {
        queryLength.contains(keys.utf16.count) && keys.utf8.allSatisfy(isWordByte) && keys.utf8.contains(where: isLetter)
    }

    /// The words that `keys` completes, best first.
    public static func matches(_ keys: String, in text: SurroundingText) -> [String] {
        guard isQuery(keys) else { return [] }
        let query = Array(keys.lowercased().utf8)
        var found: [String: (prefix: Bool, distance: Int)] = [:], order: [String] = [], seen = Set<String>()
        // Nearest first, so that the first time a word is seen tells how near it is,
        // and the limit leaves out what is far away.
        let before = words(in: text.before, cutAtStart: text.beforeIsCut, cutAtEnd: false).reversed().map { ($0.word, text.before.utf16.count - $0.end) }
        let after = words(in: text.after, cutAtStart: false, cutAtEnd: text.afterIsCut).map { ($0.word, $0.start) }
        var nearest = interleave(Array(before), after)[...]
        while let (word, distance) = nearest.popFirst() {
            guard !seen.contains(word) else { continue }
            guard seen.count < maximumWords else { break }
            seen.insert(word)
            let lowered = Array(word.lowercased().utf8)
            guard lowered != query else { continue }
            if lowered.starts(with: query) { found[word] = (true, distance); order.append(word) }
            else if abbreviates(query, parts(of: word)) { found[word] = (false, distance); order.append(word) }
        }
        return order.sorted { a, b in
            let x = found[a]!, y = found[b]!
            if x.prefix != y.prefix { return x.prefix }
            if x.distance != y.distance { return x.distance < y.distance }
            if a.utf16.count != b.utf16.count { return a.utf16.count < b.utf16.count }
            return a < b
        }.prefix(maximumCandidates).map { $0 }
    }

    private static func interleave(_ a: [(String, Int)], _ b: [(String, Int)]) -> [(String, Int)] {
        var result: [(String, Int)] = [], i = 0, j = 0
        while i < a.count || j < b.count {
            if j >= b.count || i < a.count && a[i].1 <= b[j].1 { result.append(a[i]); i += 1 } else { result.append(b[j]); j += 1 }
        }
        return result
    }

    private static func isWordByte(_ byte: UInt8) -> Bool { isLetter(byte) || (48...57).contains(byte) || byte == 95 }
    private static func isLetter(_ byte: UInt8) -> Bool { (65...90).contains(byte) || (97...122).contains(byte) }

    /// The words of a text with where they begin and end in UTF-16.
    static func words(in text: String, cutAtStart: Bool, cutAtEnd: Bool) -> [(word: String, start: Int, end: Int)] {
        let units = Array(text.utf16)
        var result: [(String, Int, Int)] = [], index = 0
        while index < units.count {
            guard units[index] < 128, isWordByte(UInt8(units[index])) else { index += 1; continue }
            let start = index
            while index < units.count, units[index] < 128, isWordByte(UInt8(units[index])) { index += 1 }
            if cutAtStart && start == 0 || cutAtEnd && index == units.count { continue }
            let bytes = units[start..<index].map { UInt8($0) }
            guard wordLength.contains(bytes.count), isLetter(bytes[0]) || bytes[0] == 95, bytes.contains(where: isLetter) else { continue }
            result.append((String(decoding: bytes, as: UTF8.self), start, index))
        }
        return result
    }

    /// Lowercased parts between the boundaries of a word: lower to upper case,
    /// the last of several capitals before a lowercase letter, letters and digits, and `_`.
    static func parts(of word: String) -> [[UInt8]] {
        let bytes = Array(word.utf8)
        var parts: [[UInt8]] = [], current: [UInt8] = []
        func upper(_ b: UInt8) -> Bool { (65...90).contains(b) }
        func lower(_ b: UInt8) -> Bool { (97...122).contains(b) }
        func digit(_ b: UInt8) -> Bool { (48...57).contains(b) }
        for (index, byte) in bytes.enumerated() {
            if byte == 95 { if !current.isEmpty { parts.append(current); current = [] }; continue }
            if !current.isEmpty {
                let last = bytes[index - 1], next = index + 1 < bytes.count ? bytes[index + 1] : nil
                let breaks = lower(last) && upper(byte) || digit(last) != digit(byte)
                    || upper(last) && upper(byte) && next.map(lower) == true
                if breaks { parts.append(current); current = [] }
            }
            current.append(upper(byte) ? byte + 32 : byte)
        }
        if !current.isEmpty { parts.append(current) }
        return Array(parts.prefix(maximumParts))
    }

    /// Whether the query is the beginnings of the parts in order, from the first,
    /// each at least one letter long.
    static func abbreviates(_ query: [UInt8], _ parts: [[UInt8]]) -> Bool {
        // reachable[i]: the first i letters of the query are made by the parts so far.
        var reachable = [Bool](repeating: false, count: query.count + 1)
        reachable[0] = true
        for part in parts {
            var next = [Bool](repeating: false, count: query.count + 1)
            for start in 0..<query.count where reachable[start] {
                var length = 0
                while length < part.count, start + length < query.count, part[length] == query[start + length] {
                    length += 1; next[start + length] = true
                }
            }
            if next[query.count] { return true }
            guard next.contains(true) else { return false }
            reachable = next
        }
        return false
    }
}
