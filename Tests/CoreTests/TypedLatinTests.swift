import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import Session

/// Answers every reading with ten words of its own.
private struct EchoEngine: ConversionEngine {
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) async throws -> [Candidate] {
        try (0..<10).map { try testCandidate("\(reading)\($0)", reading: reading, rank: $0, count: reading.count) }
    }
}

@Suite("Typed letters") @MainActor struct TypedLatinTests {
    private func surfaces(_ h: SessionFixture) -> [String] { h.presenter.candidates.map(\.key.surface) }

    @Test("Keys are recovered as typed", arguments: [("vim", "ゔぃm"), ("git", "ぎt"), ("docker", "どcけr"), ("react", "れあct"), ("api", "あぴ"), ("kubectl", "くべctl"), ("open", "おぺn")])
    func recovers(_ typed: String, _ shown: String) {
        var input = RomanInput(); input.insert(typed)
        #expect(input.text == shown)
        #expect(input.typedText(in: 0..<shown.count) == typed)
    }
    @Test func ambiguousSpellingsKeepTheirOwnKeys() {
        for typed in ["shi", "si", "tsu", "tu", "kitte", "konna"] {
            var input = RomanInput(); input.insert(typed)
            #expect(input.typedText(in: 0..<input.text.count) == typed)
        }
    }
    @Test func editsNeverLeaveAGuess() {
        var input = RomanInput(); input.insert("kya"); input.deleteBackward()
        #expect(input.text == "き" && input.typedText(in: 0..<1) == nil)
        input = RomanInput(); input.insert("gito"); input.deleteBackward()
        #expect(input.typedText(in: 0..<input.text.count) == "gi")
        input = RomanInput(); input.insert("api"); input.move(-1); input.insert("t")
        #expect(input.typedText(in: 0..<input.text.count).map { keys in var again = RomanInput(); again.insert(keys); return again.text == input.text } ?? true)
        #expect(input.typedText(in: 0..<99) == nil && input.typedText(in: 1..<1) == nil)
    }
    @Test("Left over letters put it second, and it can be confirmed", arguments: ["vim", "git", "docker", "react"])
    func second(_ typed: String) async throws {
        let h = try SessionFixture(engine: EchoEngine()); await h.convert(typed)
        #expect(h.session.selected == 0 && surfaces(h).firstIndex(of: typed) == 1)
        h.press(49); h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == [typed])
    }
    @Test func plainKanaKeepsJapaneseFirst() async throws {
        let h = try SessionFixture(engine: EchoEngine()); await h.convert("api")
        #expect(surfaces(h).firstIndex(of: "api") == 7)
        #expect(surfaces(h).prefix(7) == ["あぴ0", "あぴ1", "あぴ2", "あぴ3", "あぴ4", "あぴ5", "あぴ6"])
        h.press(0, text: "8"); await h.session.waitForIdle()
        #expect(h.client.inserted == ["api"])
        // Choosing letters says nothing against the Japanese words above them.
        #expect(await h.store.passedOver == [[]])
    }
    @Test func editingForgetsTheOldKeys() async throws {
        let h = try SessionFixture(engine: EchoEngine()); await h.convert("git")
        h.press(53); h.press(51); h.type("n"); h.press(49); await h.session.waitForIdle()
        #expect(!surfaces(h).contains("git") && surfaces(h).contains("gin"))
        let next = try SessionFixture(engine: EchoEngine()); await next.convert("git")
        next.session.activate(next.client); await next.convert("api")
        #expect(surfaces(next).contains("api") && !surfaces(next).contains("git"))
    }
    @Test func aPhraseOffersOnlyItsOwnKeys() async throws {
        let h = try SessionFixture(engine: EchoEngine()); await h.convert("apineko")
        #expect(surfaces(h).contains("apineko"))
        h.press(123, modifiers: .shift); await h.session.waitForIdle()
        let focused = try #require(h.session.phrases?.focused.key.reading)
        #expect(focused == "あぴね" && surfaces(h).contains("apine") && !surfaces(h).contains("apineko"))
        h.press(124); await h.session.waitForIdle()
        #expect(surfaces(h).contains("ko") && !surfaces(h).contains("apine"))
    }
    @Test func excludedAndPinnedLettersFollowTheRule() async throws {
        let blocked = try SessionFixture(engine: EchoEngine())
        try await blocked.store.setRule(CandidateRule(key: testKey("git", reading: "ぎt"), kind: .block))
        await blocked.convert("git"); #expect(!surfaces(blocked).contains("git"))
        let pinned = try SessionFixture(engine: EchoEngine())
        try await pinned.store.setRule(CandidateRule(key: testKey("api", reading: "あぴ"), kind: .pin))
        await pinned.convert("api"); #expect(surfaces(pinned).first == "api" && surfaces(pinned).filter { $0 == "api" }.count == 1)
    }
    @Test func aWordTheEngineKnowsIsNotRepeated() async throws {
        let words = try sessionCandidates(12, reading: "ぎt") + [testCandidate("git", reading: "ぎt", rank: 12, count: 2)]
        let h = try SessionFixture(engine: ScriptedEngine([words])); await h.convert("git")
        #expect(surfaces(h).filter { $0 == "git" }.count == 1 && surfaces(h)[1] == "git")
    }
    @Test func secureAndLatinInputOfferNothing() async throws {
        let secure = try SessionFixture(engine: EchoEngine()); secure.client.secureInput = true
        await secure.convert("git"); #expect(!surfaces(secure).contains("git"))
        let latin = try SessionFixture(engine: EchoEngine())
        latin.press(0, text: "G", modifiers: .shift); latin.type("it"); latin.press(36)
        #expect(latin.client.inserted == ["Git"])
    }
    @Test func f10StillGivesTheKeys() async throws {
        let h = try SessionFixture(engine: EchoEngine()); h.type("git"); h.press(109); h.press(36)
        #expect(h.client.inserted == ["git"])
    }
    @Test func liveConversionNeverTurnsIntoLetters() async throws {
        let h = try SessionFixture(engine: EchoEngine(), liveConversionEnabled: { true })
        await h.store.learn([CandidateStatistics(key: try testKey("api", reading: "あぴ"), positiveCount: 9)])
        h.type("api"); await h.session.waitForIdle()
        #expect(h.session.markedText != "api" && h.session.markedText.hasPrefix("あぴ"))
    }
}
