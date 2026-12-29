import Foundation
import Testing
import Domain
import Infrastructure
@testable import Session

@Suite("Apple基準の候補操作", .timeLimit(.minutes(1))) @MainActor struct AppleInteractionTests {
    @Test(arguments: [UInt16(49), 48, 125, 126])
    func selectionPreviewsTheCandidateEvenWithLiveConversionOff(key: UInt16) async throws {
        let h = try SessionFixture(automaticSuggestionsEnabled: { true })
        h.type("soshiki"); await h.session.waitForIdle()
        #expect(h.client.marked.last?.text == "そしき")
        h.press(key)
        #expect(h.client.marked.last?.text == "候補1" && h.client.inserted.isEmpty)
        h.press(53); #expect(h.client.marked.last?.text == "そしき")
        h.press(53); #expect(h.client.marked.last?.text == "" && h.client.inserted.isEmpty)
    }
    @Test func controlNavigationMatchesArrowNavigation() async throws {
        let h = try SessionFixture(); await h.convert()
        h.press(45, modifiers: .control)
        #expect(h.session.selected == 1 && h.client.marked.last?.text == "候補2")
        h.press(35, modifiers: .control)
        #expect(h.session.selected == 0 && h.client.marked.last?.text == "候補1")
        h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補1"])
    }
    @Test(arguments: [(UInt16(125), KeyModifiers.shift, 1), (126, .shift, -1), (9, .control, 1), (15, .control, -1), (121, KeyModifiers(), 1), (116, KeyModifiers(), -1)])
    func pagingDoesNotChangeTheBodySelection(code: UInt16, modifiers: KeyModifiers, delta: Int) async throws {
        let h = try SessionFixture(); await h.convert()
        h.press(code, modifiers: modifiers)
        #expect(h.presenter.pageMoves == [delta] && h.session.selected == 0)
        #expect(h.client.marked.last?.text == "候補1" && h.client.inserted.isEmpty)
        h.press(36); await h.session.waitForIdle(); #expect(h.client.inserted == ["候補1"])
    }
    @Test func tabWalksThroughCandidates() async throws {
        let h = try SessionFixture(); await h.convert()
        h.press(48); h.press(48); #expect(h.session.selected == 2 && h.client.inserted.isEmpty)
        h.press(48, modifiers: .shift); #expect(h.session.selected == 1 && h.client.marked.last?.text == "候補2")
        h.press(48, modifiers: .shift); h.press(48, modifiers: .shift); #expect(h.session.selected == 20)
    }
    @Test func tabEntersSuggestionsAndThenMovesOn() async throws {
        let h = try SessionFixture(automaticSuggestionsEnabled: { true }); h.type("soshiki"); await h.session.waitForIdle()
        #expect(h.session.suggesting); h.press(48); #expect(h.session.selecting && h.session.selected == 0)
        h.press(48); h.press(36); await h.session.waitForIdle(); #expect(h.client.inserted == ["候補2"])
    }
    @Test func clickPreviewsAndOnlyReturnRecordsConfirmation() async throws {
        let h = try SessionFixture(); await h.convert()
        h.presenter.click(6); await h.session.waitForIdle()
        #expect(await h.store.confirmations.isEmpty)
        #expect(h.client.inserted.isEmpty && h.client.marked.last?.text == "候補7")
        h.press(36); await h.session.waitForIdle()
        let records = await h.store.confirmations
        #expect(h.client.inserted == ["候補7"] && records.count == 1)
    }
    @Test func numberConfirmsTheVisibleCandidateAndKeepsFollowingKeys() async throws {
        let h = try SessionFixture(); await h.convert()
        h.type("3ka"); await h.session.waitForIdle()
        let records = await h.store.confirmations
        #expect(h.client.inserted == ["候補3"] && records.map(\.key.surface) == ["候補3"])
        #expect(h.session.reading == "か" && !h.session.selecting)
    }
    @Test func numberOnACandidateBlockedMeanwhileKeepsTheSelectionOpen() async throws {
        let h = try SessionFixture(); await h.convert(); let target = h.session.candidates[2]
        try await h.store.setRule(CandidateRule(key: target.key, kind: .block, weight: 0))
        h.type("3"); await h.session.waitForIdle()
        #expect(h.client.inserted.isEmpty && h.session.selecting && !h.session.candidates.contains { $0.id == target.id })
        h.press(36); await h.session.waitForIdle(); #expect(h.client.inserted.count == 1)
    }
    @Test func abandonedNumberConfirmationDoesNotSwallowLaterKeys() async throws {
        let h = try SessionFixture(); await h.convert()
        let next = await h.store.reads + 1
        await h.store.pauseSnapshot(next); h.type("3"); await h.store.waitForRead(next)
        h.presenter.click(5); await h.store.resumeSnapshot(); await h.session.waitForIdle()
        #expect(h.client.inserted.isEmpty)
        h.press(36); await h.session.waitForIdle(); #expect(h.client.inserted == ["候補6"])
    }
    @Test(arguments: [(100, "ｼｬｼﾝｶﾞ"), (101, "ｓｙａｓｈｉｎｇａ"), (109, "syashinga"), (98, "シャシンガ")] as [(UInt16, String)])
    func functionKeysReshapeTheReadingAndConfirm(code: UInt16, expected: String) throws {
        let h = try SessionFixture(); h.type("syashinga"); h.press(code)
        #expect(h.client.marked.last?.text == expected && h.client.marked.last?.cursor == expected.utf16.count)
        h.press(97); #expect(h.client.marked.last?.text == "しゃしんが")
        h.press(code); h.press(36); #expect(h.client.inserted == [expected])
        #expect(!h.press(code)); h.type("ka"); #expect(h.client.marked.last?.text == "か")
    }
    @Test(arguments: [97, 98, 100, 101, 109] as [UInt16]) func functionKeysAcceptTemporaryLatinInput(code: UInt16) throws {
        let h = try SessionFixture(); h.press(0, text: "H", modifiers: .shift); h.type("i"); h.press(code); h.press(36)
        #expect(h.client.inserted == [code == 101 ? "Ｈｉ" : "Hi"])
    }
    @Test func editingAfterAReshapeUsesTheKanaCursor() throws {
        let h = try SessionFixture(); h.type("kiki"); h.press(123); h.press(109)
        #expect(h.client.marked.last?.text == "kiki" && h.client.marked.last?.cursor == 4)
        h.press(123); #expect(h.client.marked.last?.text == "きき" && h.client.marked.last?.cursor == 1)
    }
    @Test func characterConversionDoesNotChangeTheNextCompositionMode() throws {
        let h = try SessionFixture(); h.type("ka"); h.press(98); h.press(36)
        h.type("ka"); #expect(h.client.marked.last?.text == "か")
        h.press(53); #expect(!h.press(98)); h.type("ka")
        #expect(h.client.marked.last?.text == "か")
    }
    @Test func controlDeleteExcludesTheSelectedCandidate() async throws {
        let h = try SessionFixture(); await h.convert(); let target = h.session.candidates[0]
        h.press(51, modifiers: .control); await h.session.waitForIdle()
        #expect(await h.store.rules()[target.key]?.kind == .block)
        #expect(!h.presenter.candidates.contains(target) && h.client.inserted.isEmpty)
    }
    @Test func controlKanaAndDeleteShortcuts() throws {
        let h = try SessionFixture(); h.type("ma-ji")
        h.press(40, modifiers: .control); #expect(h.client.marked.last?.text == "マージ")
        h.press(38, modifiers: .control); #expect(h.client.marked.last?.text == "まーじ")
        h.press(4, modifiers: .control); #expect(h.client.marked.last?.text == "まー")
    }
    @Test func focusBoundaryCommitsTheDisplayedSelectionOnceWithoutLearning() async throws {
        let h = try SessionFixture(); await h.convert(); h.press(125)
        h.session.deactivate(); h.session.deactivate()
        let records = await h.store.confirmations
        #expect(h.client.inserted == ["候補2"] && records.isEmpty)
    }
    @Test(arguments: [UInt16(51), 4])
    func deleteDuringSelectionCommitsAndRemovesTheLastDisplayedCharacter(code: UInt16) async throws {
        let h = try SessionFixture(); await h.convert()
        h.press(code, modifiers: code == 4 ? .control : []); await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補"] && !h.session.selecting && h.session.reading.isEmpty)
        #expect(await h.store.confirmations.isEmpty)
    }
    @Test func typingAfterSelectionConfirmsAndBeginsANewComposition() async throws {
        let h = try SessionFixture(); await h.convert()
        h.type("ka"); await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補1"] && h.client.marked.last?.text == "か")
        h.press(36); #expect(h.client.inserted == ["候補1", "か"])
    }
    @Test func rapidTypingAndReturnAreReplayedInOrderAfterPolicyValidation() async throws {
        let h = try SessionFixture(); await h.convert(); await h.store.pauseSnapshot(3)
        h.type("k"); await h.store.waitForRead(3)
        h.type("a"); h.press(36)
        #expect(h.client.inserted.isEmpty)
        await h.store.resumeSnapshot(); await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補1", "か"] && h.session.reading.isEmpty)
    }
    @Test func newlyBlockedCandidateIsNotImplicitlyConfirmedByTyping() async throws {
        let h = try SessionFixture(); await h.convert()
        try await h.store.setRule(CandidateRule(key: h.session.candidates[0].key, kind: .block))
        h.type("ka"); await h.session.waitForIdle()
        #expect(h.client.inserted.isEmpty && h.session.reading == "そしきか")
        #expect(await h.store.confirmations.isEmpty)
    }
    @Test func escapeAndActivationCancelQueuedInput() async throws {
        for cancelWithEscape in [true, false] {
            let h = try SessionFixture(); await h.convert(); await h.store.pauseSnapshot(3)
            h.type("ka"); await h.store.waitForRead(3)
            if cancelWithEscape { h.press(53) }
            else { h.session.deactivate(); h.session.activate(TestClient()) }
            let before = h.client.inserted
            await h.store.resumeSnapshot(); await h.session.waitForIdle()
            #expect(h.client.inserted == before)
            #expect(await h.store.confirmations.isEmpty)
        }
    }

    @Test func ninthDigitBeginsInputRatherThanDisappearing() async throws {
        let h = try SessionFixture(); await h.convert(); h.type("9"); await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補1"] && h.session.reading == "9")
    }
    @Test func failedPolicyReadRetainsReadingAndQueuedTyping() async throws {
        let h = try SessionFixture(); await h.convert(); await h.store.configure(failReads: true)
        h.type("ka"); await h.session.waitForIdle()
        #expect(h.client.inserted.isEmpty && h.session.reading == "そしきか")
    }

}
