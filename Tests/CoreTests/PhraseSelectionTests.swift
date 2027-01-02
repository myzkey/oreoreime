import Foundation
import Testing
import Domain
import Application
@testable import Session

/// Answers by reading; 「/」 divides a spelling into phrases like its reading.
private actor PhraseEngine: ConversionEngine {
    private let entries: [String: [String]]
    private(set) var readings: [String] = []
    init(_ entries: [String: [String]]) { self.entries = entries }
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) throws -> [Candidate] {
        readings.append(reading)
        guard let entry = entries.first(where: { $0.key.replacingOccurrences(of: "/", with: "") == reading }) else {
            return [try testCandidate(reading, reading: reading, count: reading.count)]
        }
        let parts = entry.key.split(separator: "/")
        return try entry.value.enumerated().map { rank, spelling in
            let surfaces = spelling.split(separator: "/")
            let phrases = parts.count > 1 && surfaces.count == parts.count
                ? try zip(parts, surfaces).map { try CandidateKey(reading: String($0), surface: String($1)) } : []
            return Candidate(key: try CandidateKey(reading: reading, surface: surfaces.joined()),
                             span: TextSpan(count: reading.count), engineRank: rank, phrases: phrases)
        }
    }
}

@MainActor @Suite("文節単位の変換") struct PhraseSelectionTests {
    private func fixture() async throws -> SessionFixture {
        let h = try SessionFixture(engine: PhraseEngine([
            "きょうは/かいしゃに/いきます": ["今日は/会社に/行きます", "教派/会社に/行きます"],
            "きょうは": ["今日は", "教派", "京は"], "かいしゃに": ["会社に", "会社似", "膾炙に"],
            "いきます": ["行きます", "生きます", "活きます"], "かいしゃ": ["会社", "膾炙"],
            "に/いきます": ["に/行きます"], "に": ["に", "二"], "かいしゃにい": ["会社に言い", "会社二位"], "きます": ["来ます", "着ます"]
        ]))
        await h.convert("kyouhakaishaniikimasu")
        #expect(h.client.marked.last?.text == "今日は会社に行きます")
        return h
    }
    private func press(_ h: SessionFixture, _ code: UInt16, _ modifiers: KeyModifiers = []) async {
        #expect(h.press(code, modifiers: modifiers)); await h.session.waitForIdle()
    }

