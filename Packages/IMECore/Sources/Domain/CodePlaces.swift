import Foundation

/// Where the caret stands in Markdown or JavaScript/TypeScript, as far as the text
/// before it tells, and whether a key that begins text there goes in as it is (#272).
/// Nothing here keeps anything. See docs/code-places.md.
public enum CodePlaces {
    /// How much is read before the caret. Nothing after it is read.
    public static let readLimitUTF16 = 1_000

    public enum Syntax: Sendable { case markdown, source }

    public enum Place: Equatable, Sendable {
        /// Markdown text, where nothing else applies.
        case prose
        case inlineCode
        /// A line that opens or closes a fence, with its language.
        case fence
        case code
        case lineComment, blockComment
        /// Also a template literal and the value of an attribute.
        case string
        /// Text between JSX tags.
        case markup
        /// What the text can not tell: nothing is done differently.
        case unknown
        public var keepsRaw: Bool { self == .inlineCode || self == .fence || self == .code }
    }

    public struct Judgment: Equatable, Sendable {
        /// Before the key, and with it.
        public let here: Place, after: Place
        /// Also a key that closes code or begins it goes in as it is, and marks that
        /// may do so with the next key: the `*` of `*/`, and `$` and `\` in a string.
        public func keepsRaw(_ typed: String) -> Bool {
            here.keepsRaw || after.keepsRaw || here == .blockComment && typed == "*" || here == .string && (typed == "$" || typed == "\\")
        }
    }

    public static func judge(before: String, typed: String, isCut: Bool, syntax: Syntax) -> Judgment {
        Judgment(here: place(before: before, isCut: isCut, syntax: syntax), after: place(before: before + typed, isCut: isCut, syntax: syntax))
    }

    /// Keys after which the place is the same as before them, so that it need not be read again.
    public static func continuesPlace(_ typed: String) -> Bool {
        !typed.isEmpty && typed.utf8.allSatisfy { isLetter($0) || isDigit($0) || $0 == underscore }
    }

    public static func place(before: String, isCut: Bool, syntax: Syntax) -> Place {
        let units = Array(before.utf16)
        var start = 0
        if isCut {
            // The first line is only a part, and it is not known what came before.
            guard let newline = units.firstIndex(of: newline) else { return .unknown }
            start = newline + 1
        }
        switch syntax {
        case .markdown: return markdown(units, from: start, isCut: isCut)
        case .source: return source(units[start...], isCut: isCut)
        }
    }

    // MARK: Markdown

    private struct Fence { let mark: UInt16, length: Int, language: [UInt16], contentStart: Int }

    private static func markdown(_ units: [UInt16], from start: Int, isCut: Bool) -> Place {
        var fence: Fence?, lineStart = start
        while let end = units[lineStart...].firstIndex(of: newline) {
            let line = units[lineStart..<end]
            if let open = fence {
                if closes(line, open) { fence = nil }
            } else if let opened = opener(line) {
                fence = Fence(mark: opened.mark, length: opened.length, language: opened.language, contentStart: end + 1)
            }
            lineStart = end + 1
        }
        let current = units[lineStart...]
        if let open = fence {
            // A fence without a language may close an earlier one instead.
            if isCut && open.language.isEmpty { return .unknown }
            if isFenceMarkOnly(current, open.mark) { return .fence }
            let language = String(decoding: open.language.map { $0 < 128 ? UInt8($0) : 63 }, as: UTF8.self).lowercased()
            if scriptLanguages.contains(language) { return source(units[open.contentStart...], isCut: false) }
            return .code
        }
        if opener(current) != nil { return .fence }
        return opensInlineCode(current) ? .inlineCode : .prose
    }
    private static let scriptLanguages: Set<String> = ["js", "jsx", "ts", "tsx", "javascript", "typescript", "mjs", "cjs"]

