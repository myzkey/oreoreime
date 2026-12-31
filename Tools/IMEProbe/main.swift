import Foundation
import Domain
import Application
import Infrastructure
import ProcessEngine

if CommandLine.arguments.contains("--engine-worker") {
    try EngineAdapter.runWorker()
} else {
    let temp = FileManager.default.temporaryDirectory.appendingPathComponent("oreoreime-probe-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: temp) }
    let store = try SQLiteStore(url: temp.appendingPathComponent("probe.sqlite3"))
    let engine = EngineAdapter()
    let service = ConversionService(engine: engine, store: store, privacy: .ordinary)
    let reading = CommandLine.arguments.dropFirst().first ?? "そしき"
    let start = ContinuousClock.now
    let result = try await service.convert(reading)
    print("Candidates: \(result.candidates.prefix(9).map(\.key.surface).joined(separator: ", "))")
    print("Cold conversion: \(start.duration(to: .now))")
    var durations: [Double] = []
    for _ in 0..<20 {
        let start = ContinuousClock.now
        _ = try await service.convert(reading)
        let duration = start.duration(to: .now).components
        durations.append(Double(duration.seconds) * 1000 + Double(duration.attoseconds) / 1e15)
    }
    print("Warm p95 (20 requests): \(durations.sorted()[18]) ms")
    let blocked = try CandidateKey(reading: reading, surface: "姐式")
    try await store.saveEntry(DictionaryEntry(key: blocked))
    let beforeBlock = try await service.convert(reading)
    precondition(beforeBlock.candidates.contains { $0.key == blocked })
    try await store.setRule(CandidateRule(key: blocked, kind: .block))
    let filtered = try await service.convert(reading)
    precondition(!filtered.candidates.contains { $0.key == blocked })
    print("Dictionary merge and exact-match block contract: passed")
    if let organization = filtered.candidates.first(where: { $0.key.surface == "組織" }) {
        try await store.setRule(CandidateRule(key: organization.key, kind: .pin))
        let pinned = try await service.convert(reading)
        precondition(pinned.candidates.first?.key == organization.key)
        print("Pin contract: passed")
    }
    await engine.shutdown(); await store.close()
    let reopened = try SQLiteStore(url: temp.appendingPathComponent("probe.sqlite3"))
    let restored = await reopened.snapshot()
    precondition(restored.isBlocked(blocked))
    print("Database reopen contract: passed")
    await reopened.close()
}
