import Foundation
import Darwin
import Domain
import Application
import Infrastructure
import Session

private struct Measurement: Codable {
    let id: String; let milliseconds: Double; let budget: Double?; let passed: Bool; let scope: String
}
@MainActor private final class PerformanceClient: SessionClient {
    var applicationIdentifier: String? { nil }
    var secureInput: Bool { false }
    var caret: CGRect? { nil }
    var confirmations = 0
    func setMarkedText(_ text: String, cursorUTF16: Int) {}
    func insertText(_ text: String) { confirmations += 1 }
}
@MainActor private final class PerformancePresenter: CandidatePresenting {
    var onChoose: ((Int) -> Void)?; var onPage: ((Int) -> Void)?
    var onRule: ((Candidate.ID, RuleKind) -> Void)?
    var onUndo: (() -> Void)?
    func setUndoAvailable(_ available: Bool) {}
    func show(candidates: [Candidate], selected: Int, reading: String, caret: CGRect?, message: String?) {}
    func hide() {}
    func selectionMatches(_ index: Int) -> Bool { false }
    func selectLineIndex(_ line: Int) -> Int? { nil }
}
private actor HistoryPerformanceStore: PolicySnapshotReading {
    let value: PolicySnapshot
    init(_ value: PolicySnapshot) { self.value = value }
    func snapshot() async throws -> PolicySnapshot { value }
}
private struct HistoryPerformanceEngine: ConversionEngine {
    let pools: [String: [Candidate]]
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) async throws -> [Candidate] {
        Array((pools[reading] ?? []).prefix(limit))
    }
}

