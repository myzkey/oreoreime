import Foundation
#if canImport(Combine)
import Combine
#endif
import Domain
import Application

/// The clipboard of the system.
@MainActor public protocol ClipboardSource: AnyObject {
    /// Changes with every copy; looking at it reads nothing.
    var changeCount: Int { get }
    /// Whether text can be read without the system asking the user each time.
    var readsFreely: Bool { get }
    func content() async -> ClipboardContent
}

/// Reads the clipboard when asked and, only when the user wants it, remembers
/// what was copied for a while.
@MainActor public final class ClipboardModel: ObservableObject, ClipboardReading {
    @Published public private(set) var history = ClipboardHistory()
    @Published public private(set) var collects: Bool
    /// What the list in the settings is narrowed to. Like the copies, it is kept
    /// only in memory.
    @Published public var search = ""
    private let source: any ClipboardSource, preferences: UserDefaults
    private let now: () -> Date
    /// Asked for the application in front: nothing is remembered where it holds.
    private let isPrivate: @MainActor () -> Bool
    private var seen: Int
    private var watching: Task<Void, Never>?
    public init(source: any ClipboardSource, preferences: UserDefaults = .standard, now: @escaping () -> Date = { Date() }, isPrivate: @escaping @MainActor () -> Bool) {
        self.source = source; self.preferences = preferences; self.now = now; self.isPrivate = isPrivate
        collects = preferences.bool(forKey: ClipboardHistory.collectsKey); seen = source.changeCount
    }
    public var readsFreely: Bool { source.readsFreely }
    public var hidesPreview: Bool { preferences.bool(forKey: ClipboardHistory.hidesPreviewKey) }
    /// What was copied before it was turned on stays unknown, and turning it off
    /// forgets everything.
    public func setCollects(_ value: Bool) {
        preferences.set(value, forKey: ClipboardHistory.collectsKey)
        collects = value; seen = source.changeCount; history.clear(); search = ""; watch()
    }
    /// The copies the search finds, newest first; all of them without a search.
    public var shownItems: [ClipboardItem] { history.items(matching: search.trimmingCharacters(in: .whitespacesAndNewlines)) }
    public var isSearching: Bool { !search.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    public func remove(_ id: UUID) { history.remove(id) }
    /// Everything goes, whatever is searched for.
    public func clear() { history.clear(); search = "" }
    /// Nothing runs unless it is turned on.
    public func watch() {
        watching?.cancel(); watching = nil
        guard collects else { return }
        watching = Task { [weak self] in
            while !Task.isCancelled {
                do { try await Task.sleep(for: .seconds(1)) } catch { return }
                await self?.look()
            }
        }
    }
    func look() async {
        guard collects else { return }
        if history.items.contains(where: { $0.copied.map { now().timeIntervalSince($0) > ClipboardHistory.lifetime } ?? true }) { history.prune(at: now()) }
        let count = source.changeCount
        guard count != seen else { return }
        // A copy made in private stays unknown afterwards, too.
        seen = count
        guard !isPrivate(), source.readsFreely, case .text(let text) = await source.content(),
              collects, source.changeCount == count, !isPrivate() else { return }
        history.add(text, at: now())
    }
    public func read() async -> ClipboardResult {
        let current = await source.content()
        history.prune(at: now())
        var items = history.items
        if case .text(let text) = current {
            let known = items.first { $0.text == text }
            items.removeAll { $0.text == text }; items.insert(known ?? ClipboardItem(text: text), at: 0)
        }
        return ClipboardResult(current: current, items: items)
    }
}