    /// Up to three spaces, then three or more of one mark. A backtick fence has no
    /// backtick in its language.
    private static func opener(_ line: ArraySlice<UInt16>) -> (mark: UInt16, length: Int, language: [UInt16])? {
        let rest = line.drop(while: { $0 == space })
        guard line.count - rest.count <= 3, let mark = rest.first, mark == backtick || mark == tilde else { return nil }
        let run = rest.prefix(while: { $0 == mark }).count
        guard run >= 3 else { return nil }
        let info = rest.dropFirst(run)
        if mark == backtick, info.contains(backtick) { return nil }
        let language = info.drop(while: isBlank).prefix(while: { !isBlank($0) && $0 != 123 })
        return (mark, run, Array(language))
    }
    private static func closes(_ line: ArraySlice<UInt16>, _ fence: Fence) -> Bool {
        let rest = line.drop(while: { $0 == space })
        guard line.count - rest.count <= 3 else { return false }
        let run = rest.prefix(while: { $0 == fence.mark }).count
        return run >= fence.length && rest.dropFirst(run).allSatisfy(isBlank)
    }
    /// The line so far is what may become the closing fence.
    private static func isFenceMarkOnly(_ line: ArraySlice<UInt16>, _ mark: UInt16) -> Bool {
        let rest = line.drop(while: { $0 == space })
        return line.count - rest.count <= 3 && !rest.isEmpty && rest.allSatisfy { $0 == mark }
    }
    /// A run of backticks on the line that no run of the same length closes.
    private static func opensInlineCode(_ line: ArraySlice<UInt16>) -> Bool {
        var open: Int?, index = line.startIndex
        while index < line.endIndex {
            guard line[index] == backtick else { index += 1; continue }
            let run = line[index...].prefix(while: { $0 == backtick }).count
            if open == nil { open = run } else if open == run { open = nil }
            index += run
        }
        return open != nil
    }

    // MARK: JavaScript and TypeScript

    private enum Frame: Equatable {
        /// `depth` counts the braces opened in it; a `}` beyond them ends a nested one.
        case code(depth: Int)
        case lineComment, blockComment
        case string(UInt16), template
        case tag(closing: Bool), attribute(UInt16)
        case markup
    }

    private static func source(_ units: ArraySlice<UInt16>, isCut: Bool) -> Place {
        var text = units
        if isCut {
            // Begun in a comment: what follows its end is code.
            if let close = find(text, [star, slash]), find(text[..<close], [slash, star]) == nil { text = text[(close + 2)...] }
            // A long comment may have begun before what was read.
            else if find(text, [slash, star]) == nil, currentLine(text).drop(while: isBlank).first == star { return .unknown }
        }
        var stack: [Frame] = [.code(depth: 0)], index = text.startIndex
        // The token before a `<` in code, to tell a tag from "less than" and a type:
        // a word, or a mark and the mark before it.
        var word: [UInt16]?, mark: UInt16?, markBefore: UInt16?, inWord = false, tagSeen = false
        func at(_ offset: Int) -> UInt16? { index + offset < text.endIndex ? text[index + offset] : nil }
        while index < text.endIndex {
            let c = text[index], next = at(1)
            switch stack[stack.count - 1] {
            case .code(let depth):
                if c == slash, next == slash { stack.append(.lineComment); index += 2; continue }
                if c == slash, next == star { stack.append(.blockComment); index += 2; continue }
                if c == quote || c == apostrophe { stack.append(.string(c)) }
                else if c == backtick { stack.append(.template) }
                else if c == 123 { stack[stack.count - 1] = .code(depth: depth + 1) }
                else if c == 125 {
                    if depth > 0 { stack[stack.count - 1] = .code(depth: depth - 1) } else if stack.count > 1 { stack.removeLast() }
                } else if c == less, next == slash { tagSeen = true }
                else if c == less, let next, isLetter(next) || next == greater, startsTag(word: word, mark: mark, markBefore: markBefore) {
                    stack.append(.tag(closing: false)); tagSeen = true
                }
                if isBlank(c) || c == newline { inWord = false }
                else if isLetter(c) || isDigit(c) || c == UInt16(underscore) || c == dollar {
                    if !inWord { word = []; mark = nil; markBefore = nil; inWord = true }
                    word?.append(c)
                } else { inWord = false; markBefore = word == nil ? mark : nil; mark = c; word = nil }
            case .lineComment: if c == newline { stack.removeLast() }
            case .blockComment: if c == star, next == slash { stack.removeLast(); index += 2; continue }
            case .string(let mark):
                if c == backslash { index += 2; continue }
                if c == mark || c == newline { stack.removeLast() }
            case .template:
                if c == backslash { index += 2; continue }
                if c == backtick { stack.removeLast() } else if c == dollar, next == 123 { stack.append(.code(depth: 0)); index += 2; continue }
            case .tag(let closing):
                if c == quote || c == apostrophe { stack.append(.attribute(c)) }
                else if c == 123 { stack.append(.code(depth: 0)) }
                else if c == slash, next == greater { stack.removeLast(); index += 2; continue }
                else if c == greater {
                    stack.removeLast()
                    if closing { if stack.last == .markup { stack.removeLast() } } else { stack.append(.markup) }
                }
            case .attribute(let mark): if c == mark { stack.removeLast() }
            case .markup:
                if c == 123 { stack.append(.code(depth: 0)) }
                else if c == less, next == slash { stack.append(.tag(closing: true)); index += 2; continue }
                // Text has no `<` of its own: one typed last begins a tag.
                else if c == less, next.map({ isLetter($0) || $0 == greater }) ?? true { stack.append(.tag(closing: false)) }
            }
            index += 1
        }
        // Read from the middle, a template literal or JSX may have begun before.
        if isCut, tagSeen || text.contains(backtick) { return .unknown }
        switch stack[stack.count - 1] {
        case .code, .tag: return .code
        case .lineComment: return .lineComment
        case .blockComment: return .blockComment
        case .string, .template, .attribute: return .string
        case .markup: return .markup
        }
    }