@MainActor func runPerformanceChecks(output: URL) async throws -> Bool {
    let directory = FileManager.default.temporaryDirectory.appendingPathComponent("oreoreime-performance-\(UUID())")
    let store = try SQLiteStore(url: directory.appendingPathComponent("test.sqlite3")), engine = try selectedEngine()
    do {
        var records: [Measurement] = []
        func p95(_ samples: [Double]) -> Double { samples.sorted()[Int(ceil(Double(samples.count) * 0.95)) - 1] }
        var rules: [CandidateKey: CandidateRule] = [:]
        for i in 0..<10_000 {
            let key = try CandidateKey(reading: "そしき", surface: "候補\(i)")
            rules[key] = try CandidateRule(key: key, kind: .boost, weight: 1)
        }
        let policy = PolicySnapshot(rules: rules)
        let pool = try (0..<100).map { Candidate(key: try CandidateKey(reading: "そしき", surface: "候補\($0)"), span: TextSpan(count: 3), engineRank: $0) }
        var samples: [Double] = []
        for _ in 0..<200 {
            let start = ContinuousClock.now
            let result = RankingPolicy.rank(pool, snapshot: policy)
            let time = milliseconds(start)
            guard result.count == 100 else { throw CocoaError(.coderInvalidValue) }
            samples.append(time)
        }
        records.append(Measurement(id: "PERF01", milliseconds: p95(samples), budget: 2, passed: p95(samples) <= 2, scope: "Ranking 100 candidates / 10,000 rules, 200 requests, p95"))
        let composer: any CompositionEditing = RomanComposer()
        let client = PerformanceClient(), session = InputSession(composer: composer, engine: engine, store: store, presenter: PerformancePresenter())
        session.activate(client); samples = []
        for _ in 0..<1000 {
            for event in [InputKey(0, text: "s"), InputKey(0, text: "o"), InputKey(36)] {
                let start = ContinuousClock.now
                let handled = session.handle(event, client: client)
                let time = milliseconds(start)
                guard handled else { throw CocoaError(.coderInvalidValue) }
                samples.append(time)
            }
        }
        guard client.confirmations == 1000 else { throw CocoaError(.coderInvalidValue) }
        records.append(Measurement(id: "PERF02", milliseconds: p95(samples), budget: 5, passed: p95(samples) <= 5, scope: "Production session synchronous key handler, 3,000 events; fake client, excludes IMK delivery/drawing"))
        let service = ConversionService(engine: engine, store: store, privacy: .ordinary), start = ContinuousClock.now
        let cold = try await service.convert("そしき")
        guard cold.candidates.contains(where: { $0.key.surface == "組織" }) else { throw CocoaError(.coderInvalidValue) }
        records.append(Measurement(id: "PERF03", milliseconds: milliseconds(start), budget: nil, passed: true, scope: "Cold engine/service request including worker launch, informational"))
        samples = []
        for _ in 0..<100 {
            let start = ContinuousClock.now, result = try await service.convert("そしき")
            let time = milliseconds(start)
            guard result.candidates.contains(where: { $0.key.surface == "組織" }) else { throw CocoaError(.coderInvalidValue) }
            samples.append(time)
        }
        records.append(Measurement(id: "PERF04", milliseconds: p95(samples), budget: 50, passed: p95(samples) <= 50, scope: "Repeated reading answered from the worker cache, 100 requests; does not measure search or UI drawing"))
        // Distinct readings miss the worker cache. Informational: timings depend on the machine and engine configuration.
        struct Sentence: Decodable { let reading: String }
        let sentences = try JSONDecoder().decode([Sentence].self,
            from: Data(contentsOf: URL(fileURLWithPath: "Tests/Fixtures/context-regression.json"))).map(\.reading)
        func uncached(_ readings: [String]) async throws -> [Double] {
            var times: [Double] = []
            for reading in readings {
                let start = ContinuousClock.now
                let result = try await service.convert(reading)
                times.append(milliseconds(start))
                guard !result.candidates.isEmpty else { throw CocoaError(.coderInvalidValue) }
            }
            return times
        }
        samples = try await uncached(sentences)
        records.append(Measurement(id: "PERF06", milliseconds: p95(samples), budget: nil, passed: true,
            scope: "Uncached whole sentences, \(samples.count) distinct requests, p95, informational"))
        var seen = Set(sentences)
        let prefixes = sentences.prefix(12).flatMap { sentence in (1..<sentence.count).map { String(sentence.prefix($0)) } }
            .filter { seen.insert($0).inserted }
        samples = try await uncached(prefixes)
        records.append(Measurement(id: "PERF07", milliseconds: p95(samples), budget: nil, passed: true,
            scope: "Uncached typing prefixes, \(samples.count) distinct requests, p95, informational"))
        var statistics: [CandidateKey: CandidateStatistics] = [:]
        for i in 0..<10_000 {
            let key = try CandidateKey(reading: "よみ\(i)", surface: "学習語\(i)")
            statistics[key] = CandidateStatistics(key: key, positiveCount: 4)
        }
        var pools: [String: [Candidate]] = [:]
        for i in 0..<20 {
            let reading = "よみ\(i)"
            pools[reading] = try (0..<100).map { rank in
                Candidate(key: try CandidateKey(reading: reading, surface: "通常候補\(rank)"),
                    span: TextSpan(count: reading.count), engineRank: rank)
            }
        }
        let historyService = ConversionService(engine: HistoryPerformanceEngine(pools: pools),
            store: HistoryPerformanceStore(PolicySnapshot(statistics: statistics)), privacy: .ordinary)
        samples = []
        for i in 0..<200 {
            let start = ContinuousClock.now
            let result = try await historyService.convert("よみ\(i % 20)")
            samples.append(milliseconds(start))
            guard result.candidates.first?.key.surface == "学習語\(i % 20)" else { throw CocoaError(.coderInvalidValue) }
        }
        records.append(Measurement(id: "PERF05", milliseconds: p95(samples), budget: 5, passed: p95(samples) <= 5,
            scope: "10,000 synthetic history entries / 200 mixed requests, lookup + merge + ranking; fixed candidate provider, excludes DB writes/worker/IMK"))
        var usage = rusage(); getrusage(RUSAGE_SELF, &usage)
        let encoder = JSONEncoder(); encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        struct Report: Codable {
            let os: String; let architecture: String; let processPeakResidentBytes: Int; let memoryScope: String; let measurements: [Measurement]
        }
        let report = Report(os: ProcessInfo.processInfo.operatingSystemVersionString, architecture: "\(MemoryLayout<Int>.size * 8)-bit", processPeakResidentBytes: Int(usage.ru_maxrss),
            memoryScope: "Test process only; engine worker resident memory and end-to-end IMK memory limit are not measured", measurements: records)
        try encoder.encode(report).write(to: output, options: .atomic)
        for record in records { print("\(record.passed ? "PASS" : "FAIL") \(record.id): \(record.milliseconds) ms; \(record.scope)") }
        await engine.shutdown(); await store.close(); try FileManager.default.removeItem(at: directory)
        return records.allSatisfy(\.passed)
    } catch { await engine.shutdown(); await store.close(); try? FileManager.default.removeItem(at: directory); throw error }
}
