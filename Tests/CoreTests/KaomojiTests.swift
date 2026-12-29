import Foundation
import Testing
import Domain
import Application
@testable import Session

@Suite("顔文字の変換") struct KaomojiTests {
    private func convert(_ reading: String, _ policy: PolicySnapshot = PolicySnapshot()) async throws -> [String] {
        let words = ["候補0", "候補1", "候補2", "😀", "候補3", "候補4", "候補5", "候補6", "候補7"]
        let engine = ScriptedEngine([try words.enumerated().map { try testCandidate($1, reading: reading, rank: $0) }])
        return try await ConversionService(engine: engine, store: MemoryPolicyStore(policy)).convert(reading).candidates.map(\.key.surface)
    }
    @Test func theWordForThemListsThemFirst() async throws {
        let found = try await convert("かおもじ")
        #expect(Array(found.prefix(2)) == ["候補0", "(´・ω・｀)"] && Set(found).count == found.count)
    }
    @Test func ordinaryWordsAndEmojiKeepTheirOrder() async throws {
        for reading in ["わらう", "なく", "ねこ"] {
            let faces = Kaomoji.candidates(for: reading), found = try await convert(reading)
            #expect(!faces.isEmpty && Array(found[8..<(8 + faces.count)]) == faces)
            #expect(found.filter { !faces.contains($0) } == ["候補0", "候補1", "候補2", "😀", "候補3", "候補4", "候補5", "候補6", "候補7"])
        }
        #expect(Kaomoji.candidates(for: "わらうと").isEmpty && Kaomoji.candidates(for: "").isEmpty)
    }
    @Test func rulesAndLearningApply() async throws {
        let sad = try testKey("(´；ω；｀)", reading: "なく"), tears = try testKey("(T_T)", reading: "なく")
        let rules = [sad: try CandidateRule(key: sad, kind: .block), tears: try CandidateRule(key: tears, kind: .pin)]
        let ruled = try await convert("なく", PolicySnapshot(rules: rules))
        #expect(ruled.first == "(T_T)" && !ruled.contains("(´；ω；｀)"))
        let learned = PolicySnapshot(statistics: [tears: CandidateStatistics(key: tears, positiveCount: 3)])
        let found = try await convert("なく", learned)
        #expect(found.filter { $0 == "(T_T)" }.count == 1 && found.firstIndex(of: "(T_T)")! < 8)
        #expect(!tears.isMomentary && learned.settledChoice(for: "なく") == nil)
    }
    @Test func theyAreNeverTypedWhileLive() throws {
        let key = try testKey("(´・ω・｀)", reading: "かおもじ")
        #expect(PolicySnapshot(statistics: [key: CandidateStatistics(key: key, positiveCount: 5)]).settledChoice(for: "かおもじ") == nil)
        #expect("(´・ω・｀)".isPicture && "😀".isPicture && !"泣く".isPicture && !"(笑)".isPicture)
    }
    @Test func spellingsSurviveBeingStored() throws {
        for reading in ["かおもじ", "なく", "がんばる", "きす", "ねこ", "くま", "きらきら"] {
            for face in Kaomoji.candidates(for: reading) { #expect(try testKey(face, reading: reading).surface.isPicture) }
        }
    }
    @MainActor @Test func aChosenFaceIsInsertedAndLearnedWithoutBlamingTheWords() async throws {
        let engine = ScriptedEngine([try (0..<9).map { try testCandidate("候補\($0)", reading: "なく", rank: $0) }])
        let h = try SessionFixture(engine: engine); await h.convert("naku")
        // The typed letters are the eighth, just before the faces.
        for _ in 0..<9 { h.press(125) }
        h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["(´；ω；｀)"])
        let saved = await h.store.confirmations
        #expect(saved.count == 1)
    }
}
