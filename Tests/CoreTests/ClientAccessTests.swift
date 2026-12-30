import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import Session

/// What is read out of the applications that are typed into. See docs/access.md.
@Suite("入力先から読む範囲", .timeLimit(.minutes(1))) @MainActor struct ClientAccessTests {
    @MainActor private final class Fixture {
        let client = DocumentClient(), presenter = TestPresenter(), store = SessionStore(), session: InputSession
        init(suggestions: Bool = true) throws {
            session = InputSession(composer: RomanComposer(), engine: ScriptedEngine([try sessionCandidates()]), store: store, presenter: presenter,
                                   automaticSuggestionsEnabled: { suggestions }, liveDelay: .milliseconds(1))
            session.activate(client)
        }
        @discardableResult func press(_ code: UInt16, _ modifiers: KeyModifiers = [], text: String? = nil) async -> Bool {
            let handled = session.handle(InputKey(code, text: text, modifiers: modifiers), client: client); await session.waitForIdle(); return handled
        }
        func type(_ text: String) async { for c in text { await press(0, text: String(c)) } }
    }
    @Test func typingAndChoosingReadNothing() async throws {
        let h = try Fixture(); await h.type("soshiki"); await h.press(49); await h.press(125); await h.press(126); await h.press(53)
        #expect(h.client.reads.isEmpty && h.client.plain == "前文そしき後文")
    }
    @Test func afterConfirmingOnlyThatTextIsRead() async throws {
        let h = try Fixture(); await h.type("soshiki"); await h.press(49); await h.press(36)
        #expect(!h.client.reads.isEmpty && h.client.reads.allSatisfy { $0 == NSRange(location: 2, length: 3) })
        await h.press(51, .control); #expect(h.client.marked != nil && h.client.reads.allSatisfy { $0 == NSRange(location: 2, length: 3) })
    }
    @Test func protectedFieldsAreNeverRead() async throws {
        let h = try Fixture(); h.client.secureInput = true; h.client.selection = NSRange(location: 0, length: 2)
        await h.press(15, [.control, .shift]); await h.type("soshiki"); await h.press(49); await h.press(36); await h.press(51, .control)
        #expect(h.client.reads.isEmpty)
    }
    @Test func everythingBasicWorksWhereNothingCanBeRead() async throws {
        let h = try Fixture(); h.client.tellsSelection = false; h.client.tellsMarked = false; h.client.tellsText = false; h.client.caret = nil
        await h.type("soshiki"); #expect(h.presenter.visible); await h.press(49); await h.press(125); await h.press(36)
        #expect(h.client.plain == "前文候補2後文" && h.client.reads.isEmpty); #expect(await h.store.confirmations.count == 1)
        // Taking it back needs to see it, so it stays.
        await h.press(51, .control); #expect(h.client.plain == "前文候補2後文" && h.client.marked == nil)
    }
    @Test func leavingEndsTheSearchForWhatWasConfirmed() async throws {
        let h = try Fixture(), other = DocumentClient(); other.applicationIdentifier = "other"
        h.client.lag = 1_000; await h.type("soshiki"); await h.press(49)
        h.session.handle(InputKey(36), client: h.client); h.session.handle(InputKey(123), client: other); await h.session.waitForIdle()
        let count = h.client.reads.count; try await Task.sleep(for: .milliseconds(20)); #expect(h.client.reads.count == count && other.reads.isEmpty)
        #expect(!h.client.reads.contains { $0.length > 3 })
    }
    @Test func longTextIsNotReadBack() async throws {
        #expect(ClientText.allows(NSRange(location: 0, length: 1_000)) && !ClientText.allows(NSRange(location: 0, length: 1_001)) && !ClientText.allows(NSRange(location: 0, length: 0)) && !ClientText.allows(NSRange(location: -1, length: 3)))
        let h = try Fixture(suggestions: false); for _ in 0..<1_001 { h.session.handle(InputKey(0, text: "a"), client: h.client) }
        await h.press(36); #expect(h.client.plain.count == 1_005 && h.client.reads.isEmpty)
    }
}
