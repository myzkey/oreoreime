import Foundation

public struct ClipboardItem: Identifiable, Equatable, Sendable {
    public let id: UUID
    public let text: String
    /// Unknown for what was copied before anyone looked.
    public let copied: Date?
    public init(id: UUID = UUID(), text: String, copied: Date? = nil) { self.id = id; self.text = text; self.copied = copied }
    public func age(at now: Date) -> String {
        guard let copied else { return "今のコピー" }
        let minutes = max(0, Int(now.timeIntervalSince(copied) / 60))
        return minutes == 0 ? "1分以内" : minutes < 60 ? "\(minutes)分前" : "\(minutes / 60)時間前"
    }
}

/// What the clipboard holds now, or why it is not offered.
public enum ClipboardContent: Equatable, Sendable {
    case text(String), empty, secret, tooLong, denied
    public var explanation: String {
        switch self {
        case .text: ""
        case .empty: "コピーした文字がありません"
        case .secret: "機密の印が付いたコピーは出しません"
        case .tooLong: "コピーした文字が長すぎます"
        case .denied: "コピー内容の読み取りが許可されていません"
        }
    }
}

/// Copied text, newest first. It is only ever held in memory.
public struct ClipboardHistory: Equatable, Sendable {
    public static let collectsKey = Preferences.clipboardHistory.key, hidesPreviewKey = Preferences.clipboardHidesPreview.key
    public static let maximumCount = 100, maximumText = 100_000, maximumTotal = 2_000_000
    public static let lifetime: TimeInterval = 24 * 60 * 60
    /// The longest text that is offered at all.
    public static let maximumCurrent = 1_000_000
    public private(set) var items: [ClipboardItem] = []
    public init() {}
    /// Text that is too long is left out rather than cut. The same text again
    /// only moves to the front.
    public mutating func add(_ text: String, at now: Date) {
        prune(at: now)
        let length = text.unicodeScalars.count
        guard length <= Self.maximumText, text.contains(where: { !$0.isWhitespace }) else { return }
        items.removeAll { $0.text == text }
        items.insert(ClipboardItem(text: text, copied: now), at: 0)
        var total = 0
        items = Array(items.prefix(Self.maximumCount).prefix { total += $0.text.unicodeScalars.count; return total <= Self.maximumTotal })
    }
    public mutating func prune(at now: Date) {
        // A clock that was set back must not keep anything for longer.
        items.removeAll { $0.copied.map { !(0...Self.lifetime).contains(now.timeIntervalSince($0)) } ?? true }
    }
    public mutating func remove(_ id: UUID) { items.removeAll { $0.id == id } }
    public mutating func clear() { items = [] }
    /// How a copy is looked for, the same after `;cp` as in the settings: the
    /// query in any case, or the kana it spells when there is one.
    public static func matches(_ text: String, query: String, kana: String? = nil) -> Bool {
        let query = query.lowercased()
        if query.isEmpty { return true }
        if text.lowercased().contains(query) { return true }
        guard let kana, !kana.isEmpty else { return false }
        return text.contains(kana)
    }
    /// Newest first, as they are kept.
    public func items(matching query: String, kana: String? = nil) -> [ClipboardItem] {
        items.filter { Self.matches($0.text, query: query, kana: kana) }
    }
}

public extension Snippet {
    /// Replaced by what is copied, or by a copy chosen for it.
    static let copyMark = "{{clipboard}}", choiceMark = "{{clipboard:select}}"
    /// The command of a copy, which no registered text can have.
    var isCopy: Bool { command == SnippetLibrary.clipboardCommand }
    var choosesCopy: Bool { text.contains(Self.choiceMark) }
    var usesClipboard: Bool { !isCopy && (choosesCopy || text.contains(Self.copyMark)) }
    /// What is put in is never looked through for marks itself.
    func filled(with copy: String) -> String {
        text.components(separatedBy: Self.choiceMark).map { $0.components(separatedBy: Self.copyMark).joined(separator: copy) }.joined(separator: copy)
    }
}