    /// After these a `<` followed by a letter begins a tag: where an expression may begin.
    private static func startsTag(word: [UInt16]?, mark: UInt16?, markBefore: UInt16?) -> Bool {
        if let word { return tagKeywords.contains(word) }
        guard let mark else { return true }
        if mark == greater { return markBefore == equals }
        return tagPrecedents.contains(mark)
    }
    private static let tagKeywords: Set<[UInt16]> = Set(["return", "yield", "default", "case", "await", "else", "do"].map { Array($0.utf16) })
    private static let tagPrecedents: Set<UInt16> = Set("([{,=:?&|!;".utf16)

    private static func find(_ text: ArraySlice<UInt16>, _ pair: [UInt16]) -> Int? {
        var index = text.startIndex
        while index + 1 < text.endIndex {
            if text[index] == pair[0], text[index + 1] == pair[1] { return index }
            index += 1
        }
        return nil
    }
    private static func currentLine(_ text: ArraySlice<UInt16>) -> ArraySlice<UInt16> {
        text.lastIndex(of: newline).map { text[($0 + 1)...] } ?? text
    }

    private static let newline: UInt16 = 10, space: UInt16 = 32, backtick: UInt16 = 96, tilde: UInt16 = 126
    private static let slash: UInt16 = 47, star: UInt16 = 42, quote: UInt16 = 34, apostrophe: UInt16 = 39, backslash: UInt16 = 92
    private static let less: UInt16 = 60, greater: UInt16 = 62, equals: UInt16 = 61, dollar: UInt16 = 36
    private static let underscore: UInt8 = 95
    private static func isBlank(_ c: UInt16) -> Bool { c == space || c == 9 || c == 13 }
    private static func isLetter(_ c: UInt8) -> Bool { (65...90).contains(c) || (97...122).contains(c) }
    private static func isLetter(_ c: UInt16) -> Bool { c < 128 && isLetter(UInt8(c)) }
    private static func isDigit(_ c: UInt8) -> Bool { (48...57).contains(c) }
    private static func isDigit(_ c: UInt16) -> Bool { (48...57).contains(c) }
}
