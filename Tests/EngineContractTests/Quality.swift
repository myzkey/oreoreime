import Foundation
import Infrastructure
import CryptoKit

private struct QualityCase: Codable, Equatable {
    let id: String
    let category: String
    let reading: String
    let accepted: [String]
    let family: String?
}
private struct QualityResult: Codable {
    let item: QualityCase
    let candidates: [String]
    let milliseconds: Double?
    var rank: Int? { candidates.firstIndex(where: item.accepted.contains).map { $0 + 1 } }
}
private struct QualityReport: Codable {
    let corpus: [QualityCase]
    let results: [QualityResult]
    let top1: Int
    let top10: Int
    let top100: Int
    let regressions: [String]
    let passed: Bool
    let engine: String?
    let corpusSHA256: String?
    let dictionaryManifestSHA256: String?
    let engineSourceSHA256: String?
    let p50Milliseconds: Double?
    let p95Milliseconds: Double?
    let maximumMilliseconds: Double?
    let configuration: [String: Int]?
    let contextModelSHA256: String?
    let contextManifestSHA256: String?
    let contextTrainerSHA256: String?
}

// Keep authored answers fixed; explicitly record a run or compare an existing run.
// Comparison checks both aggregate top-1 and every formerly successful top-10 case.
func runQualityChecks() async throws -> Bool {
    let args = CommandLine.arguments
    func path(_ flag: String) throws -> URL {
        guard let i = args.firstIndex(of: flag), args.indices.contains(i + 1) else { throw CocoaError(.fileReadInvalidFileName) }
        return URL(fileURLWithPath: args[i + 1])
    }
    // Recording is an explicit operation; a missing comparison must not look
    // like a successful regression check. Never overwrite the reference in CI.
    guard args.contains("--baseline") != args.contains("--record-baseline") else {
        throw CocoaError(.fileReadInvalidFileName)
    }
    let output = try path("--output").standardizedFileURL.resolvingSymlinksInPath()
    let corpusPath = try path("--corpus").standardizedFileURL.resolvingSymlinksInPath()
    guard output != corpusPath else { throw CocoaError(.fileWriteInvalidFileName) }
    if args.contains("--baseline") {
        guard output != (try path("--baseline").standardizedFileURL.resolvingSymlinksInPath()) else {
            throw CocoaError(.fileWriteInvalidFileName)
        }
    } else if FileManager.default.fileExists(atPath: output.path) {
        throw CocoaError(.fileWriteFileExists)
    }
    let corpus = try JSONDecoder().decode([QualityCase].self, from: Data(contentsOf: path("--corpus")))
    guard !corpus.isEmpty, Set(corpus.map(\.id)).count == corpus.count,
          corpus.allSatisfy({ !$0.reading.isEmpty && !$0.accepted.isEmpty && $0.accepted.allSatisfy { !$0.isEmpty } }) else {
        throw CocoaError(.fileReadCorruptFile)
    }
    let engine = try selectedEngine()
    var results: [QualityResult] = []
    do {
        for item in corpus {
            let start = ContinuousClock.now
            let candidates = try await engine.candidates(reading: item.reading, limit: 100)
            let time = milliseconds(start)
            results.append(QualityResult(item: item, candidates: candidates.map(\.key.surface), milliseconds: time))
            if results.count % 100 == 0 { print("Quality progress: \(results.count)/\(corpus.count)") }
        }
    } catch { await engine.shutdown(); throw error }
    await engine.shutdown()
    let top1 = results.filter { $0.rank == 1 }.count
    let top10 = results.filter { ($0.rank ?? 101) <= 10 }.count
    let top100 = results.filter { $0.rank != nil }.count
    var regressions: [String] = []
    if args.contains("--baseline") {
        let baseline = try JSONDecoder().decode(QualityReport.self, from: Data(contentsOf: path("--baseline")))
        guard baseline.corpus == corpus, baseline.results.map(\.item) == corpus else { throw CocoaError(.fileReadCorruptFile) }
        if top1 < baseline.top1 { regressions.append("aggregate top1: \(top1) < \(baseline.top1)") }
        if top10 < baseline.top10 { regressions.append("aggregate top10: \(top10) < \(baseline.top10)") }
        for (old, new) in zip(baseline.results, results) {
            if (old.rank ?? 101) <= 10 && (new.rank ?? 101) > 10 { regressions.append("\(new.item.id): lost top10") }
            if old.rank != nil && new.rank == nil { regressions.append("\(new.item.id): lost top100") }
        }
        for category in Set(corpus.map(\.category)).sorted() {
            let old = baseline.results.filter { $0.item.category == category }
            let new = results.filter { $0.item.category == category }
            for limit in [1, 10] {
                let oldCount = old.filter { ($0.rank ?? 101) <= limit }.count
                let newCount = new.filter { ($0.rank ?? 101) <= limit }.count
                if newCount < oldCount { regressions.append("\(category) top\(limit): \(newCount) < \(oldCount)") }
            }
        }
    }
    func sha256(_ url: URL) throws -> String { SHA256.hash(data: try Data(contentsOf: url)).map { String(format: "%02x", $0) }.joined() }
    let timings = results.compactMap(\.milliseconds).sorted()
    let engineSources = ["Packages/IMECore/Sources/ProcessEngine/EngineAdapter.swift", "Packages/IMECore/Sources/Infrastructure/EngineMessages.swift", "Packages/CorpusIME/src/lib.rs", "Packages/CorpusIME/src/engine.rs", "Packages/CorpusIME/src/dictionary.rs", "Packages/CorpusIME/src/lattice.rs", "Packages/CorpusIME/src/models.rs", "Packages/CorpusIME/src/search.rs", "Packages/CorpusIME/src/protocol.rs", "Packages/CorpusIME/src/worker/mod.rs", "Data/engine-profile.json"]
    var sourceHash = SHA256()
    for file in engineSources {
        sourceHash.update(data: Data(file.utf8))
        sourceHash.update(data: try Data(contentsOf: URL(fileURLWithPath: file)))
    }
    let report = QualityReport(corpus: corpus, results: results, top1: top1, top10: top10, top100: top100,
                               regressions: regressions, passed: regressions.isEmpty,
                               engine: "oreoreime-corpus", corpusSHA256: try sha256(corpusPath),
                               dictionaryManifestSHA256: nil,
                               engineSourceSHA256: sourceHash.finalize().map { String(format: "%02x", $0) }.joined(),
                               p50Milliseconds: timings[(timings.count - 1) / 2],
                               p95Milliseconds: timings[Int(ceil(Double(timings.count) * 0.95)) - 1],
                               maximumMilliseconds: timings.last, configuration: nil,
                               contextModelSHA256: nil, contextManifestSHA256: nil, contextTrainerSHA256: nil)
    let encoder = JSONEncoder(); encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
    try encoder.encode(report).write(to: output, options: .atomic)
    print("Quality (\(corpus.count) fixed cases): top1 \(top1), top10 \(top10), top100 \(top100)")
    for category in Set(corpus.map(\.category)).sorted() {
        let group = results.filter { $0.item.category == category }
        print("  \(category): top1 \(group.filter { $0.rank == 1 }.count)/\(group.count), top10 \(group.filter { ($0.rank ?? 101) <= 10 }.count)/\(group.count)")
    }
    for regression in regressions { print("FAIL \(regression)") }
    return report.passed
}
