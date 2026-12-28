import Foundation
import Testing
import Domain
import Infrastructure
@testable import Session

@Suite("Shiftで始める一時的な英字入力") @MainActor struct TemporaryLatinInputTests {
    @Test func shiftStartsAnEditableEnglishWordUntilReturn() throws {
        let h = try SessionFixture()
        #expect(h.press(0, text: "H", modifiers: .shift))
        h.type("ello")
        #expect(h.session.reading == "Hello" && h.client.marked.last?.text == "Hello")
        #expect(!h.presenter.visible && h.client.inserted.isEmpty)
        h.press(36)
        #expect(h.client.inserted == ["Hello"] && h.session.reading.isEmpty)
        h.type("ka"); h.press(36)
        #expect(h.client.inserted == ["Hello", "か"])
    }
    @Test func spacesPunctuationAndTrailingNStayLiteral() throws {
        let h = try SessionFixture()
        h.press(0, text: "O", modifiers: .shift); h.type("pen")
        h.press(49); h.type("API-1.2,[x]?")
        #expect(h.session.reading == "Open API-1.2,[x]?")
        h.press(36)
        #expect(h.client.inserted == ["Open API-1.2,[x]?"])
    }
    @Test func editingAndDeletingTheWholeWordRestoreKana() throws {
        let h = try SessionFixture()
        h.press(0, text: "A", modifiers: .shift); h.type("bc")
        h.press(123); h.press(51); h.type("x"); h.press(124)
        #expect(h.session.reading == "Axc" && h.session.cursorUTF16 == 3)
        for _ in 0..<3 { h.press(51) }
        h.type("ka"); h.press(36)
        #expect(h.client.inserted == ["か"])
    }
    @Test func escapeAndKanaKeyEndTemporaryLatinInput() throws {
        let h = try SessionFixture()
        h.press(0, text: "A", modifiers: .shift); h.type("bc"); h.press(53)
        #expect(h.client.inserted.isEmpty && h.session.reading.isEmpty)
        h.type("ka"); h.press(36)
        h.press(0, text: "O", modifiers: .shift); h.type("pen"); h.press(104)
        h.type("ni"); h.press(36)
        #expect(h.client.inserted == ["か", "Open", "に"])
    }
    @Test func focusChangeCommitsEnglishWithoutLeakingTheMode() throws {
        let h = try SessionFixture()
        h.press(0, text: "O", modifiers: .shift); h.type("pen"); h.session.deactivate()
        #expect(h.client.inserted == ["Open"])
        h.session.activate(h.client); h.type("ka"); h.press(36)
        #expect(h.client.inserted == ["Open", "か"])
    }
    @Test func latinNeverStartsSuggestionsOrLiveConversion() async throws {
        let engine = ScriptedEngine()
        let h = try SessionFixture(engine: engine, automaticSuggestionsEnabled: { true }, liveConversionEnabled: { true })
        h.press(0, text: "H", modifiers: .shift); h.type("ello"); h.press(49); h.type("world")
        await h.session.waitForIdle()
        #expect(await engine.calls.isEmpty)
        #expect(h.session.reading == "Hello world" && !h.presenter.visible)
        h.press(36); await h.session.waitForIdle()
        #expect(await h.store.confirmations.isEmpty)
    }
    @Test func squareBracketKeysUseJapaneseBracketsBeforeConversion() {
        var composer = RomanComposer()
        composer.insert("[]")
        #expect(composer.text == "「」")
    }
}
