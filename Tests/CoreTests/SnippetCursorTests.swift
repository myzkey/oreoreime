import Foundation
import Testing
@testable import Domain
import Application
import Infrastructure
@testable import Session

private let issue = Snippet(name: "Issue", command: "issue", text: "## 概要\n{{cursor}}\n## 確認項目")
private let plain = Snippet(name: "署名", command: "sig", text: "よろしくお願いします。\n\t以上")

/// A field that keeps its text, as an application does, and may not do all that is asked.
@MainActor private final class Document: SessionClient {
    enum Support { case full, noRanges, ignoresReplacement, misreportsCaret }
    var support: Support
    var applicationIdentifier: String? = "test.allowed"
    var secureInput = false
    var caret: CGRect? = CGRect(x: 100, y: 200, width: 1, height: 18)
    let text: NSMutableString
    var selection: NSRange, marked: NSRange?
    var replacements = 0, textReads = 0, rangeQuestions = 0
    var onInsert: (() -> Void)?
    init(_ text: String = "", support: Support = .full) {
        self.text = NSMutableString(string: text); self.support = support; selection = NSRange(location: text.utf16.count, length: 0)
    }
    private func put(_ value: String, over range: NSRange) { text.replaceCharacters(in: range, with: value) }
    func setMarkedText(_ value: String, cursorUTF16: Int) {
        let range = marked ?? selection; put(value, over: range)
        marked = value.isEmpty ? nil : NSRange(location: range.location, length: value.utf16.count)
        selection = NSRange(location: range.location + cursorUTF16, length: 0)
    }
    func insertText(_ value: String) {
        let range = marked ?? selection; put(value, over: range); marked = nil
        selection = NSRange(location: range.location + value.utf16.count, length: 0); onInsert?()
    }
    var selectedRange: NSRange? {
        rangeQuestions += 1
        switch support {
        case .noRanges: return nil
        case .misreportsCaret: return NSRange(location: 0, length: 0)
        default: return selection
        }
    }
    var markedRange: NSRange? { support == .noRanges ? nil : marked }
    func text(in range: NSRange) -> String? { textReads += 1; return text.substring(with: range) }
    func replace(_ range: NSRange, withMarkedText value: String, cursorUTF16: Int) {
        replacements += 1
        guard support != .ignoresReplacement else { return }
        put(value, over: range); marked = value.isEmpty ? nil : NSRange(location: range.location, length: value.utf16.count)
        selection = NSRange(location: range.location + cursorUTF16, length: 0)
    }
    var string: String { text as String }
    var caretText: String { text.substring(to: selection.location) }
}

@MainActor private final class Fixture {
    let presenter = TestPresenter(), store = SessionStore(), session: InputSession, client: Document
    init(_ client: Document, snippets: [Snippet] = [issue, plain]) {
        let library = SnippetLibrary(keeping: snippets)
        self.client = client
        session = InputSession(composer: RomanComposer(), engine: ScriptedEngine(), store: store, presenter: presenter,
                               liveDelay: .milliseconds(1), snippets: { library })
        session.activate(client)
    }
    @discardableResult func press(_ code: UInt16, text: String? = nil) async -> Bool {
        let handled = session.handle(InputKey(code, text: text, modifiers: []), client: client); await session.waitForIdle(); return handled
    }
    func type(_ keys: String) async { for key in keys { await press(0, text: String(key)) } }
    func expand(_ command: String) async { await type(";" + command); await press(49); await press(36) }
}

