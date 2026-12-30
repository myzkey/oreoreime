import Domain
import Application

/// Keeps the supplied kana editor while a Shift-started English phrase is edited.
struct SessionComposition: CompositionEditing {
    private var kana: any CompositionEditing
    private var latin: CompositionBuffer?
    /// The keys of a command. The kana editor follows along, so that they can
    /// become ordinary text at any time.
    private(set) var command: String?
    init(kana: any CompositionEditing) { self.kana = kana }
    var isLatin: Bool { latin != nil }
    /// A mark alone still looks as it always does.
    private var shownCommand: String? { command.flatMap { $0.count > 1 ? $0 : nil } }
    var text: String { latin?.text ?? shownCommand ?? kana.text }
    var committedText: String { latin?.text ?? shownCommand ?? kana.committedText }
    var typedText: String { latin?.text ?? kana.typedText }
    func typedText(in range: Range<Int>) -> String? { latin == nil ? kana.typedText(in: range) : nil }
    func spelled(_ keys: String) -> String? { latin == nil ? kana.spelled(keys) : nil }
    var cursorUTF16: Int { latin?.utf16Cursor ?? shownCommand?.utf16.count ?? kana.cursorUTF16 }
    /// Only where the key stands for itself: a table may give it another meaning.
    mutating func beginCommand() -> Bool {
        guard latin == nil, kana.text.isEmpty else { return false }
        kana.insert(";")
        guard [";", "；"].contains(kana.text) else { kana.clear(); return false }
        command = ";"; return true
    }
    mutating func leaveCommand() { command = nil }
    mutating func beginLatin() { kana.clear(); latin = CompositionBuffer() }
    mutating func insert(_ text: String) {
        if latin != nil { latin?.insert(text) } else { kana.insert(text); command?.append(text) }
    }
    mutating func insertKana(_ value: Character, keys: String) {
        if latin != nil { latin?.insert(keys) } else { kana.insertKana(value, keys: keys); command?.append(keys) }
    }
    mutating func load(_ text: String) { latin = nil; command = nil; kana.load(text) }
    mutating func deleteBackward() {
        if latin != nil {
            latin?.deleteBackward()
            if latin?.text.isEmpty == true { latin = nil }
        } else if let keys = command {
            let rest = String(keys.dropLast())
            kana.clear(); kana.insert(rest); command = rest.isEmpty ? nil : rest
        } else { kana.deleteBackward() }
    }
    mutating func removeFirst(_ count: Int) { if latin == nil { kana.removeFirst(count) } }
    mutating func move(_ delta: Int) {
        if latin != nil { latin?.move(delta) } else { kana.move(delta) }
    }
    mutating func clear() { kana.clear(); latin = nil; command = nil }
}
