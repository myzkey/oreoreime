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
    private var table: CompiledRomanTable
    public init(table: CompiledRomanTable = .standard) { self.table = table }
    /// A composition keeps the table it was started with.
    public mutating func use(_ table: CompiledRomanTable) { if characters.isEmpty { self.table = table } }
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
            pending.append(character); keys.append(String(character))
            let converted = table.convert(Array(pending))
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
        if end - first > 1 { for i in first..<end { sources[i] = table.spelling(characters[i]) } }
        characters.remove(at: cursor); sources.remove(at: cursor)
    }
    public mutating func removeFirst(_ count: Int) {
        nasalCarry = nil
        let count = min(max(0, count), characters.count)
        // Respell a kana whose keys go away with its first character.
        var next = count
        while next < sources.count, sources[next] == nil { sources[next] = table.spelling(characters[next]); next += 1 }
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
