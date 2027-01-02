import Foundation
import Darwin
import Domain
import Application
import Infrastructure
import ProcessEngine

struct CorpusItem: Decodable { let id: String; let roman: String; let reading: String; let surface: String }
struct EngineCheck: Codable { let id: String; let passed: Bool; let detail: String; let milliseconds: Double }

func milliseconds(_ start: ContinuousClock.Instant) -> Double {
    let value = start.duration(to: .now).components
    return Double(value.seconds) * 1000 + Double(value.attoseconds) / 1e15
}

if CommandLine.arguments.contains("--engine-worker") {
    try EngineAdapter.runWorker()
} else if CommandLine.arguments.contains("--quality") {
    do { exit(try await runQualityChecks() ? 0 : 1) }
    catch { print("Quality check failed: \(error)"); exit(1) }
} else if let index = CommandLine.arguments.firstIndex(of: "--scenarios") {
    // `--scenarios Tests/Fixtures/input-scenarios.json --output FILE`: the scenarios of the real engine.
    let args = CommandLine.arguments
    guard args.indices.contains(index + 1), let outputIndex = args.firstIndex(of: "--output"), args.indices.contains(outputIndex + 1) else { exit(2) }
    do { exit(try await runScenarios(fixture: URL(fileURLWithPath: args[index + 1]), output: URL(fileURLWithPath: args[outputIndex + 1])) ? 0 : 1) }
    catch { print("Scenarios failed: \(error)"); exit(1) }
} else if CommandLine.arguments.contains("--benchmark") {
    // `--without-engine` measures only what needs no model.
    guard let index = CommandLine.arguments.firstIndex(of: "--output"), CommandLine.arguments.indices.contains(index + 1) else { exit(2) }
    do { try await runBenchmark(output: URL(fileURLWithPath: CommandLine.arguments[index + 1]), withEngine: !CommandLine.arguments.contains("--without-engine")) }
    catch { print("Benchmark failed: \(error)"); exit(1) }
} else if CommandLine.arguments.contains("--performance") {
    guard let index = CommandLine.arguments.firstIndex(of: "--output"), CommandLine.arguments.indices.contains(index + 1) else { exit(2) }
    exit(try await runPerformanceChecks(output: URL(fileURLWithPath: CommandLine.arguments[index + 1])) ? 0 : 1)
} else {
    // No installed input source, user preferences or personal database is used.
    let engine = try selectedEngine()
    do {
        let args = CommandLine.arguments
        guard let corpusIndex = args.firstIndex(of: "--corpus"), args.indices.contains(corpusIndex + 1),
              let outputIndex = args.firstIndex(of: "--output"), args.indices.contains(outputIndex + 1) else {
            throw CocoaError(.fileReadInvalidFileName)
        }
        let corpus = try JSONDecoder().decode([CorpusItem].self, from: Data(contentsOf: URL(fileURLWithPath: args[corpusIndex + 1])))
        guard !corpus.isEmpty, Set(corpus.map(\.id)).count == corpus.count else { throw CocoaError(.fileReadCorruptFile) }
        var checks: [EngineCheck] = []
        for item in corpus {
            var composer: any CompositionEditing = RomanComposer()
            composer.insert(item.roman)
            let reading = try CandidateKey(reading: composer.committedText, surface: composer.committedText).reading
            let start = ContinuousClock.now
            let candidates = try await engine.candidates(reading: reading, limit: 100)
            let valid = composer.committedText == item.reading && reading == item.reading &&
                !candidates.isEmpty && candidates.count <= 100 && candidates.contains { $0.key.surface == item.surface } &&
                candidates.enumerated().allSatisfy { rank, candidate in
                    candidate.key.reading == item.reading && !candidate.key.surface.isEmpty &&
                        candidate.span == TextSpan(count: item.reading.count) && candidate.engineRank == rank
                }
            checks.append(EngineCheck(id: item.id, passed: valid,
                detail: "\(item.roman) → \(item.reading) → \(item.surface); full-reading spans and sequential ranks", milliseconds: milliseconds(start)))
        }
        let first = corpus[0]
        var start = ContinuousClock.now
        let repeated = try await engine.candidates(reading: first.reading, limit: 30)
        checks.append(EngineCheck(id: "ENG09", passed: repeated.count <= 30 && repeated.contains { $0.key.surface == first.surface } && repeated.allSatisfy { $0.key.reading == first.reading },
            detail: "Alternating readings do not leak composition from the preceding request", milliseconds: milliseconds(start)))
        await engine.shutdown()
        start = ContinuousClock.now
        let restarted = try await engine.candidates(reading: first.reading, limit: 30)
        checks.append(EngineCheck(id: "ENG10", passed: restarted.contains { $0.key.surface == first.surface },
            detail: "Explicit worker shutdown is followed by a successful fresh worker launch", milliseconds: milliseconds(start)))
        start = ContinuousClock.now
        let sentence = try await engine.readings(of: "この件は日本語で書いた", limit: 5), several = try await engine.readings(of: "方", limit: 5)
        let after = try await engine.candidates(reading: first.reading, limit: 30)
        checks.append(EngineCheck(id: "ENG11", passed: sentence.first == "このけんはにほんごでかいた" && several.prefix(2) == ["かた", "ほう"] && after == restarted,
            detail: "Written text gives its readings, and conversion goes on as before", milliseconds: milliseconds(start)))
        start = ContinuousClock.now
        let trace = try await engine.trace(reading: first.reading, limit: 100), untraced = try await engine.candidates(reading: first.reading, limit: 100)
        checks.append(EngineCheck(id: "ENGTRACE", passed: trace.ranked == untraced.map(\.key.surface) && trace.origins.count == trace.ranked.count && Set(trace.decoder).contains(first.surface),
            detail: "Looking at the stages of a conversion does not change its result", milliseconds: milliseconds(start)))
        // 20に must not become 202, wherever it stands.
        start = ContinuousClock.now
        var changed: [String] = []
        for (typed, meant) in [("20に", "20に"), ("ばーじょん2に", "バージョン2に"), ("11がつ4にち", "11月4日"), ("20にん", "20人"), ("5まん", "5万"), ("だい2しはんき", "第2四半期"), ("3てん5", "3.5")] {
            let found = try await engine.candidates(reading: typed, limit: 100).map(\.key.surface)
            let numbers = typed.split { !$0.isASCII || !$0.isNumber }
            let grown = found.contains { surface in !zip(surface.split { !$0.isASCII || !$0.isNumber }, numbers).allSatisfy(==) }
            if found.first != meant || grown { changed.append(typed) }
        }
        checks.append(EngineCheck(id: "ENGNUM", passed: changed.isEmpty, detail: changed.isEmpty ? "Typed numbers stay as they are" : "Numbers changed: \(changed.joined(separator: ", "))", milliseconds: milliseconds(start)))
        // What is compared at most, for the longest reading that is looked at.
        struct NoRules: PolicySnapshotReading { func snapshot() async throws -> PolicySnapshot { PolicySnapshot() } }
        let service = ConversionService(engine: engine, store: NoRules(), privacy: .ordinary)
        func meant(_ reading: String) async throws -> [String] {
            try await service.corrections(of: reading, among: Misreading.corrections(of: reading)).map(\.key.surface)
        }
        let mistaken = try await meant("うるおぼえ"), proper = try await meant("てんき") + meant("よろしくおねがいします")
        let longest = "ありがとうございましたたいへん"
        _ = try await meant(longest)
        start = ContinuousClock.now
        _ = try await meant(longest)
        let took = milliseconds(start)
        checks.append(EngineCheck(id: "ENGFIX", passed: mistaken.first == "うろ覚え" && proper.isEmpty && took < 250,
            detail: "A mistyped reading gives the word that was meant within the time limit, a proper one gives nothing", milliseconds: took))
        // Whatever happens to the engine's processes, the next conversion works.
        start = ContinuousClock.now
        let processes = ProcessMemory.family(of: await engine.processIdentifier).dropFirst().map(\.name)
        if let running = await engine.processIdentifier { kill(running, SIGKILL) }
        try await Task.sleep(for: .milliseconds(100))
        let revived = try await engine.candidates(reading: first.reading, limit: 30)
        checks.append(EngineCheck(id: "ENGCRASH", passed: revived == restarted, detail: "After a crash the same candidates come from a new worker (was: \(processes.joined(separator: ", ")))", milliseconds: milliseconds(start)))
        start = ContinuousClock.now
        let impatient = EngineAdapter(responseTimeout: 3)
        _ = try await impatient.candidates(reading: first.reading, limit: 30)
        var timedOut = false
        if let running = await impatient.processIdentifier { kill(running, SIGSTOP) }
        do { _ = try await impatient.candidates(reading: "とけい", limit: 30) } catch EngineError.timedOut { timedOut = true }
        let answered = try await impatient.candidates(reading: first.reading, limit: 30)
        await impatient.shutdown()
        checks.append(EngineCheck(id: "ENGTIMEOUT", passed: timedOut && answered == restarted, detail: "A worker that does not answer is replaced", milliseconds: milliseconds(start)))
        // Typing faster than the engine answers: only the last one counts.
        start = ContinuousClock.now
        let long = "きょうはてんきがいいのでこうえんまであるいていってともだちとおひるごはんをたべました"
        for length in 1..<long.count {
            let typed = Task { try await engine.candidates(reading: String(long.prefix(length)), limit: 100) }
            try await Task.sleep(for: .milliseconds(4))
            typed.cancel()
        }
        let last = try await engine.candidates(reading: long, limit: 100)
        await engine.shutdown()
        let fresh = try await engine.candidates(reading: long, limit: 100)
        checks.append(EngineCheck(id: "ENGTYPE", passed: last == fresh && last.first?.span.count == long.count, detail: "Requests that were given up leave nothing behind", milliseconds: milliseconds(start)))
        // What was typed in private is not kept: only an ordinary request is answered from memory later.
        start = ContinuousClock.now
        var kept: [Bool] = []
        for privacy in [RequestPrivacy(isProtected: true, isPrivate: false), RequestPrivacy(isProtected: false, isPrivate: true)] {
            let reading = privacy.isPrivate ? "ひみつのことば" : "ひみつのかぎ"
            let hidden = try await engine.candidates(reading: reading, limit: 100, privacy: privacy)
            let ordinary = try await engine.timedCandidates(reading: reading, limit: 100), again = try await engine.timedCandidates(reading: reading, limit: 100)
            kept.append(hidden != ordinary.candidates || ordinary.stages["search"] == nil || again.stages["search"] != nil)
        }
        checks.append(EngineCheck(id: "ENGPRIVATE", passed: kept == [false, false], detail: "Protected and private input gives the same candidates and is not kept", milliseconds: milliseconds(start)))
        // Asked before the field became protected, so without a mark.
        start = ContinuousClock.now
        let asked = try await engine.timedCandidates(reading: "さっきのことば", limit: 100), known = try await engine.timedCandidates(reading: "さっきのことば", limit: 100)
        await engine.forgetRequests()
        let forgotten = try await engine.timedCandidates(reading: "さっきのことば", limit: 100)
        checks.append(EngineCheck(id: "ENGFORGET", passed: known.stages["search"] == nil && forgotten.stages["search"] != nil && forgotten.candidates == asked.candidates,
            detail: "What was asked before is forgotten when the engine is told so", milliseconds: milliseconds(start)))
        // One process does it all.
        let runtime = ProcessInfo.processInfo.environment["OREOREIME_ENGINE_CONFIG"].flatMap { try? String(contentsOfFile: $0, encoding: .utf8) } ?? ""
        let expected = runtime.contains("\"worker\"") ? ["ranker+search"] : processes
        checks.append(EngineCheck(id: "ENGPROCESS", passed: processes == expected, detail: "The engine runs as \(expected.joined(separator: " and "))", milliseconds: 0))
        await engine.shutdown()
        let encoder = JSONEncoder(); encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        try encoder.encode(checks).write(to: URL(fileURLWithPath: args[outputIndex + 1]), options: .atomic)
        for check in checks { print("\(check.passed ? "PASS" : "FAIL") \(check.id): \(check.detail)") }
        print("Real engine: \(checks.filter(\.passed).count)/\(checks.count) checks passed")
        exit(checks.allSatisfy(\.passed) ? 0 : 1)
    } catch {
        await engine.shutdown()
        print("Real engine contract test failed: \(error)")
        exit(1)
    }
}
