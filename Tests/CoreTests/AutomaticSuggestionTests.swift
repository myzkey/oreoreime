import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import Session

@MainActor private final class SuggestionPreference { var enabled = true }

@Suite("入力中のサジェスト", .timeLimit(.minutes(1))) @MainActor struct AutomaticSuggestionTests {
    private func fixture(_ engine: (any ConversionEngine)? = nil, enabled: @escaping @MainActor () -> Bool = { true }, live: Bool = false) throws -> SessionFixture {
        try SessionFixture(engine: engine, automaticSuggestionsEnabled: enabled, liveConversionEnabled: { live })
    }
    @Test func defaultSessionShowsCandidatesWithoutChangingKanaOrLearning() async throws {
        let client = TestClient(), panel = TestPresenter(), store = SessionStore()
        let session = InputSession(composer: RomanComposer(), engine: ScriptedEngine([try sessionCandidates()]), store: store, presenter: panel, liveDelay: .milliseconds(1))
        session.activate(client)
        _ = session.handle(InputKey(0, text: "soshiki"), client: client)
        await session.waitForIdle()
        #expect(session.suggesting && !session.selecting && panel.visible && panel.suggestionMode)
        #expect(panel.candidates.count == 21 && client.marked.last?.text == "そしき")
        #expect(client.inserted.isEmpty)
        #expect(await store.confirmations.isEmpty)
    }
    @Test func enterWhileSuggestionsVisibleConfirmsReadingWithoutLearning() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle(); h.press(36)
        #expect(h.client.inserted == ["そしき"] && !h.presenter.visible)
        #expect(await h.store.confirmations.isEmpty)
    }
    @Test(arguments: [UInt16(49), 125, 126]) func explicitSelectionStartsAtFirstCandidate(key: UInt16) async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle()
        h.press(key); #expect(h.session.selecting && !h.presenter.suggestionMode && h.session.selected == 0)
        h.press(49); #expect(h.session.selected == 1)
        h.press(36); await h.session.waitForIdle(); #expect(h.client.inserted == ["候補2"])
    }
    @Test func numbersRemainInputUntilSelectionStarts() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle(); h.type("3")
        #expect(h.session.reading == "そしき3" && h.client.inserted.isEmpty && h.session.suggesting)
        h.press(53); await h.session.waitForIdle()
        #expect(h.session.reading == "そしき3" && !h.presenter.visible)
    }
    @Test func clickSelectsThenReturnConfirmsExactlyTheChosenSuggestion() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle(); h.presenter.click(4)
        #expect(h.client.inserted.isEmpty && h.client.marked.last?.text == "候補5")
        h.press(36)
        await h.session.waitForIdle(); #expect(h.client.inserted == ["候補5"] && !h.presenter.visible)
        #expect((await h.store.confirmations).count == 1)
    }
    @Test func pageAndContextMenuPromoteSuggestionsToSelection() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle()
        h.presenter.onPage?(1); #expect(h.session.selecting && h.session.selected == 0 && h.presenter.pageStart == 8 && !h.presenter.suggestionMode)
        h.press(36); await h.session.waitForIdle(); #expect(h.client.inserted == ["候補1"])
        let rules = try fixture(); rules.type("soshiki"); await rules.session.waitForIdle()
        let target = rules.presenter.candidates[0]; rules.presenter.onRule?(target.id, .block)
        await rules.session.waitForIdle()
        #expect(await rules.store.rules()[target.key]?.kind == .block)
        #expect(!rules.presenter.candidates.contains(target) && rules.client.inserted.isEmpty)
    }
    @Test func escapeDismissesAndNextEditShowsSuggestionsAgain() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle(); h.press(53)
        #expect(h.session.reading == "そしき" && !h.presenter.visible)
        h.type("k"); #expect(h.presenter.visible && h.presenter.candidates.isEmpty && h.presenter.reading == "そしきk")
        h.press(53); h.press(53); await h.session.waitForIdle()
        #expect(h.session.reading.isEmpty && !h.presenter.visible)
    }
    @Test func incompleteSyllablesNeverExposePrefixOnlyCandidates() async throws {
        let engine = ScriptedEngine([try sessionCandidates()]), h = try fixture(engine)
        h.type("k"); await h.session.waitForIdle()
        #expect(h.presenter.visible && h.presenter.candidates.isEmpty)
        #expect(await engine.calls.isEmpty)
        h.press(53); h.press(53); h.type("soshiki"); await h.session.waitForIdle()
        h.type("k"); await h.session.waitForIdle()
        #expect(h.presenter.candidates.isEmpty && h.presenter.reading == "そしきk")
        h.presenter.click(0); #expect(h.client.inserted.isEmpty); h.press(36); #expect(h.client.inserted == ["そしきk"])
    }
    @Test func staleResultsCannotReplaceNewerSuggestions() async throws {
        let engine = BarrierEngine(), h = try fixture(engine)
        h.type("soshiki"); await engine.waitForCall(1); h.type("ka")
        try await engine.finish(1, with: sessionCandidates()); await engine.waitForCall(2)
        #expect(h.presenter.candidates.isEmpty && h.presenter.reading == "そしきか")
        try await engine.finish(2, with: sessionCandidates(reading: "そしきか", prefix: "新候補"))
        await h.session.waitForIdle(); #expect(h.presenter.candidates.first?.key.surface == "新候補1")
        #expect(h.client.marked.last?.text == "そしきか")
    }
    @Test func spaceDuringDebounceUsesManualRequestAndNumberSelectionWorks() async throws {
        let h = try fixture(); h.type("soshiki"); h.press(49); await h.session.waitForIdle()
        #expect(h.session.selecting && !h.presenter.suggestionMode)
        h.type("2"); await h.session.waitForIdle(); #expect(h.client.inserted == ["候補2"])
    }
    @Test func focusChangeAndPaletteDismissRejectLateResults() async throws {
        let engine = BarrierEngine(), h = try fixture(engine)
        h.type("soshiki"); await engine.waitForCall(1); h.session.hidePalettes()
        try await engine.finish(1, with: sessionCandidates()); await h.session.waitForIdle()
        #expect(!h.presenter.visible && h.client.marked.last?.text == "そしき")
        h.type("a"); await engine.waitForCall(2); h.session.deactivate()
        try await engine.finish(2, with: sessionCandidates(reading: "そしきあ")); await h.session.waitForIdle()
        #expect(!h.presenter.visible && h.client.inserted == ["そしきあ"])
    }
    @Test func disabledAndSecureInputDoNotShowSuggestions() async throws {
        let h = try fixture(enabled: { false }); h.type("soshiki"); await h.session.waitForIdle()
        #expect(!h.presenter.visible && h.client.marked.last?.text == "そしき")
        let secure = try fixture(); secure.client.secureInput = true; secure.type("soshiki"); await secure.session.waitForIdle()
        #expect(!secure.presenter.visible && secure.client.marked.last?.text == "そしき")
    }
    @Test func optionChangesDuringDebounceAndConversionDismissPanel() async throws {
        let pref = SuggestionPreference(), h = try fixture(enabled: { pref.enabled })
        h.type("soshiki"); pref.enabled = false; await h.session.waitForIdle(); #expect(!h.presenter.visible)
        pref.enabled = true
        let engine = BarrierEngine(), pending = try fixture(engine, enabled: { pref.enabled })
        pending.type("soshiki"); await engine.waitForCall(1); pref.enabled = false
        try await engine.finish(1, with: sessionCandidates()); await pending.session.waitForIdle()
        #expect(!pending.presenter.visible && pending.client.marked.last?.text == "そしき")
    }
    @Test func emptyAndFailedConversionStillAllowReadingConfirmation() async throws {
        for engine in [ScriptedEngine(), ScriptedEngine(fail: true)] {
            let h = try fixture(engine); h.type("soshiki"); await h.session.waitForIdle()
            #expect(h.presenter.visible && h.presenter.candidates.isEmpty)
            h.press(36); #expect(h.client.inserted == ["そしき"])
        }
    }
    @Test func liveConversionCanBeEnabledIndependentlyWithSuggestions() async throws {
        let h = try fixture(live: true); h.type("soshiki"); await h.session.waitForIdle()
        #expect(h.presenter.visible && h.presenter.suggestionMode && h.client.marked.last?.text == "候補1")
        h.press(36); await h.session.waitForIdle(); #expect(h.client.inserted == ["候補1"])
    }
    @Test func blockedSuggestionIsFilteredAndClickRevalidatesPolicy() async throws {
        let h = try fixture(); let blocked = try sessionCandidates()[0]
        try await h.store.setRule(CandidateRule(key: blocked.key, kind: .block))
        h.type("soshiki"); await h.session.waitForIdle(); #expect(!h.presenter.candidates.contains(blocked))
        let next = h.presenter.candidates[0]; try await h.store.setRule(CandidateRule(key: next.key, kind: .block))
        h.presenter.click(0); h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted.isEmpty && !h.presenter.candidates.contains(next))
    }
    @Test func deletionAndCaretEditingRefreshOnlyTheCurrentReading() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle()
        h.press(123); #expect(!h.presenter.visible && h.client.marked.last?.cursor == 2)
        h.press(124); await h.session.waitForIdle(); #expect(h.presenter.visible && h.session.suggesting)
        h.press(51); #expect(h.presenter.reading == "そし")
        h.press(53); await h.session.waitForIdle()
        h.press(53); #expect(h.session.reading.isEmpty && !h.presenter.visible)
    }
    @Test func directExclusionFromPassiveSuggestionPersistsAndCanBeUndoneWithoutCommitting() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle()
        let target = h.presenter.candidates[3]
        h.presenter.selected = 3 // The actual row button selects its identity before emitting onRule.
        h.presenter.onRule?(target.id, .block); await h.session.waitForIdle()
        #expect(await h.store.rules()[target.key]?.kind == .block)
        #expect(!h.presenter.candidates.contains(target) && h.presenter.undoAvailable)
        #expect(h.client.inserted.isEmpty && h.presenter.message == nil)
        #expect(await h.store.confirmations.isEmpty)
        h.press(53); h.press(53); h.type("soshiki"); await h.session.waitForIdle()
        #expect(!h.presenter.candidates.contains(target))
        h.presenter.onUndo?(); await h.session.waitForIdle()
        #expect(await h.store.rules().isEmpty)
        #expect(h.presenter.candidates.contains(target) && !h.presenter.undoAvailable)
        #expect(h.client.inserted.isEmpty)
    }
    @Test func failedDirectExclusionLeavesTheSuggestionAvailableAndDoesNotLearn() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle()
        let target = h.presenter.candidates[2]; await h.store.configure(failWrites: true)
        h.presenter.selected = 2; h.presenter.onRule?(target.id, .block); await h.session.waitForIdle()
        #expect(await h.store.rules().isEmpty)
        #expect(h.presenter.candidates.contains(target) && !h.presenter.undoAvailable)
        #expect(h.client.inserted.isEmpty && h.presenter.message?.contains("保存できません") == true)
        #expect(await h.store.confirmations.isEmpty)
    }

    @Test func keyboardOnlyExclusionAndUndoWorkAcrossCompositions() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle()
        h.press(125); h.press(125)
        let target = h.session.candidates[1]
        h.press(51, modifiers: .control); await h.session.waitForIdle()
        #expect(await h.store.rules()[target.key]?.kind == .block)
        #expect(h.client.inserted.isEmpty && !h.presenter.candidates.contains(target))
        h.press(53); h.press(53); h.type("soshiki"); await h.session.waitForIdle()
        #expect(h.session.suggesting && !h.presenter.candidates.contains(target))
        h.press(6, modifiers: .control); await h.session.waitForIdle()
        #expect(await h.store.rules().isEmpty)
        #expect(h.presenter.candidates.contains(target) && h.client.inserted.isEmpty)
        #expect(h.session.suggesting && h.client.marked.last?.text == "そしき")
        #expect(await h.store.confirmations.isEmpty)
    }
    @Test func exclusionShortcutRequiresAnExplicitlySelectedSuggestion() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle()
        #expect(h.press(51, modifiers: .control))
        await h.session.waitForIdle()
        #expect(await h.store.rules().isEmpty)
        #expect(h.session.suggesting && h.presenter.message?.contains("↓で候補を選び") == true)
        #expect(h.client.inserted.isEmpty)
    }
    @Test func keyboardUndoCannotUndoNewerChangesFromSettings() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle(); h.press(125)
        h.press(51, modifiers: .control); await h.session.waitForIdle()
        let newer = try CandidateRule(key: testKey("後から保存した設定"), kind: .pin)
        try await h.store.setRule(newer)
        let before = await h.store.rules()
        h.press(6, modifiers: .control); await h.session.waitForIdle()
        #expect(await h.store.rules() == before)
        #expect(!h.presenter.undoAvailable && h.client.inserted.isEmpty)
    }
    @Test func exclusionShortcutRejectsAnUnsynchronizedSelection() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle(); h.press(125)
        h.presenter.mismatch = true
        h.press(51, modifiers: .control); await h.session.waitForIdle()
        #expect(await h.store.rules().isEmpty)
        #expect(h.client.inserted.isEmpty)
    }

    @Test func ruleShortcutsPassThroughWhenNoCandidateUIIsActive() throws {
        let h = try SessionFixture(); h.type("ka")
        #expect(!h.press(51, modifiers: .control))
        #expect(!h.press(6, modifiers: .control))
        #expect(!h.press(6, modifiers: .command))
        #expect(h.session.reading == "か" && h.client.inserted.isEmpty)
    }
    @Test func commandUndoPassesThroughWithDefaultShortcutSettings() async throws {
        let h = try fixture(); h.type("soshiki"); await h.session.waitForIdle(); h.press(125)
        #expect(!h.press(6, modifiers: .command))
        #expect(await h.store.rules().isEmpty)
        #expect(h.client.inserted.isEmpty && h.session.selecting)
    }

    @Test(arguments: [UInt16(49), 125]) func whatIsOnlyForAskingComesBackWhenAsked(key: UInt16) async throws {
        let h = try fixture(); let all = try sessionCandidates()
        await h.store.hideWhileTyping([all[0].key, all[2].key])
        h.type("soshiki"); await h.session.waitForIdle()
        #expect(h.session.suggesting && !h.presenter.candidates.contains { $0.key == all[0].key || $0.key == all[2].key })
        #expect(h.presenter.candidates.first?.key == all[1].key)
        h.press(key)
        // All of them, and the one that was first stays chosen.
        #expect(h.session.selecting && h.presenter.candidates.prefix(3).map(\.key) == all.prefix(3).map(\.key))
        #expect(h.session.selected == 1)
        h.press(36); await h.session.waitForIdle(); #expect(h.client.inserted == ["候補2"])
    }
    @Test func aClickChoosesWhatWasShownThoughTheListGrows() async throws {
        let h = try fixture(); let all = try sessionCandidates()
        await h.store.hideWhileTyping([all[0].key])
        h.type("soshiki"); await h.session.waitForIdle()
        #expect(h.presenter.candidates[1].key == all[2].key)
        h.presenter.click(1)
        #expect(h.session.selecting && h.presenter.candidates[h.session.selected].key == all[2].key)
    }
    @Test func explicitConversionKeepsWhatIsOnlyHiddenWhileTyping() async throws {
        let h = try fixture(); let all = try sessionCandidates()
        await h.store.hideWhileTyping([all[0].key])
        h.type("soshiki"); h.press(49); await h.session.waitForIdle()
        #expect(h.session.selecting && h.presenter.candidates.first?.key == all[0].key)
    }
    @Test func whatTheUserKeptIsOfferedWhileTyping() async throws {
        let h = try fixture(); let all = try sessionCandidates()
        await h.store.hideWhileTyping([all[0].key, all[1].key])
        try await h.store.setRule(CandidateRule(key: all[0].key, kind: .pin))
        await h.store.learn([CandidateStatistics(key: all[1].key, positiveCount: 1)])
        h.type("soshiki"); await h.session.waitForIdle()
        #expect(h.presenter.candidates.prefix(2).map(\.key) == all.prefix(2).map(\.key))
    }
    @Test func theOnlyCandidateHiddenLeavesTheReadingAndComesBackWhenAsked() async throws {
        let one = try sessionCandidates(1)
        let h = try fixture(ScriptedEngine([one]))
        await h.store.hideWhileTyping([one[0].key])
        h.type("soshiki"); await h.session.waitForIdle()
        #expect(!h.presenter.candidates.contains { $0.key == one[0].key })
        h.press(49); await h.session.waitForIdle()
        #expect(h.session.selecting && h.presenter.candidates.first?.key == one[0].key)
    }
}
