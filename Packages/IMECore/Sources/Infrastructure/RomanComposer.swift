import Domain
import Application

public struct RomanComposer: CompositionEditing {
    private var value = RomanInput()
    private let table: () -> CompiledRomanTable
    public init(table: @escaping () -> CompiledRomanTable = { .standard }) { self.table = table }
    public var text: String { value.text }
    public var committedText: String { value.committedText }
    public var typedText: String { value.typedText }
    public func typedText(in range: Range<Int>) -> String? { value.typedText(in: range) }
    public func spelled(_ keys: String) -> String? { value.spelled(keys) }
    public var cursorUTF16: Int { value.cursorUTF16 }
    public mutating func insert(_ text: String) { value.use(table()); value.insert(text) }
    public mutating func insertKana(_ kana: Character, keys: String) { value.use(table()); value.insertKana(kana, keys: keys) }
    public mutating func load(_ text: String) { value.clear(); value.use(table()); value.load(text) }
    public mutating func deleteBackward() { value.deleteBackward() }
    public mutating func removeFirst(_ count: Int) { value.removeFirst(count) }
    public mutating func move(_ delta: Int) { value.move(delta) }
    public mutating func clear() { value.clear() }
}
