import Foundation

/// Text that is written often, put in by choosing it. It keeps its line breaks and
/// indentation exactly as they were registered.
public struct Snippet: Identifiable, Codable, Hashable, Sendable {
    public let id: UUID
    public var name: String
    /// What is typed after the semicolon; empty when it is only found in the list.
    public var command: String
    public var text: String
    public init(id: UUID = UUID(), name: String, command: String = "", text: String) {
        self.id = id; self.name = name; self.command = command; self.text = text
    }
    /// The beginning on one line, for telling it from others.
    public func preview(_ length: Int = 24) -> String {
        let line = text.prefix(200).split(whereSeparator: \.isWhitespace).joined(separator: " ")
        return line.count > length || text.count > 200 ? line.prefix(length) + "…" : line
    }
}

public enum SnippetError: Error, Equatable, Sendable {
    case name, command, reserved(String), taken(String), text, tooMany
}

public struct SnippetLibrary: Codable, Equatable, Sendable {
    public static let preferenceKey = Preferences.snippets.key
    public static let maximumCount = 100, maximumText = 10_000, maximumTotal = 200_000
    /// Lists every snippet, and looks through them with what follows it.
    public static let listCommand = "sn"
    /// Lists what was copied.
    public static let clipboardCommand = "cp"
    /// Nobody's own command changes the meaning of these.
    static let reserved: Set<String> = [listCommand, clipboardCommand]
    public private(set) var version = 1
    public private(set) var snippets: [Snippet]
    public init() { snippets = [] }
    /// Leaves out what could not have been registered.
    public init(keeping snippets: [Snippet]) {
        self.snippets = []
        for snippet in snippets { if let next = try? saving(snippet) { self = next } }
    }
    public func saving(_ snippet: Snippet) throws(SnippetError) -> SnippetLibrary {
        var snippet = snippet
        snippet.name = snippet.name.trimmingCharacters(in: .whitespacesAndNewlines)
        snippet.command = snippet.command.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        snippet.text = snippet.text.replacingOccurrences(of: "\r\n", with: "\n").replacingOccurrences(of: "\r", with: "\n")
        func plain(_ text: String, allowing extra: String) -> Bool {
            text.unicodeScalars.allSatisfy { $0.properties.generalCategory != .control || extra.unicodeScalars.contains($0) }
        }
        guard (1...50).contains(snippet.name.count), snippet.name.unicodeScalars.count <= 200, plain(snippet.name, allowing: "") else { throw .name }
        guard snippet.command.count <= 32, snippet.command.utf8.allSatisfy(Self.isCommandByte), snippet.command.first != "-" else { throw .command }
        guard !Self.reserved.contains(snippet.command) else { throw .reserved(snippet.command) }
        guard !snippet.text.isEmpty, snippet.text.unicodeScalars.count <= Self.maximumText, plain(snippet.text, allowing: "\n\t") else { throw .text }
        if let other = snippets.first(where: { $0.id != snippet.id && !snippet.command.isEmpty && $0.command == snippet.command }) { throw .taken(other.name) }
        var next = self
        if let index = snippets.firstIndex(where: { $0.id == snippet.id }) { next.snippets[index] = snippet } else { next.snippets.append(snippet) }
        guard next.snippets.count <= Self.maximumCount, next.snippets.map(\.text.unicodeScalars.count).reduce(0, +) <= Self.maximumTotal else { throw .tooMany }
        return next
    }
    public func removing(_ id: UUID) -> SnippetLibrary { var next = self; next.snippets.removeAll { $0.id == id }; return next }
    /// What is here stays as it is; the others come after it.
    public func adding(_ others: SnippetLibrary) -> SnippetLibrary {
        let known = Set(snippets.map(\.id)), texts = Set(snippets.map { [$0.name, $0.text] })
        return SnippetLibrary(keeping: snippets + others.snippets.filter { !known.contains($0.id) && !texts.contains([$0.name, $0.text]) }.map { other in
            guard snippets.contains(where: { $0.command == other.command }) else { return other }
            var other = other; other.command = ""; return other
        })
    }
    public func encoded() -> String { (try? JSONEncoder().encode(self)).map { String(decoding: $0, as: UTF8.self) } ?? "" }
    public static func decode(_ value: String?) -> SnippetLibrary {
        guard let value, let stored = try? JSONDecoder().decode(SnippetLibrary.self, from: Data(value.utf8)), stored.version == 1 else { return SnippetLibrary() }
        return SnippetLibrary(keeping: stored.snippets)
    }
    static func isCommandByte(_ byte: UInt8) -> Bool {
        (97...122).contains(byte) || (48...57).contains(byte) || byte == 45 || byte == 95
    }

    public static func continues(_ text: String) -> Bool { !text.isEmpty && text.lowercased().utf8.allSatisfy(isCommandByte) }
    /// The snippets meant by what follows the semicolon, or nil when it is not a
    /// command at all. `kana` spells keys, for finding a Japanese name by its sound.
    public func matches(_ typed: String, kana: (String) -> String?, uses: SnippetUses = SnippetUses()) -> [Snippet]? {
        guard !snippets.isEmpty else { return nil }
        let usual = uses.ordered(snippets)
        let typed = typed.lowercased()
        guard !typed.isEmpty else { return usual }
        // A command typed in full comes before those that only begin like it.
        let named = usual.filter { $0.command.hasPrefix(typed) }
        var found = named.filter { $0.command == typed }
        found += uses.isEmpty ? named.sorted { ($0.command.count, $0.command) < ($1.command.count, $1.command) } : named
        if Self.listCommand.hasPrefix(typed) { found += usual }
        else if typed.hasPrefix(Self.listCommand) {
            let query = String(typed.dropFirst(Self.listCommand.count))
            // The last syllable may not be complete yet.
            var sound = kana(query) ?? ""
            while let last = sound.last, last.isASCII { sound.removeLast() }
            found += usual.filter { snippet in
                let name = snippet.name.lowercased()
                return snippet.command.contains(query) || name.contains(query)
                    || !sound.isEmpty && (try? CandidateKey(reading: name, surface: name))?.reading.contains(sound) == true
            }
        } else if found.isEmpty { return nil }
        var seen = Set<UUID>()
        return found.filter { seen.insert($0.id).inserted }
    }
}

/// The snippets in the preferences, read again only when they change.
public final class SnippetPreference {
    private let read: () -> String?
    private var raw: String?
    private var library = SnippetLibrary()
    public init(read: @escaping () -> String? = { UserDefaults.standard.string(forKey: SnippetLibrary.preferenceKey) }) { self.read = read }
    public func current() -> SnippetLibrary {
        let value = read()
        if value != raw { raw = value; library = SnippetLibrary.decode(value) }
        return library
    }
}
