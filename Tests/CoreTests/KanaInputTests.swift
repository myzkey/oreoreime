import Foundation
import Testing
import Domain
import Infrastructure
@testable import Session

@Suite("JISキーボードのかな入力") @MainActor struct KanaInputTests {
    /// What a US layout gives for the keys, which must not matter.
    private static let latin: [UInt16: String] = [
        0: "a", 1: "s", 2: "d", 3: "f", 4: "h", 5: "g", 6: "z", 7: "x", 8: "c", 9: "v", 11: "b", 12: "q", 13: "w",
        14: "e", 15: "r", 16: "y", 17: "t", 18: "1", 19: "2", 20: "3", 21: "4", 22: "6", 23: "5", 24: "=", 25: "9",
        26: "7", 27: "-", 28: "8", 29: "0", 30: "]", 31: "o", 32: "u", 33: "[", 34: "i", 35: "p", 37: "l", 38: "j",
        39: "'", 40: "k", 41: ";", 42: "\\", 43: ",", 44: "/", 45: "n", 46: "m", 47: ".", 50: "`", 93: "¥", 94: "_"
    ]
    private func kana(_ h: SessionFixture, _ codes: [UInt16], shift: Bool = false) {
        for code in codes { h.press(code, text: Self.latin[code], modifiers: shift ? .shift : []) }
    }

    @Test func everyKanaKeyOfTheJISLayout() {
        let rows: [([UInt16], String)] = [
            ([18, 19, 20, 21, 23, 22, 26, 28, 25, 29, 27, 24, 93], "ぬふあうえおやゆよわほへー"),
            ([12, 13, 14, 15, 17, 16, 32, 34, 31, 35, 33, 30], "たていすかんなにらせ゛゜"),
            ([0, 1, 2, 3, 5, 4, 38, 40, 37, 41, 39, 42], "ちとしはきくまのりれけむ"),
            ([6, 7, 8, 9, 11, 45, 46, 43, 47, 44, 94], "つさそひこみもねるめろ")
        ]
        for (codes, expected) in rows {
            #expect(String(codes.compactMap { JISKanaLayout.kana(for: $0, shift: false) }) == expected)
        }
        // 45 kana (を needs Shift), ー and the two marks; no key gives the same.
        #expect(JISKanaLayout.keys.count == 48)
        #expect(Set(JISKanaLayout.keys.values.map(\.plain)).count == 48)
    }

