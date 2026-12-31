import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import Session

/// Everything here is made up; 「ひみつ」 stands for what must not get out.
@MainActor @Suite("保護された入力欄") struct ProtectedInputTests {
    private func own(_ surface: String, _ reading: String = "そしき") throws -> CandidateStatistics {
        var statistics = CandidateStatistics(key: try CandidateKey(reading: reading, surface: surface)); statistics.positiveCount = 5
        return statistics
    }
    private func surfaces(_ h: SessionFixture) -> [String] { h.presenter.candidates.map(\.key.surface) }

    @Test(arguments: [false, true]) func theEngineIsNotAskedWhileTyping(live: Bool) async throws {
        let engine = BarrierEngine()
        let h = try SessionFixture(engine: engine, automaticSuggestionsEnabled: { true }, liveConversionEnabled: { live }, learnedLive: true)
        h.client.secureInput = true; h.type("soshiki"); await h.session.waitForIdle()
        h.press(51); h.press(123); h.press(36); await h.session.waitForIdle()
        #expect(await engine.calls.isEmpty && h.presenter.shows == 0 && h.client.inserted == ["そし"])
        #expect(await h.store.confirmations.isEmpty)
    }
    @Test func askedForCandidatesHoldNothingPersonal() async throws {
        let h = try SessionFixture(); await h.store.learn([try own("ひみつ")])
        try await h.store.setRule(CandidateRule(key: CandidateKey(reading: "そしき", surface: "候補3"), kind: .pin, weight: 0))
        try await h.store.setRule(CandidateRule(key: CandidateKey(reading: "そしき", surface: "候補2"), kind: .block, weight: 0))
        await h.convert(); #expect(surfaces(h).first == "候補3" && surfaces(h).contains("ひみつ"))
        h.session.deactivate(); h.client.secureInput = true; h.session.activate(h.client)
        await h.convert()
        // Excluded words stay excluded: showing one would not protect anything.
        #expect(surfaces(h).prefix(2) == ["候補1", "候補3"] && !surfaces(h).contains("ひみつ") && !surfaces(h).contains("候補2"))
    }
    @Test func theUserDictionaryStaysOutOfIt() async throws {
        let store = OwnWords(PolicySnapshot(dictionary: [DictionaryEntry(key: try CandidateKey(reading: "そしき", surface: "ひみつ"))]))
        let engine = ScriptedEngine([try sessionCandidates()])
        let open = try await ConversionService(engine: engine, store: store).convert("そしき")
        let shut = try await ConversionService(engine: engine, store: store, personal: .none).convert("そしき")
        #expect(open.candidates.contains { $0.key.surface == "ひみつ" } && !shut.candidates.contains { $0.key.surface == "ひみつ" })
        #expect(open.policyRevision == shut.policyRevision)
    }
    @Test func rulesAreNotSaved() async throws {
        let h = try SessionFixture(); h.client.secureInput = true; await h.convert()
        for (code, modifiers) in [(35, [.control, .option]), (126, [.control, .option]), (125, [.control, .option])] as [(UInt16, KeyModifiers)] {
            h.press(code, modifiers: modifiers); await h.session.waitForIdle()
        }
        h.press(CandidateShortcuts.defaults.block.code, modifiers: CandidateShortcuts.defaults.block.modifiers); await h.session.waitForIdle()
        #expect(await h.store.rules().isEmpty); #expect(h.presenter.message?.contains("保護") == true)
    }
    @Test func protectionWhileConvertingDropsTheAnswer() async throws {
        let engine = BarrierEngine(), h = try SessionFixture(engine: engine)
        h.type("soshiki"); h.press(49); await engine.waitForCall(1); h.client.secureInput = true
        try await engine.finish(1, with: sessionCandidates()); await h.session.waitForIdle()
        #expect(!h.presenter.visible && h.session.candidates.isEmpty && h.client.marked.last?.text == "そしき")
        #expect(await engine.calls.count == 1)
    }
    /// The earlier request was an ordinary one and cannot be marked any more; its
    /// answer is dropped, and what is asked next has the mark.
    @Test func whatIsAskedAfterTheChangeIsMarked() async throws {
        let engine = BarrierEngine(), h = try SessionFixture(engine: engine)
        h.type("soshiki"); h.press(49); await engine.waitForCall(1)
        h.client.secureInput = true; h.session.protectionChanged(); h.press(49)
        try await engine.finish(1, with: sessionCandidates(prefix: "ひみつ")); await engine.waitForCall(2)
        #expect(!surfaces(h).contains { $0.hasPrefix("ひみつ") } && h.session.candidates.isEmpty)
        try await engine.finish(2, with: sessionCandidates()); await h.session.waitForIdle()
        #expect(surfaces(h).first == "候補1")
        #expect(await engine.marks == [.ordinary, RequestPrivacy(isProtected: true, isPrivate: false)])
    }
    /// It was asked without a mark, so the engine may have kept it.
    @Test func whatWasAskedBeforeTheChangeIsForgotten() async throws {
        let engine = BarrierEngine(), h = try SessionFixture(engine: engine)
        h.type("soshiki"); h.press(49); await engine.waitForCall(1); #expect(await engine.forgotten.isEmpty)
        h.client.secureInput = true; h.session.protectionChanged(); h.session.protectionChanged()
        for _ in 0..<20 { await Task.yield() }
        // Not before that has its answer.
        #expect(await engine.forgotten.isEmpty)
        try await engine.finish(1, with: sessionCandidates()); await h.session.waitForIdle()
        #expect(await engine.forgotten == [[1, 1]])
        h.press(49); await engine.waitForCall(2); try await engine.finish(2, with: sessionCandidates()); await h.session.waitForIdle()
        #expect(await engine.forgotten.count == 1); #expect(await engine.marks.last?.isProtected == true)
        // Once for each change, and not for the change back.
        h.press(53); h.press(53); h.client.secureInput = false; h.press(53); await h.session.waitForIdle()
        #expect(await engine.forgotten.count == 1)
        h.client.secureInput = true; h.press(53); await h.session.waitForIdle(); #expect(await engine.forgotten.count == 2)
        // Also when the field is left before another key, and in the next one.
        h.client.secureInput = false; h.session.activate(h.client); h.client.secureInput = true; h.session.deactivate(); await h.session.waitForIdle()
        #expect(await engine.forgotten.count == 3)
        h.session.activate(h.client); h.press(53); await h.session.waitForIdle(); #expect(await engine.forgotten.count == 4)
    }
    @Test func typingInAnOrdinaryFieldForgetsNothing() async throws {
        let engine = BarrierEngine(), h = try SessionFixture(engine: engine)
        for _ in 0..<3 { h.type("soshiki"); h.press(53); h.press(53); h.session.deactivate(); h.session.activate(h.client) }
        await h.session.waitForIdle(); #expect(await engine.forgotten.isEmpty)
    }
    @Test func protectionWhileSuggestingOrPreviewingDropsTheAnswer() async throws {
        let engine = BarrierEngine()
        let h = try SessionFixture(engine: engine, automaticSuggestionsEnabled: { true }, liveConversionEnabled: { true })
        h.type("soshiki"); await engine.waitForCall(1); h.client.secureInput = true
        try await engine.finish(1, with: sessionCandidates()); await h.session.waitForIdle()
        #expect(!h.presenter.visible && h.session.candidates.isEmpty && h.client.marked.last?.text == "そしき")
    }
    @Test func protectionWithoutAKeyClosesTheCandidates() async throws {
        let h = try SessionFixture(); await h.convert(); #expect(h.presenter.visible && h.client.marked.last?.text == "候補1")
        h.session.protectionChanged(); #expect(h.presenter.visible)
        h.client.secureInput = true; h.session.protectionChanged()
        #expect(!h.presenter.visible && h.session.candidates.isEmpty && h.client.marked.last?.text == "そしき")
        h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["そしき"]); #expect(await h.store.confirmations.isEmpty)
    }
    @Test func protectionWhileConfirmingConfirmsNothing() async throws {
        let h = try SessionFixture(); await h.convert()
        let next = await h.store.reads + 1; await h.store.pauseSnapshot(next)
        h.press(36); await h.store.waitForRead(next); h.client.secureInput = true
        await h.store.resumeSnapshot(); await h.session.waitForIdle()
        #expect(h.client.inserted.isEmpty && h.client.marked.last?.text == "そしき" && !h.presenter.visible)
        #expect(await h.store.confirmations.isEmpty)
        h.press(36); #expect(h.client.inserted == ["そしき"])
    }
    @Test func protectionWhileConfirmingLiveTextConfirmsNothing() async throws {
        let h = try SessionFixture(liveConversionEnabled: { true }); h.type("soshiki"); await h.session.waitForIdle()
        #expect(h.client.marked.last?.text == "候補1")
        let next = await h.store.reads + 1; await h.store.pauseSnapshot(next)
        h.press(36); await h.store.waitForRead(next); h.client.secureInput = true
        await h.store.resumeSnapshot(); await h.session.waitForIdle()
        #expect(h.client.inserted.isEmpty && h.client.marked.last?.text == "そしき"); #expect(await h.store.confirmations.isEmpty)
    }
    /// What was typed there stays protected, even if only its first letter was.
    @Test(arguments: [1, 7]) func textTypedInAProtectedFieldIsNeverLearned(typed: Int) async throws {
        let h = try SessionFixture(automaticSuggestionsEnabled: { true }, liveConversionEnabled: { true }); await h.store.learn([try own("ひみつ")])
        h.client.secureInput = true; h.type(String("soshiki".prefix(typed))); h.client.secureInput = false
        h.type(String("soshiki".dropFirst(typed))); await h.session.waitForIdle()
        #expect(!h.presenter.visible && h.client.marked.last?.text == "そしき")
        h.press(49); await h.session.waitForIdle(); #expect(h.presenter.visible && !surfaces(h).contains("ひみつ"))
        h.press(36); await h.session.waitForIdle()
        #expect(await h.store.confirmations.allSatisfy(\.secure))
        // The next text is an ordinary one again.
        await h.convert(); #expect(surfaces(h).contains("ひみつ")); h.press(36); await h.session.waitForIdle()
        #expect(await h.store.confirmations.last?.secure == false)
    }
    @Test func theStoreKeepsNothingOfIt() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let store = try SQLiteStore(url: directory.appendingPathComponent("test.sqlite3"))
        let key = try CandidateKey(reading: "そしき", surface: "ひみつ")
        try await store.recordConfirmation(key, passedOver: [], application: "test.allowed", secure: true)
        #expect(await store.snapshot().statistics.isEmpty)
        for file in try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil) {
            #expect(try Data(contentsOf: file).range(of: Data("ひみつ".utf8)) == nil)
        }
    }
    @Test func theDocumentIsNotReadAnyMore() async throws {
        let client = AskedClient(), presenter = TestPresenter(), store = SessionStore()
        let session = InputSession(composer: RomanComposer(), engine: ScriptedEngine([try sessionCandidates()]), store: store, presenter: presenter,
                                   automaticSuggestionsEnabled: { false }, liveDelay: .milliseconds(1))
        session.activate(client); client.secureInput = true
        for letter in "soshiki" { _ = session.handle(InputKey(0, text: String(letter)), client: client) }
        for key in [InputKey(49), InputKey(36), InputKey(51, modifiers: .control), InputKey(15, modifiers: [.control, .shift])] {
            _ = session.handle(key, client: client); await session.waitForIdle()
        }
        #expect(client.questions == 0 && client.inserted == ["候補1"])
        // Confirmed in an ordinary field, right before a protected one came up.
        client.secureInput = false
        for letter in "soshiki" { _ = session.handle(InputKey(0, text: String(letter)), client: client) }
        _ = session.handle(InputKey(36), client: client); client.secureInput = true; await session.waitForIdle()
        #expect(client.questions == 0)
    }
    @Test func textDoesNotFollowIntoAnotherApplication() async throws {
        let h = try SessionFixture(); await h.convert()
        let other = TestClient(); other.applicationIdentifier = "test.other"
        _ = h.session.handle(InputKey(0, text: "a"), client: other); await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補1"] && other.inserted.isEmpty && other.marked.last?.text == "あ" && !h.presenter.visible)
        // The same application may answer through another object each time.
        let again = TestClient(); again.applicationIdentifier = "test.other"
        _ = h.session.handle(InputKey(0, text: "i"), client: again)
        #expect(again.marked.last?.text == "あい" && other.inserted.isEmpty)
    }
}

private actor OwnWords: PolicySnapshotReading {
    let value: PolicySnapshot
    init(_ value: PolicySnapshot) { self.value = value }
    func snapshot() -> PolicySnapshot { value }
}

/// Counts what is asked about the document.
@MainActor private final class AskedClient: SessionClient {
    var applicationIdentifier: String? = "test.asked"
    var secureInput = false
    var caret: CGRect?
    var questions = 0, inserted: [String] = []
    var selectedRange: NSRange? { questions += 1; return NSRange(location: 0, length: 1) }
    var markedRange: NSRange? { questions += 1; return nil }
    func text(in range: NSRange) -> String? { questions += 1; return "密" }
    func setMarkedText(_ text: String, cursorUTF16: Int) {}
    func insertText(_ text: String) { inserted.append(text) }
}
