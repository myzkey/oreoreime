import Foundation
import Testing
import Domain
import Application
import Infrastructure
import ProcessEngine

@Suite("変換サービス・エンジン境界") struct ConversionContractTests {
    @Test(arguments: [(0, [30, 60]), (1, [30, 60]), (8, [30, 60]), (9, [30]), (10, [30])])
    func usableCandidateThresholdIsExactlyNine(count: Int, expectedLimits: [Int]) async throws {
        let first = try sessionCandidates(count), second = try sessionCandidates(9, prefix: "追加")
        let engine = ScriptedEngine([first, second])
        let result = try await ConversionService(engine: engine, store: MemoryPolicyStore()).convert("そしき")
        #expect(await engine.calls.map(\.limit) == expectedLimits)
        #expect(result.candidates == (expectedLimits.count == 1 ? first : second))
    }

    @Test func dictionaryAndEngineDuplicatesDoNotFillTheNinthSlot() async throws {
        let pool = try sessionCandidates(9)
        let dictionary = pool.prefix(8).map { DictionaryEntry(key: $0.key) }
        let engine = ScriptedEngine([[pool[0]], [pool[0], pool[8]]])
        let result = try await ConversionService(engine: engine, store: MemoryPolicyStore(PolicySnapshot(dictionary: dictionary))).convert("そしき")
        #expect(await engine.calls.map(\.limit) == [30, 60])
        #expect(result.candidates.count == 9 && result.candidates.contains(pool[0].registered("")))
        #expect(result.candidates.filter { $0.key == pool[0].key }.count == 1)
    }
    @Test(arguments: [("ソシキ", "そしき"), ("マージ", "まーじ"), ("コーヒー", "こーひー")])
    func normalizesBeforeCallingEngine(input: String, expected: String) async throws {
        let engine = ScriptedEngine(), store = MemoryPolicyStore(PolicySnapshot(revision: 42))
        let result = try await ConversionService(engine: engine, store: store).convert(input)
        #expect(await engine.calls == [30, 60, 100].map { ScriptedEngine.Call(reading: expected, limit: $0) })
        #expect(result.policyRevision == 42 && result.candidates.isEmpty)
        #expect(await store.reads == 1)
    }

    @Test func emptyInputDoesNotReachStoreOrEngine() async {
        let engine = ScriptedEngine(), store = MemoryPolicyStore()
        await #expect(throws: ValidationError.self) { try await ConversionService(engine: engine, store: store).convert("") }
        #expect(await engine.calls.isEmpty)
        #expect(await store.reads == 0)
    }

    @Test(arguments: [0, 1, 2]) func stopsAsSoonAsNineUsableCandidatesExist(batch: Int) async throws {
        let nine = try (0..<9).map { try testCandidate("候補\($0)", rank: $0) }
        let engine = ScriptedEngine(Array(repeating: [], count: batch) + [nine])
        let result = try await ConversionService(engine: engine, store: MemoryPolicyStore()).convert("そしき")
        #expect(result.candidates == nine)
        #expect(await engine.calls.map(\.limit) == Array([30, 60, 100].prefix(batch + 1)))
    }

    @Test func topUpCountsUsableDistinctCandidatesAfterBlocking() async throws {
        let blocked = try testCandidate("除外")
        let good = try (0..<9).map { try testCandidate("候補\($0)", rank: $0 + 1) }
        let rule = try CandidateRule(key: blocked.key, kind: .block)
        let engine = ScriptedEngine([[blocked] + Array(repeating: good[0], count: 30), [blocked] + good])
        let result = try await ConversionService(engine: engine, store: MemoryPolicyStore(PolicySnapshot(rules: [rule.key: rule]))).convert("そしき")
        #expect(result.candidates == good)
        #expect(await engine.calls.map(\.limit) == [30, 60])
    }

    @Test func dictionaryUsesExactNormalizedReadingAndCountsTowardNine() async throws {
        let entries = try (0..<9).map { DictionaryEntry(key: try testKey("辞書\($0)", reading: "まーじ")) }
        let other = DictionaryEntry(key: try testKey("別の読み", reading: "まあじ"))
        let engine = ScriptedEngine()
        let result = try await ConversionService(engine: engine, store: MemoryPolicyStore(PolicySnapshot(dictionary: entries + [other]))).convert("マージ")
        #expect(Set(result.candidates.map(\.key)) == Set(entries.map(\.key)))
        #expect(result.candidates.allSatisfy { $0.isDictionary && $0.span == TextSpan(count: 3) })
        #expect(await engine.calls.count == 1)
    }

    @Test func finalBatchReplacesEarlierPoolAndReturnsFewerThanNine() async throws {
        let old = try testCandidate("前回"), current = try testCandidate("今回")
        let engine = ScriptedEngine([[old], [old], [current]])
        let result = try await ConversionService(engine: engine, store: MemoryPolicyStore()).convert("そしき")
        #expect(result.candidates == [current])
        #expect(await engine.calls.map(\.limit) == [30, 60, 100])
    }

    @Test func engineFailureIsPropagatedWithoutReturningPartialResults() async {
        let engine = ScriptedEngine(fail: true)
        await #expect(throws: TestFailure.self) { try await ConversionService(engine: engine, store: MemoryPolicyStore()).convert("そしき") }
        #expect(await engine.calls.count == 1)
    }

    @Test func storeFailureDoesNotCallEngine() async {
        let engine = ScriptedEngine()
        await #expect(throws: TestFailure.self) { try await ConversionService(engine: engine, store: MemoryPolicyStore(fail: true)).convert("そしき") }
        #expect(await engine.calls.isEmpty)
    }

    @Test(.timeLimit(.minutes(1))) func inFlightResultCarriesOriginalPolicyRevision() async throws {
        let engine = SuspendedEngine(), store = MemoryPolicyStore(PolicySnapshot(revision: 7))
        let nine = try (0..<9).map { try testCandidate("候補\($0)", rank: $0) }
        let service = ConversionService(engine: engine, store: store)
        let request = Task { try await service.convert("そしき") }
        await engine.waitUntilStarted()
        try await store.setRule(CandidateRule(key: nine[0].key, kind: .block))
        await engine.complete(nine)
        let result = try await request.value
        let current = try await store.snapshot()
        #expect(result.policyRevision == 7 && current.revision == 8)
        #expect(result.candidates.contains(nine[0]))
        #expect(current.isBlocked(nine[0].key))
        // The IMK controller must reject this old snapshot; this service test
        // deliberately does not claim that actual client routing was tested.
    }

    @Test func oversizedReadingIsRejectedBeforeWorkerLaunch() async {
        let engine = EngineAdapter(executable: URL(fileURLWithPath: "/nonexistent/oreoreime-test-worker"))
        do {
            _ = try await engine.candidates(reading: String(repeating: "あ", count: 257), limit: 30)
            Issue.record("257-character reading must fail")
        } catch EngineError.inputTooLong { }
        catch { Issue.record("Input limit must be checked before starting a worker: \(error)") }
        await engine.shutdown()
    }

    @Test func missingWorkerFailsWithoutPoisoningLaterAttempts() async {
        let engine = EngineAdapter(executable: URL(fileURLWithPath: "/nonexistent/oreoreime-test-worker"))
        for _ in 0..<2 {
            await #expect(throws: (any Error).self) { try await engine.candidates(reading: "そしき", limit: 30) }
        }
        await engine.shutdown()
    }
}
