import CoreGraphics
import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import Session

/// A document that behaves like an application's text field.
@MainActor private final class DocumentClient: SessionClient {
    var applicationIdentifier: String? = "test.document"
    var secureInput = false
    var caret: CGRect? = CGRect(x: 100, y: 200, width: 1, height: 18)
    var document = NSMutableString(string: "前文後文")
    var selection = NSRange(location: 2, length: 0)
    var marked: NSRange?
    var replaces = true, tellsMarked = true, tellsSelection = true
    /// How many questions are answered before an edit becomes visible.
    var lag = 0
    private var stale: (NSRange, String, Int)?
    var plain: String { document as String }
    var selectedRange: NSRange? {
        guard tellsSelection else { return nil }
        if let (old, _, left) = stale, left > 0 { stale?.2 = left - 1; return old }
        return selection
    }
    var markedRange: NSRange? { tellsMarked ? marked : nil }
    func text(in range: NSRange) -> String? { NSMaxRange(range) <= document.length ? document.substring(with: range) : nil }
    private func put(_ text: String, _ target: NSRange) -> NSRange {
        stale = (selection, plain, lag)
        document.replaceCharacters(in: target, with: text)
        return NSRange(location: target.location, length: text.utf16.count)
    }
    func setMarkedText(_ text: String, cursorUTF16: Int) {
        let range = put(text, marked ?? selection)
        marked = text.isEmpty ? nil : range; selection = NSRange(location: range.location + cursorUTF16, length: 0)
    }
    func insertText(_ text: String) {
        let range = put(text, marked ?? selection); marked = nil; selection = NSRange(location: NSMaxRange(range), length: 0)
    }
    func replace(_ range: NSRange, withMarkedText text: String, cursorUTF16: Int) {
        if replaces { selection = range }
        setMarkedText(text, cursorUTF16: cursorUTF16)
    }
}

