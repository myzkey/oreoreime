import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import Session

@MainActor private final class LiveTestPreference { var enabled = true }

@Suite("ライブ変換", .timeLimit(.minutes(1))) @MainActor struct LiveConversionTests {
    private func fixture(_ engine: (any ConversionEngine)? = nil, enabled: @escaping @MainActor () -> Bool = { true }) throws -> SessionFixture {
        try SessionFixture(engine: engine, liveConversionEnabled: enabled)
    }
    @Test func previewsWithoutOpeningPanelOrLearningAndReturnConfirms() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle()
        #expect(h.client.marked.last?.text == "候補1" && h.client.marked.last?.cursor == 3)
        #expect(h.session.reading == "そしき" && !h.presenter.visible && !h.session.selecting)
        #expect(h.client.inserted.isEmpty)
        #expect((await h.store.confirmations).isEmpty)
        h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補1"])
        #expect((await h.store.confirmations).count == 1)
        h.press(36); #expect(h.client.inserted.count == 1)
    }
    @Test func disabledKeepsTraditionalKanaUntilSpace() async throws {
        let engine = ScriptedEngine([try sessionCandidates()]), h = try fixture(engine, enabled: { false })
        h.type("soshiki"); await h.session.waitForIdle()
        #expect(h.client.marked.last?.text == "そしき")
        #expect((await engine.calls).isEmpty)
        h.press(49); await h.session.waitForIdle()
        #expect(h.presenter.visible && h.client.marked.last?.text == "候補1")
    }
    @Test func firstSpaceOpensFirstCandidateThenCyclesAndConfirms() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle()
        h.press(49); await h.session.waitForIdle()
        #expect(h.presenter.visible && h.session.selected == 0 && h.client.marked.last?.text == "候補1")
        h.press(49); #expect(h.client.marked.last?.text == "候補2")
        h.press(126); #expect(h.client.marked.last?.text == "候補1")
        h.press(0, text: "3"); #expect(h.client.inserted.isEmpty); h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補3"])
    }
    @Test func escapeRestoresReadingAndSuppressesUntilNextComposition() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle()
        h.press(53); #expect(h.client.marked.last?.text == "そしき")
        h.type("a"); await h.session.waitForIdle()
        #expect(h.client.marked.last?.text == "そしきあ" && !h.presenter.visible)
        h.press(53); #expect(h.session.reading.isEmpty && h.client.marked.last?.text == "")
        h.type("soshiki"); await h.session.waitForIdle(); #expect(h.client.marked.last?.text == "候補1")
    }
    @Test func cancelsDebounceAndCoalescesRapidInput() async throws {
        let engine = ScriptedEngine([try sessionCandidates()]), h = try fixture(engine)
        h.type("soshiki"); await h.session.waitForIdle()
        #expect((await engine.calls).count == 1)
        #expect((await engine.calls).first?.reading == "そしき")
        let h2 = try fixture(); h2.type("soshiki"); h2.press(53); await h2.session.waitForIdle()
        #expect(h2.client.marked.last?.text == "そしき" && !h2.presenter.visible)
    }
    @Test func staleResultCannotReplaceNewReadingAndOnlyLatestIsQueued() async throws {
        let engine = BarrierEngine(), h = try fixture(engine)
        h.type("soshiki"); await engine.waitForCall(1)
        h.type("ka"); h.type("na")
        try await engine.finish(1, with: sessionCandidates())
        await engine.waitForCall(2)
        #expect((await engine.calls).count == 2)
        #expect((await engine.calls)[1].reading == "そしきかな")
        #expect(h.client.marked.last?.text == "そしきかな")
        try await engine.finish(2, with: sessionCandidates(reading: "そしきかな", prefix: "新候補"))
        await h.session.waitForIdle(); #expect(h.client.marked.last?.text == "新候補1")
    }
    @Test(arguments: [36, 53, 102]) func earlyCommitCancelAndModeChangeRejectLateResults(code: Int) async throws {
        let engine = BarrierEngine(), h = try fixture(engine)
        h.type("soshiki"); await engine.waitForCall(1); h.press(UInt16(code))
        let before = h.client.marked.count
        try await engine.finish(1, with: sessionCandidates()); await h.session.waitForIdle()
        #expect(h.client.marked.count == before && !h.presenter.visible)
        if code != 53 { #expect(h.client.inserted == ["そしき"]) }
    }
    @Test func focusChangeCommitsVisiblePreviewWithoutLearning() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle(); h.session.deactivate()
        #expect(h.client.inserted == ["候補1"])
        #expect((await h.store.confirmations).isEmpty)
        h.session.activate(h.client); #expect(h.session.reading.isEmpty)
    }
    @Test func focusChangeWhilePendingCannotWriteToOldOrNewClient() async throws {
        let engine = BarrierEngine(), h = try fixture(engine)
        h.type("soshiki"); await engine.waitForCall(1)
        let other = TestClient(); h.session.deactivate(); h.session.activate(other)
        try await engine.finish(1, with: sessionCandidates()); await h.session.waitForIdle()
        #expect(h.client.inserted == ["そしき"] && other.marked.isEmpty && other.inserted.isEmpty)
    }
    @Test func pendingConsonantKeepsPreviewAndRemainsEditable() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle()
        h.type("k"); #expect(h.client.marked.last?.text == "候補1k" && h.session.reading == "そしきk")
        h.press(51); await h.session.waitForIdle(); #expect(h.session.reading == "そしき")
        #expect(h.client.marked.last?.text == "候補1")
    }
    @Test func trailingNCanPreviewWithoutDestroyingNextSyllable() async throws {
        let engine = ScriptedEngine([try sessionCandidates(reading: "にほん", prefix: "日本")]), h = try fixture(engine)
        h.type("nihon"); await h.session.waitForIdle()
        #expect((await engine.calls).first?.reading == "にほん")
        #expect(h.client.marked.last?.text == "日本1")
        h.type("i"); #expect(h.session.reading == "にほに" && h.client.marked.last?.text == "にほに")
        h.press(53); await h.session.waitForIdle()
    }
    @Test(arguments: [123, 97, 98]) func editingAndKanaKeysRestoreOriginalReading(code: Int) async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle(); h.press(UInt16(code))
        #expect(h.client.marked.last?.text == (code == 98 ? "ソシキ" : "そしき"))
        #expect(h.client.marked.last?.cursor == (code == 123 ? 2 : 3))
    }
    @Test func incompleteRomanOrSecureInputDoesNotRequestConversion() async throws {
        let engine = ScriptedEngine(), h = try fixture(engine)
        h.type("k"); await h.session.waitForIdle(); #expect((await engine.calls).isEmpty)
        h.press(53); h.client.secureInput = true; h.type("soshiki"); await h.session.waitForIdle()
        #expect((await engine.calls).isEmpty)
        #expect(h.client.marked.last?.text == "そしき")
    }
    @Test func policyBlockAppliedBeforePreviewAndRecheckedAtReturn() async throws {
        let h = try fixture(); let target = try sessionCandidates()[0]
        try await h.store.setRule(CandidateRule(key: target.key, kind: .block))
        h.type("soshiki"); await h.session.waitForIdle(); #expect(h.client.marked.last?.text == "候補2")
        let next = try sessionCandidates()[1]; try await h.store.setRule(CandidateRule(key: next.key, kind: .block))
        h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted.isEmpty && h.client.marked.last?.text == "候補3")
    }
    @Test func engineFailureAndMissingStoreLeaveKanaAndReturnUsable() async throws {
        let h = try fixture(ScriptedEngine(fail: true)); h.type("soshiki"); await h.session.waitForIdle()
        #expect(h.client.marked.last?.text == "そしき" && !h.presenter.visible)
        h.press(36); #expect(h.client.inserted == ["そしき"])
        let missing = try SessionFixture(storeAvailable: false, liveConversionEnabled: { true })
        missing.type("soshiki"); await missing.session.waitForIdle(); missing.press(36)
        #expect(missing.client.inserted == ["そしき"])
    }
    @Test func disablingDuringDebounceAndInFlightDiscardsResult() async throws {
        let preference = LiveTestPreference()
        let h = try fixture(enabled: { preference.enabled }); h.type("soshiki"); preference.enabled = false
        await h.session.waitForIdle(); #expect(h.client.marked.last?.text == "そしき")
        preference.enabled = true
        let engine = BarrierEngine(), pending = try fixture(engine, enabled: { preference.enabled })
        pending.type("soshiki"); await engine.waitForCall(1); preference.enabled = false
        try await engine.finish(1, with: sessionCandidates()); await pending.session.waitForIdle()
        #expect(pending.client.marked.last?.text == "そしき")
    }
    @Test func policyReadSuspensionCannotConfirmTwiceOrAfterEditing() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle()
        let read = await h.store.reads + 1; await h.store.pauseSnapshot(read)
        h.press(36); h.press(36); await h.store.waitForRead(read)
        h.type("a"); await h.store.resumeSnapshot(); await h.session.waitForIdle()
        #expect(h.client.inserted.isEmpty && h.session.reading == "そしきあ")
    }
    @Test func shiftedAlphabetCommitsPreviewAndStartsLatinComposition() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle()
        #expect(h.press(0, text: "A", modifiers: .shift))
        #expect(h.client.inserted == ["候補1"] && h.session.reading == "A")
    }
    @Test func utf16CursorTracksConvertedSurfaceAndKanaRestoration() async throws {
        let engine = ScriptedEngine([try sessionCandidates(reading: "よしのや", prefix: "𠮷野家")]), h = try fixture(engine)
        h.type("yoshinoya"); await h.session.waitForIdle()
        #expect(h.client.marked.last?.text == "𠮷野家1" && h.client.marked.last?.cursor == 5)
        h.press(97); #expect(h.client.marked.last?.text == "よしのや" && h.client.marked.last?.cursor == 4)
    }
    @Test func emptyCandidatesRemainKanaWithoutOpeningAnErrorPanel() async throws {
        let h = try fixture(ScriptedEngine()); h.type("soshiki"); await h.session.waitForIdle()
        #expect(h.client.marked.last?.text == "そしき" && !h.presenter.visible)
        h.press(36); #expect(h.client.inserted == ["そしき"])
    }
    @Test func policyValidationSuspensionCannotResurrectCancelledPreview() async throws {
        let h = try fixture(); await h.store.pauseSnapshot(2)
        h.type("soshiki"); await h.store.waitForRead(2); h.press(53)
        await h.store.resumeSnapshot(); await h.session.waitForIdle()
        #expect(h.client.marked.last?.text == "そしき" && !h.presenter.visible)
    }
    @Test func deletingAllAfterEscapeResetsSuppressionForNextInput() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle(); h.press(53)
        for _ in 0..<3 { h.press(51) }
        h.type("soshiki"); await h.session.waitForIdle(); #expect(h.client.marked.last?.text == "候補1")
    }

    @Test func explicitConversionAfterEscapeStillPreviewsChosenCandidate() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle(); h.press(53)
        h.press(49); await h.session.waitForIdle()
        #expect(h.client.marked.last?.text == "候補1" && h.presenter.visible)
        h.press(49); h.press(36); await h.session.waitForIdle(); #expect(h.client.inserted == ["候補2"])
    }
    @Test func digitsDuringPreviewRemainInputAndDoNotSelectCandidates() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle(); h.type("3")
        #expect(h.session.reading == "そしき3" && h.client.inserted.isEmpty && !h.presenter.visible)
        h.press(53); await h.session.waitForIdle()
    }

}
