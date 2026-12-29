import Foundation
import Testing
import Domain
@testable import Session

@Suite("操作へのキーの追加") struct KeyBindingTests {
    private static func key(_ code: UInt16, _ modifiers: ShortcutModifiers = .control) -> CandidateShortcut { CandidateShortcut(code: code, modifiers: modifiers) }
    private func key(_ code: UInt16, _ modifiers: ShortcutModifiers = .control) -> CandidateShortcut { Self.key(code, modifiers) }

    @Test func settingsFromBeforeStayAsTheyWere() throws {
        let old = #"{"version":1,"block":{"code":51,"modifiers":8},"undo":{"code":6,"modifiers":9}}"#
        let value = CandidateShortcuts.decode(old)
        #expect(value.block == key(51, .shift) && value.undo == key(6, [.control, .shift]) && value.keys.isEmpty)
        // Without added keys nothing new is written.
        #expect(!CandidateShortcuts.defaults.encoded().contains("keys"))
        let chosen = CandidateShortcuts(keys: [.confirm: key(46), .cancel: key(33)])
        #expect(CandidateShortcuts.decode(chosen.encoded()) == chosen)
    }
    @Test func oneUnusableKeyDoesNotTakeTheOthersAlong() {
        let raw = #"{"version":1,"block":{"code":51,"modifiers":8},"undo":{"code":6,"modifiers":1},"keys":{"confirm":{"code":46,"modifiers":1},"cancel":{"code":0,"modifiers":0},"convert":{"code":6,"modifiers":1},"later":{"code":3,"modifiers":1}}}"#
        let value = CandidateShortcuts.decode(raw)
        #expect(value.block == key(51, .shift) && value.keys == [.confirm: key(46)])
        #expect(CandidateShortcuts.decode(#"{"version":1,"block":{"code":51,"modifiers":8},"undo":{"code":6,"modifiers":1},"keys":3}"#).block == key(51, .shift))
    }
    @Test func keysThatTypeOrBelongElsewhereAreRefused() {
        #expect(key(0, []).actionError == .modifierRequired && key(0, .shift).actionError == .modifierRequired && key(49, []).actionError == .modifierRequired)
        for modifiers: ShortcutModifiers in [.command, [.command, .shift], [.command, .control]] { #expect(key(46, modifiers).actionError == .reserved) }
        #expect(key(49).actionError == .reserved && key(49, [.control, .option]).actionError == .reserved && key(123).actionError == .reserved && key(4).actionError == .reserved)
        for code: UInt16 in [48, 53, 102, 104, 200] { #expect(key(code).actionError == .unsupportedKey) }
        #expect(key(96, []).actionError == nil && key(36, .shift).actionError == nil && key(46).actionError == nil && key(41, .option).actionError == nil)
    }
    @Test func oneKeyDoesOneThing() {
        #expect(CandidateShortcuts(keys: [.confirm: key(46), .cancel: key(46)]).validationError == .duplicate)
        #expect(CandidateShortcuts(keys: [.confirm: key(6)]).validationError == .duplicate)
        #expect(CandidateShortcuts(keys: [.confirm: key(46)]).validationError == nil)
        // A chosen key gives way when the candidate shortcuts return to theirs.
        let moved = CandidateShortcuts(undo: key(7, [.control, .shift]), keys: [.confirm: key(6), .cancel: key(33)])
        #expect(moved.validationError == nil && moved.resettingCandidateKeys().keys == [.cancel: key(33)])
    }
    @Test func everyActionHasAKeyOfItsOwn() {
        let all = InputAction.allCases.flatMap(\.standardKeys)
        #expect(Set(all.map(\.display)).count == all.count && !all.contains { $0.display.contains("?") })
        #expect(InputAction.standard(for: key(38)) == .hiragana && InputAction.standard(for: key(46)) == nil)
    }
    @MainActor private func fixture(_ keys: [InputAction: CandidateShortcut]) throws -> SessionFixture {
        try SessionFixture(shortcutSettings: { CandidateShortcuts(keys: keys) })
    }
    @Test @MainActor func addedKeysDoWhatTheStandardOnesDo() async throws {
        let h = try fixture([.convert: key(41), .previousCandidate: key(43), .confirm: key(46), .cancel: key(33), .katakana: key(96, [])])
        h.type("soshiki"); #expect(h.press(41, modifiers: .control)); await h.session.waitForIdle()
        #expect(h.session.selecting && h.session.selected == 0)
        h.press(41, modifiers: .control); #expect(h.session.selected == 1)
        h.press(43, modifiers: .control); #expect(h.session.selected == 0)
        // The standard keys keep working.
        h.press(49); #expect(h.session.selected == 1)
        let chosen = h.session.candidates[1].key.surface
        #expect(h.press(46, modifiers: .control)); await h.session.waitForIdle()
        #expect(h.client.inserted == [chosen] && h.session.reading.isEmpty)
        h.type("soshiki"); h.press(96); #expect(h.session.markedText == "ソシキ")
        h.press(33, modifiers: .control); #expect(h.session.reading.isEmpty && h.client.inserted == [chosen])
    }
    @Test @MainActor func keysReachTheApplicationWhenThereIsNothingToDo() async throws {
        let h = try fixture([.convert: key(41), .confirm: key(46), .cancel: key(33), .nextPhrase: key(3), .pin: key(5), .takeBack: key(32), .reconvert: key(17), .katakana: key(96, [])])
        for code: UInt16 in [41, 46, 33, 3, 5, 32, 17] { #expect(!h.press(code, modifiers: .control)) }
        #expect(!h.press(96) && h.client.inserted.isEmpty && h.client.marked.isEmpty)
        // Keys for candidates do not disturb text that is still being typed.
        h.type("soshiki"); h.press(3, modifiers: .control); h.press(5, modifiers: .control)
        #expect(h.session.reading == "そしき" && !h.session.selecting && h.client.inserted.isEmpty)
        #expect(await h.store.rules().isEmpty)
    }
    @Test @MainActor func aChosenKeyComesBeforeTheStandardMeaning() async throws {
        // ⌃J is hiragana until it is chosen for confirming.
        let h = try fixture([.confirm: key(38)])
        await h.convert(); let first = h.session.candidates[0].key.surface
        h.press(38, modifiers: .control); await h.session.waitForIdle()
        #expect(h.client.inserted == [first])
    }
    @Test @MainActor func rulesAndModesFollowTheirKeys() async throws {
        let h = try fixture([.pin: key(5), .directMode: key(41), .kanaMode: key(39)])
        await h.convert(); let target = h.session.candidates[0]
        h.press(5, modifiers: .control); await h.session.waitForIdle()
        #expect(await h.store.rules()[target.key]?.kind == .pin)
        h.press(53); h.press(53)
        #expect(h.press(41, modifiers: .control) && !h.press(0, text: "a"))
        #expect(h.press(39, modifiers: .control) && h.press(0, text: "a") && h.session.reading == "あ")
    }
    @Test @MainActor func englishKeepsItsSpaces() throws {
        let h = try fixture([.convert: key(49, .shift)])
        h.press(0, text: "A", modifiers: .shift); h.press(49, text: " ", modifiers: .shift); h.press(0, text: "b")
        #expect(h.session.markedText == "A b" && !h.session.selecting)
    }
    @Test @MainActor func aKeyPressedDuringConfirmationStillCounts() async throws {
        let h = try fixture([.convert: key(41, .option), .confirm: key(46)])
        await h.convert(); let first = h.session.candidates[0].key.surface
        h.press(0, text: "s"); for c in "oshiki" { h.press(0, text: String(c)) }
        h.press(41, modifiers: .option); await h.session.waitForIdle()
        #expect(h.client.inserted == [first] && h.session.reading == "そしき" && h.session.selecting)
    }
}
