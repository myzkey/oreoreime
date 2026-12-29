import Domain
import Application

/// Keeps the supplied kana editor while a Shift-started English phrase is edited.
struct SessionComposition: CompositionEditing {
    private var kana: any CompositionEditing
    private var latin: CompositionBuffer?
    init(kana: any CompositionEditing) { self.kana = kana }
    var isLatin: Bool { latin != nil }
    var text: String { latin?.text ?? kana.text }
    var committedText: String { latin?.text ?? kana.committedText }
    var typedText: String { latin?.text ?? kana.typedText }
    func typedText(in range: Range<Int>) -> String? { latin == nil ? kana.typedText(in: range) : nil }
    func spelled(_ keys: String) -> String? { latin == nil ? kana.spelled(keys) : nil }
    var cursorUTF16: Int { latin?.utf16Cursor ?? kana.cursorUTF16 }
    mutating func beginLatin() { kana.clear(); latin = CompositionBuffer() }
    mutating func insert(_ text: String) {
        if latin != nil { latin?.insert(text) } else { kana.insert(text) }
    }
    mutating func load(_ text: String) { latin = nil; kana.load(text) }
    mutating func deleteBackward() {
        if latin != nil {
            latin?.deleteBackward()
            if latin?.text.isEmpty == true { latin = nil }
        } else { kana.deleteBackward() }
    }
    mutating func removeFirst(_ count: Int) { if latin == nil { kana.removeFirst(count) } }
    mutating func move(_ delta: Int) {
        if latin != nil { latin?.move(delta) } else { kana.move(delta) }
    }
    mutating func clear() { kana.clear(); latin = nil }
}