    @Test func shiftGivesSmallKanaWoAndPunctuation() {
        let shifted: [(UInt16, Character)] = [(20, "ぁ"), (21, "ぅ"), (23, "ぇ"), (22, "ぉ"), (14, "ぃ"), (26, "ゃ"), (28, "ゅ"), (25, "ょ"),
                                              (6, "っ"), (29, "を"), (43, "、"), (47, "。"), (44, "・"), (30, "「"), (42, "」")]
        for (code, kana) in shifted { #expect(JISKanaLayout.kana(for: code, shift: true) == kana) }
        // A key without a shifted kana keeps its own.
        #expect(JISKanaLayout.kana(for: 17, shift: true) == "か")
        #expect(JISKanaLayout.kana(for: 93, shift: true) == "ー")
    }

    @Test func keysWithoutKanaAreLeftAlone() {
        // ` of ANSI, § of ISO, the numeric keypad, Space, Return.
        for code: UInt16 in [50, 10, 82, 83, 49, 36] { #expect(JISKanaLayout.kana(for: code, shift: false) == nil) }
    }

    @Test func marksJoinOnlyWhereThereIsAForm() {
        #expect(JISKanaLayout.joining("か", "゛") == "が")
        #expect(JISKanaLayout.joining("う", "゛") == "ゔ")
        #expect(JISKanaLayout.joining("は", "゜") == "ぱ")
        #expect(JISKanaLayout.joining("ほ", "゛") == "ぼ")
        #expect(JISKanaLayout.joining("あ", "゛") == nil)
        #expect(JISKanaLayout.joining("か", "゜") == nil)
        #expect(JISKanaLayout.joining("が", "゛") == nil)
        #expect(JISKanaLayout.joining("ー", "゜") == nil)
    }

    @Test func composerJoinsMarksAndKeepsTheKeys() {
        var composer = RomanComposer()
        composer.insertKana("か", keys: "t"); composer.insertKana("゛", keys: "@")
        composer.insertKana("は", keys: "f"); composer.insertKana("゜", keys: "[")
        #expect(composer.text == "がぱ" && composer.typedText == "t@f[")
        // Nothing before it, or nothing to join: the mark stays as it is.
        composer.insertKana("゛", keys: "@")
        #expect(composer.text == "がぱ゛")
        composer.clear(); composer.insertKana("゜", keys: "[")
        #expect(composer.text == "゜")
        // A voiced kana goes with one Backspace, like any other.
        composer.clear(); composer.insertKana("か", keys: "t"); composer.insertKana("゛", keys: "@"); composer.deleteBackward()
        #expect(composer.text.isEmpty)
        // The kana are never read as romaji, even an ん before a vowel.
        composer.clear(); composer.insertKana("ん", keys: "y"); composer.insertKana("あ", keys: "3")
        #expect(composer.text == "んあ" && composer.committedText == "んあ")
    }

    @Test func marksJoinAtTheCursor() {
        var composer = RomanComposer()
        composer.insertKana("か", keys: "t"); composer.insertKana("き", keys: "g"); composer.move(-1)
        composer.insertKana("゛", keys: "@")
        #expect(composer.text == "がき" && composer.cursorUTF16 == 1)
    }

    @Test func typedKanaConvertAndConfirm() async throws {
        let engine = ScriptedEngine([try sessionCandidates()])
        let h = try SessionFixture(engine: engine, keyboardInput: { .kana })
        kana(h, [8, 2, 5]) // そ し き
        #expect(h.session.reading == "そしき" && h.client.marked.last?.text == "そしき")
        h.press(49); await h.session.waitForIdle()
        #expect(await engine.calls.first?.reading == "そしき")
        h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補1"])
    }

    @Test func voicedAndSmallKanaInASession() throws {
        let h = try SessionFixture(keyboardInput: { .kana })
        // が っ こ う (Shift+Z for っ), then ぱ ー
        kana(h, [17, 33]); kana(h, [6], shift: true); kana(h, [11, 21]); kana(h, [3, 30, 93])
        #expect(h.session.reading == "がっこうぱー")
        h.press(36)
        #expect(h.client.inserted == ["がっこうぱー"])
        // Shift does not start English as it does with romaji.
        kana(h, [0], shift: true); kana(h, [14], shift: true)
        #expect(h.session.reading == "ちぃ" && !h.session.isTemporaryLatinInput)
    }

    @Test func katakanaAndLatinKeysUseWhatWasTyped() throws {
        let h = try SessionFixture(keyboardInput: { .kana })
        kana(h, [17, 33, 4]) // が く
        h.press(98)
        #expect(h.client.marked.last?.text == "ガク")
        h.press(109)
        #expect(h.client.marked.last?.text == "t[h")
    }

    @Test func directModeStillTypesLetters() throws {
        let h = try SessionFixture(keyboardInput: { .kana })
        h.press(102)
        #expect(!h.press(17, text: "t") && h.session.reading.isEmpty)
        h.press(104); kana(h, [17])
        #expect(h.session.reading == "か")
    }

    @Test func aCompositionKeepsTheWayItWasStarted() throws {
        var setting = KeyboardInput.romaji
        let h = try SessionFixture(keyboardInput: { setting })
        h.press(40, text: "k"); setting = .kana; h.press(0, text: "a")
        #expect(h.session.reading == "か")
        h.press(36); kana(h, [17])
        #expect(h.session.reading == "か" && h.client.inserted == ["か"])
        h.press(36); setting = .romaji; h.type("ka")
        #expect(h.session.reading == "か" && h.client.inserted == ["か", "か"])
    }

    @Test func numberKeysStillChooseACandidate() async throws {
        let h = try SessionFixture(keyboardInput: { .kana })
        kana(h, [8, 2, 5]); h.press(49); await h.session.waitForIdle()
        h.press(19, text: "2"); await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補2"])
    }

    @Test func aKeyWithoutKanaTypesWhatItTypes() throws {
        let h = try SessionFixture(keyboardInput: { .kana })
        kana(h, [17, 50])
        #expect(h.session.reading == "か`")
    }

    @Test func romajiInputIsUnchanged() throws {
        // The same keys as before, also with the codes of the JIS kana.
        let h = try SessionFixture()
        for (code, text) in [(40, "k"), (0, "a"), (33, "["), (93, "¥")] as [(UInt16, String)] { h.press(code, text: text) }
        #expect(h.session.reading == "か「¥")
        h.press(36)
        h.press(17, text: "T", modifiers: .shift)
        #expect(h.session.isTemporaryLatinInput && h.session.reading == "T")
        #expect(KeyboardInput(preferences: UserDefaults(suiteName: "kana-input-\(UUID())")!) == .romaji)
    }

    @Test func savedChoiceIsRead() throws {
        let name = "kana-input-\(UUID())"
        let preferences = try #require(UserDefaults(suiteName: name))
        defer { preferences.removePersistentDomain(forName: name) }
        preferences.set("kana", forKey: KeyboardInput.key)
        #expect(KeyboardInput(preferences: preferences) == .kana)
        preferences.set("unknown", forKey: KeyboardInput.key)
        #expect(KeyboardInput(preferences: preferences) == .romaji)
    }
}
