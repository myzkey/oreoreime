import CoreGraphics
import Foundation
import Testing
import Domain
import Application
import Infrastructure
import ProcessEngine
@testable import Session

@Suite("本番入力セッション", .timeLimit(.minutes(1))) @MainActor struct InputSessionTests {
    /// A KeyboardInput value saved by the version with kana input changes nothing:
    /// the keys that gave の and ち there spell か in romaji.
    @Test func aStoredKanaInputSettingStillTypesRomaji() throws {
        let name = "oreoreime-kana-removed-\(UUID())", preferences = try #require(UserDefaults(suiteName: name))
        defer { preferences.removePersistentDomain(forName: name) }
        preferences.set("kana", forKey: "KeyboardInput")
        let h = try SessionFixture()
        h.press(40, text: "k"); h.press(0, text: "a")
        #expect(h.session.reading == "か")
        h.press(0, text: "A", modifiers: .shift)
        #expect(h.session.isTemporaryLatinInput)
    }
    @Test func updateActivityIncludesConversionAfterCompositionIsCancelled() async throws {
        let engine = BarrierEngine(), h = try SessionFixture(engine: engine)
        #expect(!h.session.hasPendingWork)
        h.type("soshiki"); #expect(h.session.hasPendingWork)
        h.press(49); await engine.waitForCall(1)
        h.press(53); h.press(53)
        #expect(h.session.hasPendingWork && h.session.reading.isEmpty)
        try await engine.finish(1, with: sessionCandidates()); await h.session.waitForIdle()
        #expect(!h.session.hasPendingWork)
    }
    @Test func candidateMenuChangesExactIdentityAndUndoNeverCommitsText() async throws {
        let h = try SessionFixture(); await h.convert()
        let target = h.session.candidates[3]; h.presenter.selected = 3
        h.presenter.onRule?(target.id, .block); await h.session.waitForIdle()
        #expect(await h.store.rules()[target.key]?.kind == .block)
        #expect(!h.session.candidates.contains(target) && h.presenter.undoAvailable)
        #expect(h.presenter.message == nil && h.client.inserted.isEmpty)
        h.presenter.onUndo?(); await h.session.waitForIdle()
        #expect(await h.store.rules().isEmpty)
        #expect(h.session.candidates.contains(target) && !h.presenter.undoAvailable && h.client.inserted.isEmpty)
    }
    @Test func blockingKeepsTheSelectionInItsPlace() async throws {
        let h = try SessionFixture(engine: ScriptedEngine([sessionCandidates(5)])); await h.convert()
        let block = h.presenter.shortcuts.block, undo = h.presenter.shortcuts.undo
        func shown() -> [String] { h.session.candidates.map(\.key.surface) }
        #expect(shown() == ["候補1", "候補2", "候補3", "候補4", "候補5", "soshiki"])
        h.press(125); #expect(h.session.selected == 1)
        h.press(block.code, modifiers: block.modifiers); await h.session.waitForIdle()
        #expect(shown() == ["候補1", "候補3", "候補4", "候補5", "soshiki"])
        #expect(h.session.selected == 1 && h.presenter.selected == 1 && h.presenter.pageStart == 0)
        // Again and again, down the list.
        h.press(block.code, modifiers: block.modifiers); await h.session.waitForIdle()
        #expect(shown() == ["候補1", "候補4", "候補5", "soshiki"] && h.session.selected == 1)
        h.press(block.code, modifiers: block.modifiers); await h.session.waitForIdle()
        #expect(shown() == ["候補1", "候補5", "soshiki"] && h.session.selected == 1)
        // Undo brings the one excluded last back; the selection stays on its candidate.
        #expect(h.press(undo.code, modifiers: undo.modifiers)); await h.session.waitForIdle()
        let rules = await h.store.rules(), restored = try testKey("候補4"), kept = try testKey("候補3")
        #expect(rules[restored] == nil && rules[kept]?.kind == .block)
        #expect(shown() == ["候補1", "候補4", "候補5", "soshiki"] && h.session.selected == 2)
        h.press(36); await h.session.waitForIdle(); #expect(h.client.inserted == ["候補5"])
    }
    @Test func blockingTheLastCandidateSelectsTheNewLast() async throws {
        let h = try SessionFixture(engine: ScriptedEngine([sessionCandidates(5)])); await h.convert()
        let last = h.session.candidates.count - 1
        for _ in 0..<last { h.press(125) }; #expect(h.session.selected == last)
        let block = h.presenter.shortcuts.block
        h.press(block.code, modifiers: block.modifiers); await h.session.waitForIdle()
        #expect(h.session.candidates.count == last && h.session.selected == last - 1 && h.presenter.selected == last - 1)
        let expected = h.session.candidates[last - 1].key.surface
        h.press(36); await h.session.waitForIdle(); #expect(h.client.inserted == [expected])
    }
    @Test func blockingOnALaterPageStaysOnThatPage() async throws {
        let h = try SessionFixture(); await h.convert()
        for _ in 0..<9 { h.press(125) }
        let next = h.session.candidates[10]; #expect(h.session.selected == 9 && h.presenter.pageStart == 8)
        let block = h.presenter.shortcuts.block
        h.press(block.code, modifiers: block.modifiers); await h.session.waitForIdle()
        #expect(h.session.selected == 9 && h.presenter.pageStart == 8 && h.session.candidates[9] == next)
    }
    @Test func otherRulesKeepTheirCandidateSelected() async throws {
        let h = try SessionFixture(engine: ScriptedEngine([sessionCandidates(5)])); await h.convert()
        let target = h.session.candidates[3]; h.presenter.selected = 3
        h.presenter.onRule?(target.id, .pin); await h.session.waitForIdle()
        #expect(h.session.candidates.first == target && h.session.selected == 0)
        let demoted = h.session.candidates[1]; h.presenter.selected = 1
        h.presenter.onRule?(demoted.id, .demote); await h.session.waitForIdle()
        #expect(h.session.candidates.firstIndex(of: demoted) == h.session.selected && h.session.selected > 1)
    }
    @Test func obsoleteCandidateMenuAndUndoCannotAffectNewerState() async throws {
        let h = try SessionFixture(engine: ScriptedEngine([sessionCandidates(), sessionCandidates(), sessionCandidates(reading: "まーじ")])); await h.convert()
        let old = h.session.candidates[0]; h.presenter.onRule?(old.id, .pin); await h.session.waitForIdle()
        let newer = try CandidateRule(key: testKey("後から設定した候補"), kind: .pin)
        try await h.store.setRule(newer)
        h.presenter.onUndo?(); await h.session.waitForIdle()
        #expect(await h.store.rules().count == 2 && !h.presenter.undoAvailable)
        h.session.deactivate(); h.session.activate(h.client); await h.convert("ma-ji")
        let before = await h.store.rules()
        h.presenter.onRule?(old.id, .block); await h.session.waitForIdle()
        #expect(await h.store.rules() == before)
    }
    @Test func onlyWordsAboveTheChoiceArePassedOver() async throws {
        let h = try SessionFixture(); await h.convert()
        let shown = h.session.candidates.map(\.key)
        h.press(125); h.press(125); h.press(36); await h.session.waitForIdle()
        #expect(await h.store.passedOver == [Array(shown.prefix(2))])
        await h.convert(); h.press(125); h.press(53); h.press(53); await h.session.waitForIdle()
        #expect(await h.store.passedOver.count == 1)
    }
    @Test func onlyConfirmingACandidateFinishesThePanel() async throws {
        let h = try SessionFixture(); await h.convert()
        h.press(53); #expect(h.presenter.finishes == 0 && !h.presenter.visible)
        h.press(53); await h.convert()
        h.press(36); await h.session.waitForIdle()
        #expect(h.presenter.finishes == 1 && !h.presenter.visible && h.client.inserted.count == 1)
    }
    @Test func confirmationWaitsForCandidateRuleWriteToFinish() async throws {
        let h = try SessionFixture(); await h.convert()
        let nextRead = await h.store.reads + 1
        await h.store.pauseSnapshot(nextRead)
        h.presenter.onRule?(h.session.candidates[0].id, .pin)
        await h.store.waitForRead(nextRead)
        h.press(36); h.presenter.click(0)
        #expect(h.client.inserted.isEmpty)
        await h.store.resumeSnapshot(); await h.session.waitForIdle()
        h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補1"])
    }
    @Test func idleAndInvalidEventsPassThrough() throws {
        let h = try SessionFixture()
        for code: UInt16 in [36, 76, 49, 53, 51, 123, 124, 125, 126] { #expect(!h.press(code)) }
        #expect(!h.session.handle(nil, client: h.client))
        #expect(!h.session.handle(InputKey(0, text: "a"), client: nil))
        #expect(!h.session.handle(InputKey(0, text: "a", isKeyDown: false), client: h.client))
        #expect(h.client.marked.isEmpty && h.client.inserted.isEmpty && h.session.reading.isEmpty)
    }
    @Test(arguments: [KeyModifiers.command, .control, .option, [.command, .shift], [.control, .option, .shift]])
    func modifierShortcutsPassThrough(modifiers: KeyModifiers) throws {
        let h = try SessionFixture(); h.type("so")
        #expect(!h.press(0, text: "a", modifiers: modifiers))
        #expect(h.session.reading == "そ" && h.client.inserted.isEmpty)
    }
    @Test(arguments: ["A", "a", "API"])
    func shiftedLettersContinueAsLatinUntilConfirmation(text: String) throws {
        let h = try SessionFixture()
        #expect(h.press(0, text: text, modifiers: .shift))
        #expect(h.session.reading == text && h.client.inserted.isEmpty)
        h.type("ka"); h.press(36)
        #expect(h.client.inserted == [text + "ka"] && h.session.mode == .hiragana)
        h.type("ka"); h.press(36)
        #expect(h.client.inserted == [text + "ka", "か"])
    }
    @Test(arguments: [("ka", "か"), ("nihon", "にほん")])
    func shiftedLetterCommitsKanaAndStartsLatinComposition(roman: String, expected: String) throws {
        let h = try SessionFixture(); h.type(roman)
        #expect(h.press(0, text: "A", modifiers: .shift))
        #expect(h.client.inserted == [expected] && h.session.reading == "A" && !h.presenter.visible)
        h.press(36); h.session.deactivate()
        #expect(h.client.inserted == [expected, "A"])
    }
    @Test func shiftedLetterInvalidatesPendingConversionWithoutReopeningCandidates() async throws {
        let engine = BarrierEngine(), h = try SessionFixture(engine: engine)
        h.type("soshiki"); h.press(49); await engine.waitForCall(1)
        #expect(h.press(0, text: "A", modifiers: .shift))
        #expect(h.client.inserted == ["そしき"] && h.session.reading == "A" && !h.presenter.visible)
        h.type("ka")
        try await engine.finish(1, with: sessionCandidates()); await h.session.waitForIdle()
        #expect(h.session.reading == "Aka" && !h.presenter.visible && !h.session.selecting)
        #expect(await h.store.confirmations.isEmpty)
    }
    @Test func shiftedQuestionMarkStillUsesFullwidthKanaPunctuation() throws {
        let h = try SessionFixture()
        #expect(h.press(44, text: "?", modifiers: .shift))
        #expect(h.session.reading == "？")
        h.press(36); #expect(h.client.inserted == ["？"])
    }
    @Test(arguments: ["", "\n", "\t", "\u{F700}", "\u{F8FF}", "a\n"])
    func controlCharactersAreNotInserted(text: String) throws {
        let h = try SessionFixture()
        #expect(!h.press(0, text: text)); #expect(h.session.reading.isEmpty)
    }
    @Test(arguments: [UInt16(36), UInt16(76)]) func literalCommitAndRepeatedCommit(code: UInt16) throws {
        let h = try SessionFixture(); h.type("nihon")
        #expect(h.client.marked.last?.text == "にほn")
        #expect(h.press(code)); #expect(!h.press(code))
        h.session.commitComposition(); h.session.deactivate()
        #expect(h.client.inserted == ["にほん"] && h.session.reading.isEmpty && !h.presenter.visible)
    }
    @Test func editingCancelsSelectionAndPreservesCursor() async throws {
        let h = try SessionFixture(); await h.convert("ma-ji")
        h.press(123); h.press(51); #expect(h.session.reading == "まじ" && h.session.cursorUTF16 == 1)
        h.type("-"); #expect(h.session.reading == "まーじ" && h.client.marked.last?.cursor == 2)
        #expect(!h.session.selecting && !h.presenter.visible)
        h.press(124); h.press(36); #expect(h.client.inserted == ["まーじ"])
    }
    @Test func escapeReturnsToReadingThenCancelsWithoutCommit() async throws {
        let h = try SessionFixture(); await h.convert()
        h.press(53); #expect(!h.presenter.visible && h.session.reading == "そしき" && h.client.marked.last?.text == "そしき")
        h.press(53); #expect(h.session.reading.isEmpty && h.client.marked.last?.text == "" && h.client.inserted.isEmpty)
    }
    @Test func kanaAndDirectModesPreserveLongMarkAndPendingN() throws {
        let h = try SessionFixture(); h.type("ma-ji"); h.press(98)
        #expect(h.client.marked.last?.text == "マージ")
        h.press(97); #expect(h.client.marked.last?.text == "まーじ")
        h.press(98); h.press(36); #expect(h.client.inserted == ["マージ"])
        h.press(104); h.type("nihon"); h.press(102)
        #expect(h.client.inserted == ["マージ", "にほん"])
        for text in ["-", ",", ".", "'"] {
            #expect(!h.press(0, text: text) && h.session.mode == .direct)
        }
        h.press(104); h.type("a"); h.press(36); #expect(h.client.inserted.last == "あ")
    }
    @Test func selectionCyclesInBothDirections() async throws {
        let h = try SessionFixture(); await h.convert()
        h.press(126); #expect(h.session.selected == 20)
        h.press(125); #expect(h.session.selected == 0)
        h.press(49, modifiers: .shift); #expect(h.session.selected == 20)
        h.press(49); #expect(h.session.selected == 0)
        h.press(125); h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補2"] && !h.presenter.visible)
    }
    @Test(arguments: [0, 7, 8, 15, 16, 19]) func numericSelectionUsesVisiblePageAndWaitsForReturn(index: Int) async throws {
        let h = try SessionFixture(); await h.convert()
        for _ in 0..<index { h.press(125) }
        h.press(18, text: String(index % 8 + 1)); await h.session.waitForIdle()
        // The typed letters are the eighth.
        #expect(h.client.inserted == [index == 7 ? "soshiki" : "候補\(index < 7 ? index + 1 : index)"])
    }
    @Test func pageButtonsBrowseWithoutChangingTheSelectedText() async throws {
        let h = try SessionFixture(); await h.convert()
        h.presenter.onPage?(-1); #expect(h.presenter.pageStart == 0)
        h.presenter.onPage?(1); #expect(h.session.selected == 0 && h.presenter.pageStart == 8)
        h.presenter.onPage?(1); #expect(h.session.selected == 0 && h.presenter.pageStart == 16)
        h.press(20, text: "6"); #expect(h.client.inserted.isEmpty && h.session.selected == 0)
        h.press(20, text: "3"); await h.session.waitForIdle(); #expect(h.client.inserted == ["候補18"])
    }
    @Test func clickAndReturnCannotDoubleCommit() async throws {
        let h = try SessionFixture(); await h.convert()
        h.presenter.click(10); h.press(36); h.presenter.click(10)
        await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補10"])
        #expect(await h.store.confirmations.count == 1)
        h.presenter.click(0); #expect(h.client.inserted.count == 1)
    }
    @Test func mismatchedPanelDoesNotCommitUnseenCandidate() async throws {
        let h = try SessionFixture(); await h.convert(); h.presenter.mismatch = true
        h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted.isEmpty && h.session.reading == "そしき")
        h.presenter.mismatch = false; h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補1"])
    }
    @Test func zeroCandidatesAndUnavailableStoreRetainLiteralEscape() async throws {
        for unavailable in [false, true] {
            let h = try SessionFixture(engine: ScriptedEngine(), storeAvailable: !unavailable)
            await h.convert("ma-ji"); #expect(h.session.candidates.isEmpty && h.presenter.visible)
            h.press(36); #expect(h.client.inserted == ["まーじ"])
        }
    }
    @Test func conversionErrorAndSnapshotErrorRetainLiteralEscape() async throws {
        let h = try SessionFixture(engine: ScriptedEngine(fail: true)); await h.convert()
        #expect(h.presenter.message?.contains("変換できません") == true)
        h.press(36); #expect(h.client.inserted == ["そしき"])
        let other = try SessionFixture(); await other.store.configure(failReads: true); await other.convert()
        #expect(other.session.candidates.isEmpty && other.presenter.message != nil)
        other.press(36); #expect(other.client.inserted == ["そしき"])
    }
    @Test func activationBoundaryCommitsOnlyOriginalClientAndProxyReplacementIsNotBoundary() throws {
        let h = try SessionFixture(); h.type("nihon")
        let replacement = TestClient()
        _ = h.session.handle(InputKey(0, text: "a"), client: replacement)
        #expect(h.client.inserted.isEmpty && replacement.inserted.isEmpty)
        let next = TestClient(); h.session.activate(next)
        #expect(replacement.inserted == ["にほな"] && next.inserted.isEmpty && h.session.reading.isEmpty)
        h.session.deactivate(); #expect(next.inserted.isEmpty)
    }
    @Test func deactivationIsIdempotentAndHidesPalette() async throws {
        let h = try SessionFixture(); await h.convert()
        h.session.hidePalettes(); #expect(!h.presenter.visible)
        h.session.deactivate(); h.session.deactivate(); h.session.commitComposition()
        #expect(h.client.inserted == ["候補1"] && !h.session.active && !h.presenter.visible)
    }
    @Test func caretAndMissingClientActivationAreHandled() async throws {
        let h = try SessionFixture(); h.session.activate(nil)
        h.session.deactivate(); h.session.commitComposition()
        #expect(h.client.inserted.isEmpty)
        h.session.activate(h.client); await h.convert()
        #expect(h.presenter.caret == h.client.caret)
        h.session.deactivate(); h.client.caret = nil; h.session.activate(h.client); await h.convert()
        #expect(h.presenter.caret == nil && h.presenter.visible)
        #expect(!h.press(0, text: "a", modifiers: .command))
        #expect(h.session.selecting && h.session.reading == "そしき")
    }
    @Test func enterDuringConversionCommitsLiteralAndLateResultCannotReopen() async throws {
        let engine = BarrierEngine(), h = try SessionFixture(engine: engine)
        h.type("nihon"); h.press(49); await engine.waitForCall(1)
        h.press(36); #expect(h.client.inserted == ["にほん"])
        try await engine.finish(1, with: sessionCandidates())
        await h.session.waitForIdle()
        #expect(h.session.reading.isEmpty && !h.presenter.visible && !h.session.selecting)
    }
    @Test func oversizedCompositionStillConfirmsEveryCharacter() async throws {
        let engine = EngineAdapter(executable: URL(fileURLWithPath: "/nonexistent/worker"))
        let h = try SessionFixture(engine: engine)
        await h.convert(String(repeating: "a", count: 257))
        #expect(h.session.candidates.isEmpty && h.presenter.message != nil)
        h.press(36); #expect(h.client.inserted == [String(repeating: "あ", count: 257)])
        await engine.shutdown()
    }
    @Test func confirmationReadFailureKeepsReadingAndRetrySucceeds() async throws {
        let h = try SessionFixture(); await h.convert(); await h.store.configure(failReads: true)
        h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted.isEmpty && h.session.reading == "そしき" && h.presenter.message?.contains("読み込めません") == true)
        await h.store.configure(); h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補1"])
    }
    @Test func ruleSnapshotAndFailureCannotChangeNextSession() async throws {
        for failure in [false, true] {
            let h = try SessionFixture(); await h.convert()
            if failure { await h.store.configure(failWrites: true) } else { await h.store.pauseSnapshot(3) }
            h.press(35, modifiers: [.control, .option])
            if !failure { await h.store.waitForRead(3) }
            h.session.deactivate(); h.session.activate(TestClient())
            if !failure { await h.store.resumeSnapshot() }
            await h.session.waitForIdle()
            #expect(h.session.message == nil && !h.presenter.visible && h.session.candidates.isEmpty)
        }
    }
    @Test func oldEngineSuccessOrFailureCannotReturnAfterEditingOrFocusChange() async throws {
        for fail in [false, true] {
            let engine = BarrierEngine(), h = try SessionFixture(engine: engine)
            h.type("soshiki"); h.press(49); await engine.waitForCall(1)
            h.session.deactivate(); let next = TestClient(); h.session.activate(next)
            _ = h.session.handle(InputKey(0, text: "a"), client: next)
            if fail { await engine.fail(1) } else { try await engine.finish(1, with: sessionCandidates()) }
            await h.session.waitForIdle()
            #expect(h.client.inserted == ["そしき"] && next.inserted.isEmpty)
            #expect(h.session.reading == "あ" && h.session.candidates.isEmpty && !h.presenter.visible && h.session.message == nil)
        }
    }
    @Test func pendingConversionsCoalesceToNewestReading() async throws {
        let engine = BarrierEngine(), h = try SessionFixture(engine: engine)
        h.type("soshiki"); h.press(49); await engine.waitForCall(1)
        h.type("ka"); h.press(49); h.type("na"); h.press(49)
        try await engine.finish(1, with: sessionCandidates())
        await engine.waitForCall(2)
        #expect(await engine.calls.map(\.reading) == ["そしき", "そしきかな"])
        #expect(h.session.candidates.isEmpty)
        try await engine.finish(2, with: sessionCandidates(reading: "そしきかな", prefix: "最新"))
        await h.session.waitForIdle(); #expect(h.session.candidates.first?.key.surface == "最新1")
    }
    @Test func policyChangeDuringConversionTriggersFreshRanking() async throws {
        let engine = BarrierEngine(), h = try SessionFixture(engine: engine)
        let pool = try sessionCandidates()
        h.type("soshiki"); h.press(49); await engine.waitForCall(1)
        try await h.store.setRule(CandidateRule(key: pool[0].key, kind: .block))
        await engine.finish(1, with: pool); await engine.waitForCall(2)
        await engine.finish(2, with: pool); await h.session.waitForIdle()
        #expect(!h.session.candidates.contains(pool[0]) && h.session.candidates.first == pool[1])
    }
    @Test func focusChangeDuringFinalSnapshotCannotPublishStaleResult() async throws {
        let h = try SessionFixture(); await h.store.pauseSnapshot(2)
        h.type("soshiki"); h.press(49); await h.store.waitForRead(2)
        h.session.deactivate(); let next = TestClient(); h.session.activate(next)
        await h.store.resumeSnapshot(); await h.session.waitForIdle()
        #expect(h.session.candidates.isEmpty && !h.presenter.visible && next.inserted.isEmpty)
    }
    @Test func confirmationWaitRejectsEditEscapeDeactivateAndChangedSelection() async throws {
        for action in ["edit", "escape", "deactivate", "selection"] {
            let h = try SessionFixture(); await h.convert(); await h.store.pauseSnapshot(3)
            h.press(36); await h.store.waitForRead(3)
            switch action {
            case "edit": h.type("a")
            case "escape": h.press(53)
            case "deactivate": h.session.deactivate()
            default: h.press(125)
            }
            await h.store.resumeSnapshot(); await h.session.waitForIdle()
            #expect(h.client.inserted == (action == "deactivate" ? ["候補1"] : []))
            #expect(await h.store.confirmations.isEmpty)
        }
    }
    @Test func newlyBlockedCandidateCannotBeConfirmed() async throws {
        let h = try SessionFixture(); await h.convert()
        let blocked = h.session.candidates[0]
        try await h.store.setRule(CandidateRule(key: blocked.key, kind: .block))
        h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted.isEmpty && !h.session.candidates.contains(blocked))
        h.press(36); await h.session.waitForIdle(); #expect(h.client.inserted == ["候補2"])
    }
    @Test(arguments: [UInt16(51), 35, 126, 125]) func ruleShortcutsApplyAndUndo(code: UInt16) async throws {
        let h = try SessionFixture(); await h.convert()
        let target = h.session.candidates[0].key
        h.press(code, modifiers: code == 51 ? .control : [.control, .option]); await h.session.waitForIdle()
        let expected: RuleKind = code == 51 ? .block : code == 35 ? .pin : code == 126 ? .boost : .demote
        #expect(await h.store.rules()[target]?.kind == expected)
        #expect(h.session.candidates.contains { $0.key == target } == (code != 51))
        h.press(6, modifiers: .control); await h.session.waitForIdle()
        #expect(await h.store.rules().isEmpty)
        #expect(h.session.candidates.contains { $0.key == target })
    }
    @Test func failedRuleWriteAndUnavailableUndoPreserveCandidates() async throws {
        let h = try SessionFixture(); await h.convert(); let before = h.session.candidates
        await h.store.configure(failWrites: true)
        h.press(51, modifiers: .control); await h.session.waitForIdle()
        #expect(h.session.candidates == before && h.presenter.message?.contains("保存できません") == true)
        await h.store.configure()
        h.press(6, modifiers: .control); await h.session.waitForIdle()
        #expect(h.session.candidates == before && h.presenter.message?.contains("取り消せる変更") == true)
    }
    @Test func staleUndoCompletionDoesNotReopenPaletteInNextSession() async throws {
        let h = try SessionFixture(); await h.convert()
        h.press(35, modifiers: [.control, .option]); await h.session.waitForIdle()
        h.press(6, modifiers: .control); h.session.deactivate(); h.session.activate(TestClient())
        await h.session.waitForIdle(); #expect(!h.presenter.visible && !h.session.selecting && h.session.candidates.isEmpty)
    }
    @Test func learningMetadataUsesOriginalClientAndLearningErrorDoesNotUndoCommit() async throws {
        let h = try SessionFixture(); h.client.applicationIdentifier = nil; h.client.secureInput = true
        await h.convert(); h.press(36); await h.session.waitForIdle()
        let confirmation = await h.store.confirmations
        #expect(confirmation.count == 1 && confirmation[0].app == nil && confirmation[0].secure)
        let other = try SessionFixture(); await other.store.configure(failLearning: true)
        await other.convert(); other.press(36); await other.session.waitForIdle()
        #expect(other.client.inserted == ["候補1"] && other.session.reading.isEmpty)
    }
}
