import Foundation
import Testing
import Domain
import Application
import Infrastructure

@Suite("確定履歴からの個人学習") struct PersonalLearningTests {
    @Test @MainActor func confirmedSpellingSurvivesRestartAndMissingEngineCandidate() async throws {
        try await withTestStore { store, url in
            let remembered = try testKey("自分の組織")
            try await store.setLearning(enabled: true, applications: ["test.allowed"], useSaved: true)
            for _ in 0..<4 {
                try await store.recordConfirmation(remembered, application: "test.allowed", secure: false)
            }
            let snapshot = await store.snapshot()
            #expect(snapshot.dictionary.isEmpty && snapshot.rules.isEmpty)
            let reopened = try SQLiteStore(url: url)
            let engineCandidates = try sessionCandidates(9)
            let engine = ScriptedEngine([engineCandidates])
            let result = try await ConversionService(engine: engine, store: reopened).convert("ソシキ")
            #expect(result.candidates.first?.key == remembered)
            #expect(result.candidates.first?.span == TextSpan(count: 3))
            #expect(result.candidates.first?.isDictionary == false)
            #expect(await reopened.snapshot().statistics[remembered]?.positiveCount == 4)
            await reopened.close()
        }
    }

    @Test @MainActor func useSavedSwitchAndResetRemoveThePersonalEffect() async throws {
        try await withTestStore { store, _ in
            let key = try testKey("自分の組織")
            try await store.setLearning(enabled: true, applications: ["test.allowed"], useSaved: true)
            for _ in 0..<4 { try await store.recordConfirmation(key, application: "test.allowed", secure: false) }
            let pool = try sessionCandidates(9)
            let service = ConversionService(engine: ScriptedEngine([pool]), store: store)
            try await store.setLearning(enabled: false, applications: [], useSaved: false)
            #expect(try await service.convert("そしき").candidates == pool)
            try await store.setLearning(enabled: false, applications: [], useSaved: true)
            #expect(try await service.convert("そしき").candidates.first?.key == key)
            try await store.resetStatistics()
            #expect(try await service.convert("そしき").candidates == pool)
        }
    }

    @Test func historyUsesExactReadingAndCannotBypassBlocksOrPins() async throws {
        let remembered = try testKey("記憶した語"), otherReading = try testKey("別の読み", reading: "まあじ")
        let pinned = try testCandidate("固定", rank: 8)
        let stats = Dictionary(uniqueKeysWithValues: [remembered, otherReading].map { ($0, CandidateStatistics(key: $0, positiveCount: 100)) })
        let rules = [remembered: try CandidateRule(key: remembered, kind: .block), pinned.key: try CandidateRule(key: pinned.key, kind: .pin)]
        let pool = try sessionCandidates(8) + [pinned]
        let result = try await ConversionService(engine: ScriptedEngine([pool]),
            store: MemoryPolicyStore(PolicySnapshot(rules: rules, statistics: stats))).convert("そしき")
        #expect(result.candidates.first?.key == pinned.key)
        #expect(!result.candidates.contains { $0.key == remembered || $0.key == otherReading })
    }

    @Test func learnedSpellingIsDeduplicatedAndDefaultExclusionsStillWin() async throws {
        let learned = try testCandidate("記憶した語", rank: 20)
        let stats = [learned.key: CandidateStatistics(key: learned.key, positiveCount: 4)]
        let result = try await ConversionService(engine: ScriptedEngine([try sessionCandidates(8) + [learned]]),
            store: MemoryPolicyStore(PolicySnapshot(statistics: stats))).convert("そしき")
        #expect(result.candidates.first == learned)
        #expect(result.candidates.filter { $0.key == learned.key }.count == 1)
        let excluded = try CandidateKey(reading: "でーた", surface: "デー他")
        let snapshot = PolicySnapshot(statistics: [excluded: CandidateStatistics(key: excluded, positiveCount: 1000)])
        let filtered = try await ConversionService(engine: ScriptedEngine(), store: MemoryPolicyStore(snapshot)).convert("でーた")
        #expect(filtered.candidates.isEmpty)
    }

    @Test func oneConfirmationDoesNotImmediatelyReplaceTheEngineHead() throws {
        let first = try testCandidate("通常"), far = try testCandidate("選んだ語", rank: 20)
        let snapshot = PolicySnapshot(statistics: [far.key: CandidateStatistics(key: far.key, positiveCount: 1)])
        #expect(RankingPolicy.rank([first, far], snapshot: snapshot).first == first)
    }

    @Test func frequentChoiceCanOvertakeAnAlreadyLearnedHeadAfterBonusSaturates() throws {
        let first = try testCandidate("以前の選択"), preferred = try testCandidate("今の選択", rank: 20)
        let snapshot = PolicySnapshot(statistics: [first.key: CandidateStatistics(key: first.key, positiveCount: 100),
            preferred.key: CandidateStatistics(key: preferred.key, positiveCount: 101)])
        #expect(RankingPolicy.rank([first, preferred], snapshot: snapshot).first == preferred)
        var disabled = snapshot
        disabled.useLearning = false
        #expect(RankingPolicy.rank([first, preferred], snapshot: disabled).first == first)
    }

    @Test func confirmingTheHeadDoesNotDemoteItBelowUnlearnedEngineAlternatives() throws {
        let first = try testCandidate("確定した先頭"), second = try testCandidate("次点", rank: 1)
        let snapshot = PolicySnapshot(statistics: [first.key: CandidateStatistics(key: first.key, positiveCount: 1)])
        #expect(RankingPolicy.rank([first, second], snapshot: snapshot).first == first)
    }
}