    @Test func onePhraseChangesAndTheOthersStay() async throws {
        let h = try await fixture()
        await press(h, 124); #expect(h.client.phrases == ["[今日は]", "会社に", "行きます"])
        await press(h, 124); #expect(h.client.phrases == ["今日は", "[会社に]", "行きます"])
        #expect(h.presenter.candidates.map(\.key.surface).prefix(3) == ["会社に", "会社似", "膾炙に"])
        #expect(h.client.marked.last?.cursor == 3)
        #expect(h.presenter.phrases == ["今日は", "会社に", "行きます"] && h.presenter.focus == 1)
        await press(h, 49); #expect(h.client.phrases == ["今日は", "[会社似]", "行きます"])
        await press(h, 124); await press(h, 125)
        #expect(h.client.phrases == ["今日は", "会社似", "[生きます]"])
        await press(h, 123); #expect(h.presenter.selected == 1)
        await press(h, 36); #expect(h.client.inserted == ["今日は会社似生きます"] && h.session.reading.isEmpty)
        let learned = await h.store.confirmations.map(\.key.surface)
        #expect(learned == ["今日は会社似生きます", "会社似", "生きます"])
        #expect(await h.store.passedOver.map { $0.map(\.surface) } == [[], ["会社に"], ["行きます"]])
    }
    @Test func boundariesShowBeforeAnyIsCorrected() async throws {
        let h = try await fixture()
        #expect(h.presenter.phrases == ["今日は", "会社に", "行きます"] && h.presenter.focus == nil)
        #expect(h.client.phrases == ["今日は", "会社に", "行きます"] && h.client.marked.last?.cursor == 10)
        await press(h, 125); #expect(h.presenter.phrases == ["教派", "会社に", "行きます"])
        let word = try SessionFixture(); await word.convert(); #expect(word.presenter.phrases.isEmpty && word.client.phrases.isEmpty)
    }
    @Test func theFirstArrowSelectsAnEndAndMovementWraps() async throws {
        let h = try await fixture()
        await press(h, 123); #expect(h.client.phrases.last == "[行きます]")
        await press(h, 124); #expect(h.client.phrases.first == "[今日は]")
        await press(h, 123); #expect(h.client.phrases.last == "[行きます]")
    }
    @Test func boundariesShrinkAndGrow() async throws {
        let h = try await fixture()
        await press(h, 124); await press(h, 124)
        await press(h, 123, .shift)
        #expect(h.client.phrases == ["今日は", "[会社]", "に", "行きます"])
        await press(h, 124, .shift); await press(h, 124, .shift)
        #expect(h.client.phrases == ["今日は", "[会社に言い]", "来ます"])
        await press(h, 36); #expect(h.client.inserted == ["今日は会社に言い来ます"])
    }
    @Test func boundariesStopAtTheEndsAndKeepSmallKana() async throws {
        let h = try await fixture()
        for _ in 0..<8 { await press(h, 123, .shift) }
        #expect(h.session.phrases?.phrases.map(\.key.reading).joined() == "きょうはかいしゃにいきます")
        #expect(h.session.phrases?.focused.key.reading == "きょ")
        for _ in 0..<20 { await press(h, 124, .shift) }
        #expect(h.session.phrases?.phrases.count == 1)
    }
    @Test func movingOnQuicklyStillConvertsTheChangedPhrase() async throws {
        let h = try await fixture()
        await press(h, 124); await press(h, 124)
        h.press(123, modifiers: .shift); h.press(124); await h.session.waitForIdle()
        #expect(h.client.phrases == ["今日は", "会社", "[に]", "行きます"])
    }
    @Test func escapeRestoresTheWholeThenTheReading() async throws {
        let h = try await fixture()
        await press(h, 123); await press(h, 49); await press(h, 53)
        #expect(h.client.marked.last?.text == "今日は会社に行きます" && h.session.phrases == nil)
        #expect(h.presenter.phrases == ["今日は", "会社に", "行きます"] && h.presenter.focus == nil)
        #expect(h.presenter.candidates.map(\.key.surface).contains("教派会社に行きます"))
        await press(h, 53); #expect(h.client.marked.last?.text == "きょうはかいしゃにいきます")
        await press(h, 53); #expect(h.session.reading.isEmpty && h.client.inserted.isEmpty)
    }
    @Test func theBeginningCanBeConfirmedAlone() async throws {
        let h = try await fixture()
        await press(h, 123); await press(h, 124); await press(h, 49); await press(h, 36, .control)
        #expect(h.client.inserted == ["教派"] && h.session.reading == "かいしゃにいきます")
        #expect(h.client.phrases == ["[会社に]", "行きます"])
        #expect(await h.store.confirmations.map(\.key.surface) == ["教派"])
        await press(h, 53); #expect(h.client.marked.last?.text == "かいしゃにいきます")
        h.type("ne"); await h.session.waitForIdle(); #expect(h.session.reading == "かいしゃにいきますね")
    }
    @Test func keysTypedDuringAPartialConfirmationAreKept() async throws {
        let h = try await fixture()
        await press(h, 123); await press(h, 124)
        h.press(36, modifiers: .control); h.type("ne"); await h.session.waitForIdle()
        #expect(h.client.inserted.joined() == "今日は会社に行きます" && h.session.reading == "ね")
    }
    @Test func controlReturnOnTheLastPhraseConfirmsEverything() async throws {
        let h = try await fixture()
        await press(h, 123); await press(h, 36, .control)
        #expect(h.client.inserted == ["今日は会社に行きます"] && h.session.reading.isEmpty)
    }
    @Test func numbersChooseAndMoveOn() async throws {
        let h = try await fixture()
        await press(h, 123); await press(h, 124)
        h.press(0, text: "2"); await h.session.waitForIdle()
        #expect(h.client.phrases == ["教派", "[会社に]", "行きます"] && h.client.inserted.isEmpty)
    }
    @Test func typingConfirmsAndStartsAgain() async throws {
        let h = try await fixture()
        await press(h, 123); await press(h, 49); h.type("ne"); await h.session.waitForIdle()
        #expect(h.client.inserted == ["今日は会社に生きます"] && h.session.reading == "ね")
    }
    @Test func excludingACandidateAffectsOnlyThePhrase() async throws {
        let h = try await fixture()
        await press(h, 123)
        let block = CandidateShortcuts.defaults.block
        await press(h, block.code, block.modifiers)
        #expect(h.client.phrases == ["今日は", "会社に", "[生きます]"])
        #expect(await h.store.rules().keys.map(\.surface) == ["行きます"])
    }
    @Test func excludingInAPhraseKeepsTheSelectionInItsPlace() async throws {
        let h = try await fixture()
        await press(h, 123); await press(h, 125)
        #expect(h.client.phrases == ["今日は", "会社に", "[生きます]"] && h.session.selected == 1)
        let block = CandidateShortcuts.defaults.block
        await press(h, block.code, block.modifiers)
        #expect(h.client.phrases == ["今日は", "会社に", "[活きます]"] && h.session.selected == 1)
        #expect(h.presenter.candidates.map(\.key.surface).prefix(2) == ["行きます", "活きます"])
    }
    @Test func secureFieldsShowOnlyTheReading() async throws {
        let h = try await fixture(); h.client.secureInput = true
        await press(h, 123); #expect(h.client.marked.last?.text == "きょうはかいしゃにいきます" && h.presenter.phrases.isEmpty)
    }
}