@MainActor @Suite("直前の確定の取り消し") struct UndoConfirmationTests {
    @MainActor private final class Fixture {
        let client = DocumentClient(), presenter = TestPresenter(), store = SessionStore(), session: InputSession
        init(live: LiveConversionMode = .off) throws {
            session = InputSession(composer: RomanComposer(), engine: ScriptedEngine([try sessionCandidates()]), store: store, presenter: presenter,
                                   automaticSuggestionsEnabled: { false }, liveConversion: { live }, liveDelay: .milliseconds(1))
            session.activate(client)
        }
        @discardableResult func press(_ code: UInt16, _ modifiers: KeyModifiers = [], text: String? = nil) -> Bool {
            session.handle(InputKey(code, text: text, modifiers: modifiers), client: client)
        }
        func type(_ text: String) { for c in text { press(0, text: String(c)) } }
        func confirm() async { type("soshiki"); press(49); await session.waitForIdle(); press(36); await session.waitForIdle() }
        @discardableResult func undo() async -> Bool { let handled = press(51, .control); await session.waitForIdle(); return handled }
    }
    @Test func anotherCandidateCanBeConfirmedInstead() async throws {
        let h = try Fixture(); await h.confirm()
        #expect(h.client.plain == "前文候補1後文")
        #expect(await h.undo() && h.client.plain == "前文候補1後文" && h.client.marked == NSRange(location: 2, length: 3))
        #expect(h.session.selecting && h.session.reading == "そしき" && h.presenter.visible)
        #expect(await h.store.withdrawn.map(\.surface) == ["候補1"])
        h.press(49); h.press(36); await h.session.waitForIdle()
        #expect(h.client.plain == "前文候補2後文" && h.client.marked == nil)
        #expect(await h.undo()); #expect(h.session.selected == 1 && h.client.marked != nil)
    }
    @Test func theReadingCanBeEditedAfterUndo() async throws {
        let h = try Fixture(); await h.confirm(); await h.undo()
        h.press(53); #expect(h.client.plain == "前文そしき後文"); h.press(51); #expect(h.client.plain == "前文そし後文")
    }
    @Test func kanaIsOfferedCandidates() async throws {
        let h = try Fixture(); h.type("soshiki"); h.press(36); await h.session.waitForIdle()
        #expect(h.client.plain == "前文そしき後文"); await h.undo()
        #expect(h.client.plain == "前文候補1後文" && h.session.selecting && h.client.marked != nil)
        #expect(await h.store.withdrawn.isEmpty)
    }
    @Test func liveConversionCanBeUndone() async throws {
        let h = try Fixture(live: .always); h.type("soshiki"); await h.session.waitForIdle(); h.press(36); await h.session.waitForIdle()
        #expect(h.client.plain == "前文候補1後文"); await h.undo()
        #expect(h.session.selecting && h.client.marked == NSRange(location: 2, length: 3) && h.presenter.candidates.count > 1)
    }
    @Test func aSlowClientIsWaitedFor() async throws {
        let h = try Fixture(); h.client.lag = 3; await h.confirm(); h.client.lag = 0; _ = h.client.selectedRange
        #expect(await h.undo() && h.client.marked != nil && h.client.plain == "前文候補1後文")
    }
    @Test func onlyTheVeryNextKeyUndoes() async throws {
        for code: UInt16 in [123, 51, 36, 102] {
            let h = try Fixture(); await h.confirm(); h.press(code)
            let text = h.client.plain; #expect(await !h.undo()); #expect(h.client.plain == text && h.client.marked == nil)
        }
        let h = try Fixture(); #expect(await !h.undo())
    }
    @Test func changedTextOrCaretIsLeftAlone() async throws {
        let changes: [@MainActor (DocumentClient) -> Void] = [
            { $0.document.replaceCharacters(in: NSRange(location: 2, length: 1), with: "別") },
            { $0.selection = NSRange(location: 0, length: 0) }, { $0.selection = NSRange(location: 2, length: 3) },
            { $0.document.insert("候補1", at: 0); $0.selection = NSRange(location: 3, length: 0) },
            { $0.applicationIdentifier = "other" }, { $0.secureInput = true }, { $0.document.setString("") }, { $0.tellsSelection = false }
        ]
        for change in changes {
            let h = try Fixture(); await h.confirm(); change(h.client); let text = h.client.plain
            #expect(await h.undo()); #expect(h.client.plain == text && h.client.marked == nil && !h.session.selecting && h.session.reading.isEmpty)
            #expect(await h.store.withdrawn.isEmpty)
        }
    }
    @Test(arguments: [true, false]) func clientsWithoutReplacementKeepTheirText(tellsMarked: Bool) async throws {
        let h = try Fixture(); h.client.replaces = false; h.client.tellsMarked = tellsMarked
        h.type("soshiki"); h.press(98); h.press(36); await h.session.waitForIdle(); #expect(h.client.plain == "前文ソシキ後文")
        #expect(await h.undo()); #expect(h.client.plain == "前文ソシキ後文" && h.client.marked == nil && !h.session.selecting)
        #expect(await h.store.withdrawn.isEmpty)
    }
    @Test func focusChangesAndSecureFieldsForget() async throws {
        let h = try Fixture(); await h.confirm(); h.session.deactivate(); h.session.activate(h.client)
        #expect(await !h.undo())
        let s = try Fixture(); s.client.secureInput = true; await s.confirm(); s.client.secureInput = false
        #expect(await !s.undo())
    }
    @Test func keysTypedDuringTheReplacementFollowIt() async throws {
        let h = try Fixture(); await h.confirm(); h.press(51, .control); h.press(49); h.press(36); await h.session.waitForIdle()
        #expect(h.client.plain == "前文候補2後文")
    }
    @Test func ruleUndoIsSeparate() async throws {
        let h = try Fixture(); await h.confirm(); #expect(!h.press(6, .control)); #expect(h.client.plain == "前文候補1後文")
    }
    @Test func withdrawingRestoresTheHistoryExactly() async throws {
        try await withTestStore { store, url in
            try await store.setLearning(enabled: true, applications: [], everywhere: true, useSaved: true)
            let a = try testKey("組織"), b = try testKey("素式"), app = "app"
            try await store.recordConfirmation(a, passedOver: [b], application: app, secure: false)
            try await store.recordConfirmation(b, passedOver: [a], application: app, secure: false)
            let before = await store.snapshot().statistics
            try await store.recordConfirmation(a, passedOver: [b], application: app, secure: false)
            try await store.recordConfirmation(a, application: app, secure: false)
            try await store.withdrawConfirmations([a, a])
            #expect(await store.snapshot().statistics == before)
            let reopened = try SQLiteStore(url: url); #expect(await reopened.snapshot().statistics == before); await reopened.close()
            try await store.withdrawConfirmations([try testKey("無関係")]); #expect(await store.snapshot().statistics == before)
            try await store.resetStatistics(); try await store.withdrawConfirmations([a, b]); #expect(await store.snapshot().statistics.isEmpty)
        }
    }
}
