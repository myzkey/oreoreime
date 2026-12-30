import Foundation

/// Incremental roman-to-kana editing, authored independently of any converter.
/// Cursor and deletion operate on visible graphemes; only pending roman letters
/// immediately before the cursor participate in the next transliteration.
public struct RomanInput {
    private var characters: [Character] = []
    /// Keys behind each character. A kana spelled by several characters keeps
    /// its keys on the first one; nil marks the characters that continue it.
    /// `kana` marks a character typed with a key of a kana keyboard.
    private struct Source { var keys: String?; var guessed = false; var kana = false }
    private var sources: [Source] = []
    private var cursor = 0
    private var nasalCarry: Int?
    private var table: CompiledRomanTable
    public init(table: CompiledRomanTable = .standard) { self.table = table }
    /// A composition keeps the table it was started with.
    public mutating func use(_ table: CompiledRomanTable) { if characters.isEmpty { self.table = table } }
    public var text: String { String(characters) }
    public var committedText: String { text.hasSuffix("n") && sources.last?.guessed == false ? String(text.dropLast()) + "ん" : text }
    public var typedText: String { sources.compactMap(\.keys).joined() }
    /// The keys that were really typed for some of the characters. Nil when an
    /// edit left only a guess, or when the keys no longer spell the characters.
    public func typedText(in range: Range<Int>) -> String? {
        guard range.lowerBound >= 0, range.upperBound <= characters.count, !range.isEmpty,
              !sources[range].contains(where: { $0.guessed || $0.kana }) else { return nil }
        let keys = sources[range].compactMap(\.keys).joined()
        var again = RomanInput(table: table); again.insert(keys)
        let text = String(characters[range])
        return again.text == text || again.committedText == (range.upperBound == characters.count && text.hasSuffix("n") ? String(text.dropLast()) + "ん" : text) ? keys : nil
    }
    /// What keys would have become with the same table.
    public func spelled(_ keys: String) -> String { var again = RomanInput(table: table); again.insert(keys); return again.committedText }
    public var cursorUTF16: Int { String(characters.prefix(cursor)).utf16.count }

    public mutating func insert(_ value: String) {
        for character in value {
            var start = cursor
            while start > 0, Self.isRoman(characters[start - 1]) { start -= 1 }
            var pending = String(characters[start..<cursor])
            var keys = sources[start..<cursor].map { $0.keys ?? "" }
            // The second "n" already belongs to the preceding ん.
            if nasalCarry == cursor, "aiueoy".contains(character) { pending += "n"; keys.append("") }
            nasalCarry = nil
            pending.append(character); keys.append(String(character))
            let converted = table.convert(Array(pending))
            characters.replaceSubrange(start..<cursor, with: converted.output)
            sources.replaceSubrange(start..<cursor, with: converted.spans.flatMap { span -> [Source] in
                [Source(keys: keys[span.input].joined())] + Array(repeating: Source(), count: span.output - 1)
            })
            cursor = start + converted.output.count
            if converted.carry { nasalCarry = cursor }
        }
    }
    /// A kana from a key of a kana keyboard, with the key as typed. It never
    /// goes through the table. A dakuten or handakuten joins the kana typed
    /// just before it when there is such a form, and otherwise stays alone.
    public mutating func insertKana(_ kana: Character, keys: String) {
        nasalCarry = nil
        if kana == JISKanaLayout.dakuten || kana == JISKanaLayout.handakuten, cursor > 0, sources[cursor - 1].kana,
           let previous = sources[cursor - 1].keys, let joined = JISKanaLayout.joining(characters[cursor - 1], kana) {
            characters[cursor - 1] = joined; sources[cursor - 1].keys = previous + keys; return
        }
        characters.insert(kana, at: cursor); sources.insert(Source(keys: keys, kana: true), at: cursor); cursor += 1
    }
    /// Text that nobody typed here, so its letters are not romaji.
    public mutating func load(_ value: String) {
        characters = Array(value); cursor = characters.count; nasalCarry = nil
        sources = characters.map { Source(keys: table.spelling($0), guessed: true) }
    }
    public mutating func deleteBackward() {
        nasalCarry = nil
        guard cursor > 0 else { return }
        cursor -= 1
        var first = cursor, end = cursor + 1
        while sources[first].keys == nil { first -= 1 }
        while end < sources.count, sources[end].keys == nil { end += 1 }
        // Part of a multi-character kana is going; respell what remains.
        if end - first > 1 { for i in first..<end { sources[i] = Source(keys: table.spelling(characters[i]), guessed: true) } }
        characters.remove(at: cursor); sources.remove(at: cursor)
    }
    public mutating func removeFirst(_ count: Int) {
        nasalCarry = nil
        let count = min(max(0, count), characters.count)
        // Respell a kana whose keys go away with its first character.
        var next = count
        while next < sources.count, sources[next].keys == nil { sources[next] = Source(keys: table.spelling(characters[next]), guessed: true); next += 1 }
        characters.removeFirst(count); sources.removeFirst(count); cursor = max(0, cursor - count)
    }
    public mutating func move(_ delta: Int) {
        nasalCarry = nil
        // Avoid overflowing even for a client-provided extreme delta.
        if delta < 0 { cursor = delta < -cursor ? 0 : cursor + delta }
        else { cursor = delta > characters.count - cursor ? characters.count : cursor + delta }
    }
    public mutating func clear() { characters.removeAll(); sources.removeAll(); cursor = 0; nasalCarry = nil }

    static func isRoman(_ character: Character) -> Bool {
        character.asciiValue.map { (97...122).contains($0) } ?? false
    }
}
