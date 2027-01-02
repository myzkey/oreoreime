import Foundation

/// How often each snippet was put in, for listing the usual ones first.
public struct SnippetUses: Codable, Equatable, Sendable {
    public static let preferenceKey = Preferences.snippetUses.key, ordersKey = Preferences.snippetsByUse.key
    static let maximum = 100
    private struct Use: Codable, Equatable, Sendable { var count: Int, turn: Int }
    private var uses: [String: Use] = [:]
    private var turn = 0
    public init() {}
    public var isEmpty: Bool { uses.isEmpty }
    /// Old habits count for less: once one is used very often, all are halved.
    public func adding(_ id: UUID, in library: SnippetLibrary) -> SnippetUses {
        let known = Set(library.snippets.map(\.id.uuidString)); guard known.contains(id.uuidString) else { return self }
        var next = self
        next.uses = next.uses.filter { known.contains($0.key) }; next.turn += 1
        next.uses[id.uuidString] = Use(count: (next.uses[id.uuidString]?.count ?? 0) + 1, turn: next.turn)
        if next.uses[id.uuidString]!.count >= Self.maximum { next.uses = next.uses.mapValues { Use(count: $0.count / 2, turn: $0.turn) } }
        return next
    }
    /// Those used equally often: the last one first, then as registered.
    func ordered(_ snippets: [Snippet]) -> [Snippet] {
        guard !uses.isEmpty else { return snippets }
        return snippets.enumerated().map { (place: $0.offset, use: uses[$0.element.id.uuidString] ?? Use(count: 0, turn: 0), snippet: $0.element) }
            .sorted { ($1.use.count, $1.use.turn, $0.place) < ($0.use.count, $0.use.turn, $1.place) }.map(\.snippet)
    }
}

/// Kept in the preferences, and gone when the order by use is turned off.
public final class SnippetUsePreference {
    private let preferences: UserDefaults
    public init(preferences: UserDefaults = .standard) { self.preferences = preferences }
    public static func isOn(_ preferences: UserDefaults) -> Bool { Preferences.snippetsByUse.value(in: preferences) }
    public func current() -> SnippetUses {
        guard Self.isOn(preferences), let stored = preferences.data(forKey: SnippetUses.preferenceKey) else { return SnippetUses() }
        return (try? JSONDecoder().decode(SnippetUses.self, from: stored)) ?? SnippetUses()
    }
    public func record(_ id: UUID, in library: SnippetLibrary) {
        guard Self.isOn(preferences), let data = try? JSONEncoder().encode(current().adding(id, in: library)) else { return }
        preferences.set(data, forKey: SnippetUses.preferenceKey)
    }
}
