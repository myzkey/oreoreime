import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import Session

/// Candidates that the engine doubts are left out while typing, and come back
/// when conversion is asked for. Every word here is made up.
@Suite("疑わしい候補は入力中に出さない", .timeLimit(.minutes(1))) @MainActor struct DoubtedSuggestionTests {
    private func candidates(_ count: Int = 20, doubted: Set<Int>, reading: String = "そしき", surfaces: [Int: String] = [:]) throws -> [Candidate] {
        try (0..<count).map { index in
            Candidate(key: try CandidateKey(reading: reading, surface: surfaces[index] ?? "候補\(index + 1)"), span: TextSpan(count: reading.count),
                      engineRank: index, doubted: doubted.contains(index))
        }
    }
    private func fixture(_ list: [Candidate], suggesting: Bool = true) throws -> SessionFixture {
        try SessionFixture(engine: ScriptedEngine([list]), automaticSuggestionsEnabled: { suggesting })
    }
    private func surfaces(_ h: SessionFixture) -> [String] { h.presenter.candidates.map(\.key.surface) }
    /// Without the letters as typed, which the app adds on the first page.
    private func words(_ h: SessionFixture) -> [String] { surfaces(h).filter { $0 != "soshiki" } }

    @Test func typingLeavesOutTheDoubtedAndPutsNothingInTheirPlace() async throws {
        let h = try fixture(try candidates(doubted: [2, 5, 12]))
        h.type("soshiki"); await h.session.waitForIdle()
        // The letters as typed take the eighth place, and stay.
        #expect(h.session.suggesting && surfaces(h) == ["候補1", "候補2", "候補4", "候補5", "候補7", "soshiki"])
    }
    @Test(arguments: [UInt16(49), 125]) func askingForConversionBringsEveryCandidateBack(key: UInt16) async throws {
        let all = try candidates(doubted: [2, 5])
        let h = try fixture(all); h.type("soshiki"); await h.session.waitForIdle()
        h.press(key)
        #expect(h.session.selecting && !h.presenter.suggestionMode && words(h) == all.map(\.key.surface))
        h.press(125); h.press(125); h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補3"])
    }
    @Test func aClickChoosesWhatWasShown() async throws {
        let h = try fixture(try candidates(doubted: [2])); h.type("soshiki"); await h.session.waitForIdle()
        h.presenter.click(2)
        #expect(h.session.selecting && h.presenter.candidates[h.session.selected].key.surface == "候補4")
        h.press(36); await h.session.waitForIdle(); #expect(h.client.inserted == ["候補4"])
    }
    @Test func conversionWithoutSuggestionsShowsTheDoubted() async throws {
        let all = try candidates(doubted: [1, 2, 3])
        let h = try fixture(all, suggesting: false); await h.convert()
        #expect(words(h) == all.map(\.key.surface))
    }
    @Test func theFirstAndTheReadingAreNeverLeftOut() async throws {
        let all = try candidates(8, doubted: [0, 1, 2, 3], surfaces: [1: "そしき", 2: "ソシキ"])
        let h = try fixture(all); h.type("soshiki"); await h.session.waitForIdle()
        // The ninth does not come up into the first page.
        #expect(words(h) == ["候補1", "そしき", "ソシキ", "候補5", "候補6", "候補7"])
    }
    @Test func whatTheUserKeptIsOfferedThoughDoubted() async throws {
        let all = try candidates(doubted: [1, 2, 3])
        let h = try fixture(all)
        try await h.store.setRule(CandidateRule(key: all[1].key, kind: .boost, weight: 1))
        await h.store.learn([CandidateStatistics(key: all[2].key, positiveCount: 1)])
        h.type("soshiki"); await h.session.waitForIdle()
        #expect(surfaces(h).contains("候補2") && surfaces(h).contains("候補3") && !surfaces(h).contains("候補4"))
    }
    @Test func aProtectedFieldStillConvertsEverything() async throws {
        let all = try candidates(doubted: [1, 2])
        let h = try fixture(all); h.client.secureInput = true
        h.type("soshiki"); await h.session.waitForIdle()
        #expect(h.presenter.shows == 0)
        h.press(49); await h.session.waitForIdle()
        #expect(h.session.selecting && words(h) == all.map(\.key.surface))
    }

    @Test func registeredSpecialAndCorrectedCandidatesStay() throws {
        let reading = "そしき"
        func made(_ surface: String, rank: Int, doubted: Bool = true, corrected: CandidateKey? = nil) throws -> Candidate {
            Candidate(key: try CandidateKey(reading: reading, surface: surface), span: TextSpan(count: 3), engineRank: rank, corrected: corrected, doubted: doubted)
        }
        let list = [try made("候補1", rank: 0), try made("登録語", rank: 1), try made("直し", rank: 2, corrected: try CandidateKey(reading: "そしき", surface: "直し")),
                    try made("候補4", rank: 3), try made("候補5", rank: 4, doubted: false), try made("候補6", rank: 5), try made("候補7", rank: 6),
                    try made("候補8", rank: 7, doubted: false), try made("候補9", rank: 8, doubted: false)]
        let snapshot = PolicySnapshot(dictionary: [DictionaryEntry(key: try CandidateKey(reading: reading, surface: "登録語"))])
        #expect(ConversionService.suggestions(list, snapshot: snapshot).map(\.key.surface) == ["候補1", "登録語", "直し", "候補5", "候補8"])
        let plain = list.map { Candidate(key: $0.key, span: $0.span, engineRank: $0.engineRank) }
        #expect(ConversionService.suggestions(plain, snapshot: snapshot) == plain)
    }
    @Test func theEngineSaysWhichPlacesItDoubts() throws {
        let request = try WorkerRequest.candidates(reading: "そしき", limit: 5)
        let data = Data(#"{"surfaces":["組織","祖式","素子木"],"doubted":[0,2,9]}"#.utf8)
        let found = try WorkerResponse.decoded(data, for: request).candidates(reading: "そしき")
        #expect(found.map(\.doubted) == [false, false, true])
        let older = try WorkerResponse.decoded(Data(#"{"surfaces":["組織","祖式"]}"#.utf8), for: request).candidates(reading: "そしき")
        #expect(older.allSatisfy { !$0.doubted })
    }
}
