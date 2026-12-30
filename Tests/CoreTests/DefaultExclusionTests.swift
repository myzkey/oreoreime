import Foundation
import Testing
import Domain
import Application
import Infrastructure

@Suite("標準の候補除外") struct DefaultExclusionTests {
    @Test(arguments: [
        ("でーた", "デー他"), ("データ", "デー他"),
        ("でーたをほぞん", "デー他を保存"),
        ("このでーたべーす", "このデー他ベース")
    ]) func reportedSpellingIsExcludedWithoutPersonalRules(reading: String, surface: String) throws {
        let candidate = try testCandidate(surface, reading: reading, count: reading.count)
        let policy = PolicySnapshot(statistics: [candidate.key: CandidateStatistics(key: candidate.key, positiveCount: 1_000_000)])
        #expect(policy.rules.isEmpty && policy.isBlocked(candidate.key))
        #expect(RankingPolicy.rank([candidate], snapshot: policy).isEmpty)
    }

    @Test(arguments: [
        ("でーた", "データ"), ("でーた", "data"), ("でーた", "でーた"),
        ("でーたをほぞん", "データを保存"), ("でーたべーす", "データベース"),
        ("でーほか", "デー他"), ("デー他", "デー他"),
        ("うぇぶかいぎ", "Web会議"), ("ふーりえへんかん", "フーリエ変換")
    ]) func legitimateMixedScriptAndLiteralSpellingsRemain(reading: String, surface: String) throws {
        let candidate = try testCandidate(surface, reading: reading, count: reading.count)
        #expect(!PolicySnapshot().isBlocked(candidate.key))
        #expect(RankingPolicy.rank([candidate], snapshot: PolicySnapshot()) == [candidate])
    }

    @Test func reportedSpellingsRemainWhenExplicitlyQuotedInAValidSentence() throws {
        let examples = [
            ("でーたに「デー他」とひょうじされる", "データに「デー他」と表示される"),
            ("「でーた」が「デー他」とひょうじされた", "「データ」が「デー他」と表示された")
        ]
        for (reading, surface) in examples {
            let key = try CandidateKey(reading: reading, surface: surface)
            #expect(!PolicySnapshot().isBlocked(key))
            let explicit = try CandidateRule(key: key, kind: .block)
            #expect(PolicySnapshot(rules: [key: explicit]).isBlocked(key))
        }
    }

    @Test func explicitPersonalChoiceCanOverrideDefaultFragments() throws {
        let key = try testKey("デー他", reading: "でーた")
        let phrase = try testKey("デー他を保存", reading: "でーたをほぞん")
        for rule in [try CandidateRule(key: key, kind: .pin), try CandidateRule(key: key, kind: .block, enabled: false)] {
            let policy = PolicySnapshot(rules: [key: rule])
            #expect(!policy.isBlocked(key) && !policy.isBlocked(phrase))
        }
        let dictionary = [DictionaryEntry(key: key)]
        #expect(!PolicySnapshot(dictionary: dictionary).isBlocked(phrase))
        let block = try CandidateRule(key: key, kind: .block)
        #expect(PolicySnapshot(rules: [key: block], dictionary: dictionary).isBlocked(key))
        var disabledPin = try CandidateRule(key: key, kind: .pin); disabledPin.enabled = false
        #expect(PolicySnapshot(rules: [key: disabledPin]).isBlocked(phrase))
        let allow = try CandidateRule(key: key, kind: .block, enabled: false)
        let phraseBlock = try CandidateRule(key: phrase, kind: .block)
        #expect(PolicySnapshot(rules: [key: allow, phrase: phraseBlock]).isBlocked(phrase))
    }

    @Test @MainActor func conversionFiltersTheSharedDefaultAndReplenishesCandidates() async throws {
        try await withTestStore { store, _ in
            let bad = try testCandidate("デー他", reading: "でーた", count: 3)
            let good = try testCandidate("データ", reading: "でーた", rank: 1, count: 3)
            let engine = ScriptedEngine([[bad], [bad, good]])
            let result = try await ConversionService(engine: engine, store: store).convert("データ")
            #expect(result.candidates == [good])
            #expect(await engine.calls.map(\.limit) == [30, 60, 100])
            #expect(await store.snapshot().rules.isEmpty)
        }
    }

