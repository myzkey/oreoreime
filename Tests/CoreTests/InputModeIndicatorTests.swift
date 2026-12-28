import Testing
import Domain
@testable import Session

@Suite("入力モードとメニューバー表示") @MainActor struct InputModeIndicatorTests {
    @Test func temporaryEnglishChangesIndicatorAndReturnRestoresHiragana() throws {
        let h = try SessionFixture()
        #expect(h.session.inputModeIndicator == .hiragana)
        h.press(0, text: "H", modifiers: .shift); h.type("ello")
        #expect(h.session.inputModeIndicator == .alphabetic && h.session.reading == "Hello")
        h.press(36)
        #expect(h.client.inserted == ["Hello"] && h.session.inputModeIndicator == .hiragana)
    }
    @Test func hardwareKeysAndExternalMenuChoiceKeepModeAndTextInAgreement() throws {
        let h = try SessionFixture(); h.type("ka")
        h.session.selectInputMode(.direct)
        #expect(h.client.inserted == ["か"] && h.session.inputModeIndicator == .alphabetic)
        #expect(!h.press(0, text: "a"))
        h.session.selectInputMode(.hiragana); h.type("ni")
        #expect(h.session.inputModeIndicator == .hiragana && h.session.reading == "に")
        h.press(102); #expect(h.session.inputModeIndicator == .alphabetic)
        h.press(104); #expect(h.session.inputModeIndicator == .hiragana)
    }
    @Test func deletionEscapeAndFocusChangesEndTheTemporaryIndicator() throws {
        let h = try SessionFixture()
        h.press(0, text: "A", modifiers: .shift); h.press(51)
        #expect(h.session.inputModeIndicator == .hiragana)
        h.press(0, text: "A", modifiers: .shift); h.press(53)
        #expect(h.session.inputModeIndicator == .hiragana)
        h.press(0, text: "A", modifiers: .shift); h.session.deactivate()
        #expect(!h.session.isActive && h.session.inputModeIndicator == .hiragana)
        h.session.activate(h.client)
        #expect(h.session.isActive && h.session.inputModeIndicator == .hiragana)
    }
    @Test func convertingTheCurrentWordToKatakanaKeepsTheJapaneseInputMode() throws {
        let h = try SessionFixture(); h.type("ka"); h.press(98)
        #expect(h.client.marked.last?.text == "カ" && h.session.inputModeIndicator == .hiragana)
    }
}
