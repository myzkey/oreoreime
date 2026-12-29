import Foundation
import Testing
import Domain
import Application
@testable import Session

@Suite("キー番号を使わない操作") @MainActor struct SessionCommandTests {
    private func type(_ text: String, _ h: SessionFixture) {
        for letter in text { #expect(h.session.perform(.type(String(letter)), client: h.client)) }
    }
    @Test func typingConvertingAndConfirmingNeedNoKeys() async throws {
        let h = try SessionFixture()
        type("soshikix", h)
        #expect(h.session.perform(.deleteBackward, client: h.client))
        #expect(h.client.marked.last?.text == "そしき")
        #expect(h.session.perform(.moveLeft, client: h.client) && h.session.cursorUTF16 == 2)
        #expect(h.session.perform(.moveRight, client: h.client) && h.session.cursorUTF16 == 3)
        h.session.perform(.action(.convert), client: h.client); await h.session.waitForIdle()
        let expected = try #require(h.presenter.candidates.first?.key.surface)
        h.session.perform(.action(.confirm), client: h.client); await h.session.waitForIdle()
        #expect(h.client.inserted == [expected])
    }
    @Test func aChosenKeyDoesNotChangeWhatACommandMeans() async throws {
        var shortcuts = CandidateShortcuts.defaults
        shortcuts.keys[.cancel] = CandidateShortcut(code: 97, modifiers: [])
        let chosen = shortcuts
        let h = try SessionFixture(shortcutSettings: { chosen })
        type("soshiki", h)
        h.session.perform(.action(.hiragana), client: h.client)
        #expect(h.client.marked.last?.text == "そしき")
        h.press(97)
        #expect(h.client.marked.last?.text == "")
    }
    @Test func commandsWithNothingToActOnAreLeftToTheApplication() throws {
        let h = try SessionFixture()
        for command in [SessionCommand.deleteBackward, .moveLeft, .moveRight, .action(.confirm), .action(.cancel)] {
            #expect(!h.session.perform(command, client: h.client))
        }
        #expect(h.client.inserted.isEmpty)
    }
}