    @Test @MainActor func defaultOverridesPersistWithoutSeedingPersonalRulesOrLearningBadCandidates() async throws {
        try await withTestStore { store, url in
            let key = try testKey("デー他", reading: "でーた")
            #expect(await store.snapshot().isBlocked(key))
            #expect(await store.snapshot().rules.isEmpty)
            try await store.setLearning(enabled: true, applications: ["test.allowed"], useSaved: true)
            try await store.recordConfirmation(key, application: "test.allowed", secure: false)
            #expect(await store.snapshot().statistics.isEmpty)
            try await store.setRule(CandidateRule(key: key, kind: .block, enabled: false))
            await store.close()
            let reopened = try SQLiteStore(url: url)
            #expect(await reopened.snapshot().rules.count == 1)
            #expect(!(await reopened.snapshot()).isBlocked(key))
            let saved = try #require(await reopened.snapshot().rules[key])
            try await reopened.removeRule(saved.id)
            #expect(await reopened.snapshot().rules.isEmpty)
            #expect(await reopened.snapshot().isBlocked(key))
            await reopened.close()
        }
    }

    @Test func frozenAcceptedSpellingsAreNeverRemovedByTheDefaultList() throws {
        struct Item: Decodable { let id: String; let reading: String; let accepted: [String] }
        let folder = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Fixtures")
        let policy = PolicySnapshot()
        for file in ["quality-corpus.json", "context-regression.json", "native-scenarios-development.json", "native-scenarios-validation.json", "anthy-corpus-1.json", "suggestion-positive-v1.json", "suggestion-accepted-variants-v1.json"] {
            let items = try JSONDecoder().decode([Item].self, from: Data(contentsOf: folder.appendingPathComponent(file)))
            for item in items {
                for surface in item.accepted {
                    let key = try CandidateKey(reading: item.reading, surface: surface)
                    #expect(!policy.isBlocked(key), "\(file): \(item.id) accepted spelling \(surface) was excluded")
                }
            }
        }
    }

    @Test func theListIsTheReviewedTable() throws {
        let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let rows = try String(contentsOf: root.appendingPathComponent("Data/default-candidate-exclusions.tsv"), encoding: .utf8).split(separator: "\n").dropFirst()
        #expect(DefaultCandidateExclusions.entries.map { [$0.id, $0.key.reading, $0.key.surface, $0.match == .exact ? "exact" : "contains", $0.reason, $0.source, $0.scope.rawValue].joined(separator: "\t") } == rows.map(String.init))
        #expect(Set(DefaultCandidateExclusions.entries.map(\.key)).count == rows.count)
    }

    @Test @MainActor func exactExclusionsAreReplacedAndMayLeaveNothing() async throws {
        let entry = try #require(DefaultCandidateExclusions.entries.first { $0.match == .exact })
        let reading = entry.key.reading, bad = try testCandidate(entry.key.surface, reading: reading, count: reading.count)
        let more = try (1...12).map { try testCandidate("候補\($0)", reading: reading, rank: $0, count: reading.count) }
        try await withTestStore { store, _ in
            let short = ScriptedEngine([[bad] + more.prefix(3), [bad] + more])
            let replaced = try await ConversionService(engine: short, store: store).convert(reading).candidates
            #expect(replaced == more)
            #expect(await short.calls.map(\.limit) == [30, 60])
            let nothing = ScriptedEngine([[bad], [bad], [bad]])
            let left = try await ConversionService(engine: nothing, store: store).convert(reading).candidates
            #expect(left.isEmpty)
            // Only this one spelling: what contains it stays.
            let longer = try CandidateKey(reading: reading + "を", surface: entry.key.surface + "を")
            #expect(!PolicySnapshot().isBlocked(longer))
        }
    }

    @Test func everyDefaultPreservesItsLiteralQuotationAndAnExplicitPersonalRegistration() throws {
        for entry in DefaultCandidateExclusions.entries {
            let quoted = try CandidateKey(reading: "「"+entry.key.reading+"」が「"+entry.key.surface+"」とひょうじされた", surface: "「"+entry.key.reading+"」が「"+entry.key.surface+"」と表示された")
            #expect(!PolicySnapshot().isBlocked(quoted), "Literal quote for \(entry.id) was removed")
            #expect(PolicySnapshot().isBlocked(entry.key), "Default \(entry.id) is ineffective")
            #expect(!PolicySnapshot(dictionary: [DictionaryEntry(key: entry.key)]).isBlocked(entry.key))
            let allow = try CandidateRule(key: entry.key, kind: .block, enabled: false)
            #expect(!PolicySnapshot(rules: [entry.key: allow]).isBlocked(entry.key))
        }
    }
}