@Suite("定型文の入力位置", .timeLimit(.minutes(1))) @MainActor struct SnippetCursorTests {
    @Test func theIssueTemplateLeavesTheCaretUnderTheSummary() async {
        let h = Fixture(Document("前置き\n")); await h.expand("issue")
        #expect(h.client.string == "前置き\n## 概要\n\n## 確認項目")
        #expect(h.client.caretText == "前置き\n## 概要\n" && h.client.selection.length == 0 && h.client.marked == nil)
        #expect(h.client.replacements == 1 && h.client.textReads == 0 && h.session.reading.isEmpty && !h.presenter.visible)
        // What is typed next goes where the caret is.
        await h.type("a"); #expect(h.client.marked != nil && h.client.string.hasPrefix("前置き\n## 概要\nあ"))
    }
    @Test func fieldsThatCannotMoveTheCaretGetAllOfTheTextWithTheCaretAtTheEnd() async {
        for support in [Document.Support.noRanges, .ignoresReplacement, .misreportsCaret] {
            let h = Fixture(Document("x", support: support)); await h.expand("issue")
            #expect(h.client.string == "x## 概要\n\n## 確認項目", "\(support)")
            #expect(h.client.selection == NSRange(location: h.client.text.length, length: 0), "\(support)")
            #expect(h.client.replacements == (support == .ignoresReplacement ? 1 : 0), "\(support)")
        }
        // A client that knows nothing of ranges only ever gets the text.
        let client = TestClient(), presenter = TestPresenter(), library = SnippetLibrary(keeping: [issue])
        let session = InputSession(composer: RomanComposer(), engine: ScriptedEngine(), store: SessionStore(), presenter: presenter, liveDelay: .milliseconds(1), snippets: { library })
        session.activate(client)
        for key in ";issue" { _ = session.handle(InputKey(0, text: String(key), modifiers: []), client: client); await session.waitForIdle() }
        _ = session.handle(InputKey(49, text: nil, modifiers: []), client: client); await session.waitForIdle()
        _ = session.handle(InputKey(36, text: nil, modifiers: []), client: client); await session.waitForIdle()
        #expect(client.inserted == ["## 概要\n\n## 確認項目"])
    }
    @Test func snippetsWithoutTheMarkGoInAsBefore() async {
        let h = Fixture(Document("x")); let asked = h.client.rangeQuestions; await h.expand("sig")
        #expect(h.client.string == "x" + plain.text && h.client.caretText == h.client.string && h.client.replacements == 0)
        #expect(h.client.rangeQuestions == asked)
    }
    @Test func aFieldThatTurnsProtectedOrChangesIsNotEditedAgain() async {
        let secure = Fixture(Document()); secure.client.onInsert = { secure.client.secureInput = true }; await secure.expand("issue")
        #expect(secure.client.string == "## 概要\n\n## 確認項目" && secure.client.replacements == 0)
        // Something else changed the field as the text went in.
        let moved = Fixture(Document()); moved.client.onInsert = { moved.client.selection = NSRange(location: 0, length: 0) }; await moved.expand("issue")
        #expect(moved.client.string == "## 概要\n\n## 確認項目" && moved.client.replacements == 0)
    }
    @Test func theCaretIsCountedInUTF16AndNeverSplitsACharacter() async {
        let emoji = Snippet(name: "絵文字", command: "emoji", text: "👨‍👩‍👧 {{cursor}}🇯🇵\t終")
        let h = Fixture(Document("😀"), snippets: [emoji]); await h.expand("emoji")
        #expect(h.client.string == "😀👨‍👩‍👧 🇯🇵\t終" && h.client.caretText == "😀👨‍👩‍👧 ")
    }

    @Test func theMarkIsReadOnceAndCanBeWrittenAsItself() {
        func expand(_ text: String, copy: String? = nil) -> Snippet.Expansion { Snippet(name: "n", text: text).expanded(with: copy) }
        #expect(expand(issue.text) == Snippet.Expansion(text: "## 概要\n\n## 確認項目", caretUTF16: "## 概要\n".utf16.count))
        #expect(expand("a{{cursor}}b{{cursor}}c") == Snippet.Expansion(text: "abc", caretUTF16: 1))
        #expect(expand("\\{{cursor}} と {{cursor}}") == Snippet.Expansion(text: "{{cursor}} と ", caretUTF16: 13))
        #expect(expand("\\{{cursor}}") == Snippet.Expansion(text: "{{cursor}}", caretUTF16: nil))
        #expect(expand("{{cursor}}\n\t本文") == Snippet.Expansion(text: "\n\t本文", caretUTF16: 0))
        #expect(expand("末尾{{cursor}}") == Snippet.Expansion(text: "末尾", caretUTF16: 2))
        #expect(expand("👍{{cursor}}x").caretUTF16 == 2)
        // Joined into one character once the mark is gone, it has no place inside.
        #expect(expand("🇯{{cursor}}🇵") == Snippet.Expansion(text: "🇯🇵", caretUTF16: nil))
        #expect(expand("{{cursor}}\u{301}").caretUTF16 == nil)
        // Nothing else changes, with or without a mark.
        #expect(expand(plain.text) == Snippet.Expansion(text: plain.text, caretUTF16: nil))
        #expect(expand("{{clipboard}} {{cursor}}") == Snippet.Expansion(text: "{{clipboard}} ", caretUTF16: 14))
    }
    @Test func theCopyIsNeverLookedThroughAndAlwaysCountsAsWritten() {
        let template = Snippet(name: "n", text: "A{{clipboard}}B{{cursor}}C{{clipboard:select}}")
        let copy = "x👍{{cursor}}\\{{cursor}}"
        #expect(template.expanded(with: copy) == Snippet.Expansion(text: "A" + copy + "BC" + copy, caretUTF16: ("A" + copy + "B").utf16.count))
        #expect(Snippet(name: "n", text: "[{{clipboard}}]").expanded(with: "{{cursor}}") == Snippet.Expansion(text: "[{{cursor}}]", caretUTF16: nil))
        let item = Snippet(name: "", command: SnippetLibrary.clipboardCommand, text: "a{{cursor}}b")
        #expect(item.expanded() == Snippet.Expansion(text: "a{{cursor}}b", caretUTF16: nil) && item.preview() == "a{{cursor}}b")
    }
    @Test func thePreviewShowsWhereTheCaretGoes() {
        #expect(issue.preview(40) == "## 概要 \(Snippet.caretSymbol) ## 確認項目")
        #expect(Snippet(name: "n", text: "宛先{{cursor}}様").preview() == "宛先\(Snippet.caretSymbol)様")
        #expect(plain.preview() == "よろしくお願いします。 以上")
    }
    @Test func theMarkIsKeptAsWrittenInSettingsAndBackups() {
        let library = SnippetLibrary(keeping: [issue, plain])
        #expect(library.snippets.map(\.text) == [issue.text, plain.text] && SnippetLibrary.decode(library.encoded()) == library)
        // What was stored before the mark existed reads the same.
        let stored = #"{"version":1,"snippets":[{"id":"8D9C2E0A-6B1F-4C4B-9E5B-2D7A0C1E3F40","name":"依頼","command":"req","text":"確認：\n{{clipboard}}\n以上"}]}"#
        #expect(SnippetLibrary.decode(stored).snippets.map(\.text) == ["確認：\n{{clipboard}}\n以上"])
    }
}
