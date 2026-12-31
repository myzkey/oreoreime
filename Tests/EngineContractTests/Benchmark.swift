import Foundation
import Darwin
import CSQLite
import Domain
import Application
import Infrastructure
import ProcessEngine
import Session

/// Times of one scenario. Lower is better for every number in the report.
struct Distribution: Codable {
    let samples: Int, p50: Double, p95: Double, p99: Double, max: Double
    var failures = 0, timeouts = 0
    init(_ values: [Double], failures: Int = 0, timeouts: Int = 0) {
        let sorted = values.sorted()
        func at(_ share: Double) -> Double { sorted.isEmpty ? 0 : sorted[Swift.max(0, Int(ceil(Double(sorted.count) * share)) - 1)] }
        samples = sorted.count; p50 = at(0.5); p95 = at(0.95); p99 = at(0.99); max = sorted.last ?? 0
        self.failures = failures; self.timeouts = timeouts
    }
}
private struct Scenario: Codable {
    let id: String, scope: String, milliseconds: Distribution
    var stages: [String: Distribution] = [:], counts: [String: Int] = [:]
}
/// Memory of the engine's processes. The footprint is what macOS charges to a
/// process, so mapped dictionary files that it only reads are not in it.
struct ProcessMemory: Codable {
    let name: String, footprintBytes: UInt64, peakFootprintBytes: UInt64, residentBytes: UInt64, cpuSeconds: Double
    static func of(_ pid: pid_t, engine: pid_t? = nil) -> ProcessMemory? {
        var usage = rusage_info_v4()
        let status = withUnsafeMutablePointer(to: &usage) { pointer in
            pointer.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) { proc_pid_rusage(pid, RUSAGE_INFO_V4, $0) }
        }
        guard status == 0 else { return nil }
        var name = [CChar](repeating: 0, count: 256); proc_name(pid, &name, 256)
        var timebase = mach_timebase_info_data_t(); mach_timebase_info(&timebase)
        let ticks = Double(usage.ri_user_time + usage.ri_system_time) * Double(timebase.numer) / Double(timebase.denom)
        let label = String(decoding: name.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self)
        // The worker in Rust is both in one process (docs/rust-worker.md).
        let program = label.lowercased().hasPrefix("python") ? "ranker" : label.hasPrefix("oreoreime-corpus") ? (pid == engine ? "ranker+search" : "search") : nil
        return ProcessMemory(name: program ?? (pid == getpid() ? "client" : "engine"),
                             footprintBytes: usage.ri_phys_footprint, peakFootprintBytes: usage.ri_lifetime_max_phys_footprint,
                             residentBytes: usage.ri_resident_size, cpuSeconds: ticks / 1e9)
    }
    static func family(of root: pid_t?) -> [ProcessMemory] {
        var pending = root.map { [$0] } ?? [], found = [of(getpid())].compactMap { $0 }
        while let pid = pending.popLast() {
            if let memory = of(pid, engine: root) { found.append(memory) }
            var children = [pid_t](repeating: 0, count: 64)
            let count = proc_listchildpids(pid, &children, Int32(children.count * MemoryLayout<pid_t>.size))
            if count > 0 { pending += children.prefix(Int(count)) }
        }
        return found
    }
}
private struct MemoryState: Codable { let id: String, scope: String, processes: [ProcessMemory] }
private struct Conditions: Codable {
    let commit: String, modified: Bool, machine: String, memoryBytes: UInt64, os: String, build: String, engine: String, configuration: String, input: String
}
private struct Report: Codable { let version: Int, conditions: Conditions, scenarios: [Scenario], memory: [MemoryState] }

@MainActor private final class BenchmarkClient: SessionClient {
    var applicationIdentifier: String? { "benchmark" }
    var secureInput: Bool { false }
    var caret: CGRect? { nil }
    var inserted: [String] = []
    func setMarkedText(_ text: String, cursorUTF16: Int) {}
    func insertText(_ text: String) { inserted.append(text) }
}
@MainActor private final class BenchmarkPresenter: CandidatePresenting {
    var onChoose: ((Int) -> Void)?; var onPage: ((Int) -> Void)?
    var onRule: ((Candidate.ID, RuleKind) -> Void)?
    var onUndo: (() -> Void)?
    var shown: ((Bool) -> Void)?
    private var suggesting = false
    func setSuggestionMode(_ value: Bool) { suggesting = value }
    func setUndoAvailable(_ available: Bool) {}
    func show(candidates: [Candidate], selected: Int, reading: String, caret: CGRect?, message: String?) {
        if !candidates.isEmpty { shown?(suggesting) }
    }
    func hide() {}
    func selectionMatches(_ index: Int) -> Bool { false }
    func selectLineIndex(_ line: Int) -> Int? { nil }
}
/// Counts what a session asks for, without keeping any of it.
private actor CountingEngine: ConversionEngine {
    let engine: any ConversionEngine
    private(set) var asked = 0, cancelled = 0, failed = 0
    init(_ engine: any ConversionEngine) { self.engine = engine }
    private func counted<T: Sendable>(_ work: @Sendable () async throws -> T) async throws -> T {
        asked += 1
        do { return try await work() }
        catch is CancellationError { cancelled += 1; throw CancellationError() }
        catch { failed += 1; throw error }
    }
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) async throws -> [Candidate] { try await counted { try await self.engine.candidates(reading: reading, limit: limit, privacy: privacy) } }
    func compare(_ readings: [String], privacy: RequestPrivacy) async throws -> [ReadingCost] { try await counted { try await self.engine.compare(readings, privacy: privacy) } }
    func counts() -> [String: Int] { ["requests": asked, "cancelled": cancelled, "failed": failed] }
}
/// Answers at once, so that what remains is the time of everything else.
private struct FixedEngine: ConversionEngine {
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) async throws -> [Candidate] {
        try (0..<limit).map { Candidate(key: try CandidateKey(reading: reading, surface: "\(reading)候補\($0)"), span: TextSpan(count: reading.count), engineRank: $0) }
    }
}

@MainActor func runBenchmark(output: URL, withEngine: Bool) async throws {
    let directory = FileManager.default.temporaryDirectory.appendingPathComponent("oreoreime-benchmark-\(UUID())")
    defer { try? FileManager.default.removeItem(at: directory) }
    var scenarios: [Scenario] = [], memory: [MemoryState] = []
    try await benchmarkSession(directory, &scenarios)
    if withEngine { try await benchmarkEngine(directory, &scenarios, &memory) }
    func read(_ command: [String]) -> String {
        let process = Process(), pipe = Pipe()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/env"); process.arguments = command
        process.standardOutput = pipe; process.standardError = FileHandle.nullDevice
        guard (try? process.run()) != nil else { return "" }
        let data = pipe.fileHandleForReading.readDataToEndOfFile(); process.waitUntilExit()
        return String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
    }
    #if DEBUG
    let build = "debug"
    #else
    let build = "release"
    #endif
    // The profile says which model and dictionary are used, but its paths say who runs it.
    let profile = ProcessInfo.processInfo.environment["OREOREIME_ENGINE_CONFIG"].map { URL(fileURLWithPath: $0).deletingLastPathComponent().appendingPathComponent("profile.json").path }
    let conditions = Conditions(commit: read(["git", "rev-parse", "HEAD"]), modified: !read(["git", "status", "--porcelain", "Packages", "Apps", "Data"]).isEmpty,
        machine: read(["sysctl", "-n", "machdep.cpu.brand_string"]), memoryBytes: ProcessInfo.processInfo.physicalMemory,
        os: ProcessInfo.processInfo.operatingSystemVersionString, build: build,
        engine: withEngine ? "configured" : "none", configuration: profile.map { String(read(["shasum", "-a", "256", $0]).prefix(64)) } ?? "",
        input: "Tests/Fixtures/context-regression.json and synthetic history; no personal data")
    let encoder = JSONEncoder(); encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
    try encoder.encode(Report(version: 1, conditions: conditions, scenarios: scenarios, memory: memory)).write(to: output, options: .atomic)
    func shown(_ value: Double) -> String { String(format: "%8.2f", value) }
    for scenario in scenarios {
        let time = scenario.milliseconds
        print("\(scenario.id.padding(toLength: 22, withPad: " ", startingAt: 0)) p50\(shown(time.p50)) p95\(shown(time.p95)) p99\(shown(time.p99)) max\(shown(time.max)) ms  n=\(time.samples) failed=\(time.failures)"
              + (scenario.counts.isEmpty ? "" : "  " + scenario.counts.sorted { $0.key < $1.key }.map { "\($0.key)=\($0.value)" }.joined(separator: " ")))
    }
    for state in memory {
        print("\(state.id.padding(toLength: 22, withPad: " ", startingAt: 0)) " + state.processes.map { "\($0.name) \($0.footprintBytes >> 20) MB (peak \($0.peakFootprintBytes >> 20), resident \($0.residentBytes >> 20))" }.joined(separator: ", "))
    }
}

/// Everything around the engine: keys, ranking and the history. Needs no model.
@MainActor private func benchmarkSession(_ directory: URL, _ scenarios: inout [Scenario]) async throws {
    for size in [10_000, 100_000] {
        let url = directory.appendingPathComponent("history-\(size).sqlite3")
        await (try SQLiteStore(url: url)).close()
        try fillHistory(url, size)
        var times: [Double] = []
        var start = ContinuousClock.now
        for _ in 0..<5 {
            start = .now; let opened = try SQLiteStore(url: url); times.append(milliseconds(start)); await opened.close()
        }
        scenarios.append(Scenario(id: "history-open-\(size)", scope: "Opening a real database with \(size) learned words", milliseconds: Distribution(times)))
        let store = try SQLiteStore(url: url), service = ConversionService(engine: FixedEngine(), store: store, privacy: .ordinary)
        times = []
        for i in 0..<100 {
            start = .now
            let result = try await service.convert("よみ\(i)")
            times.append(milliseconds(start))
            guard result.candidates.contains(where: { $0.key.surface == "学習語\(i)" }) else { throw CocoaError(.coderInvalidValue) }
        }
        scenarios.append(Scenario(id: "history-rank-\(size)", scope: "Looking up and ranking 100 candidates among \(size) learned words; fixed engine", milliseconds: Distribution(times)))
        times = []
        for i in 0..<100 {
            let key = try CandidateKey(reading: "よみ\(i)", surface: "学習語\(i)")
            start = .now
            try await store.recordConfirmation(key, passedOver: [], application: "benchmark", secure: false)
            times.append(milliseconds(start))
        }
        scenarios.append(Scenario(id: "history-write-\(size)", scope: "Learning one confirmed word in a database of \(size)", milliseconds: Distribution(times)))
        await store.close()
    }
    let store = try SQLiteStore(url: directory.appendingPathComponent("keys.sqlite3"))
    let client = BenchmarkClient(), session = InputSession(composer: RomanComposer(), engine: FixedEngine(), store: store, presenter: BenchmarkPresenter(), automaticSuggestionsEnabled: { true })
    session.activate(client)
    var times: [Double] = []
    for _ in 0..<100 {
        for key in "kyouhayoitenki".map({ InputKey(0, text: String($0)) }) + [InputKey(51), InputKey(123), InputKey(124), InputKey(36)] {
            let start = ContinuousClock.now
            _ = session.handle(key, client: client)
            times.append(milliseconds(start))
        }
        await Task.yield()
    }
    session.deactivate(); await store.close()
    scenarios.append(Scenario(id: "key-handling", scope: "Synchronous part of a key: typing, deleting, moving, confirming; no drawing", milliseconds: Distribution(times)))
}
private func fillHistory(_ url: URL, _ size: Int) throws {
    var db: OpaquePointer?
    guard sqlite3_open(url.path, &db) == SQLITE_OK else { throw CocoaError(.fileWriteUnknown) }
    defer { sqlite3_close(db) }
    let sql = "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM n WHERE i<\(size - 1)) INSERT INTO candidate_statistics SELECT 'よみ'||i,'学習語'||i,4 FROM n"
    guard sqlite3_exec(db, sql, nil, nil, nil) == SQLITE_OK else { throw CocoaError(.fileWriteUnknown) }
}

@MainActor private func benchmarkEngine(_ directory: URL, _ scenarios: inout [Scenario], _ memory: inout [MemoryState]) async throws {
    struct Sentence: Decodable { let reading: String }
    let sentences = try JSONDecoder().decode([Sentence].self, from: Data(contentsOf: URL(fileURLWithPath: "Tests/Fixtures/context-regression.json"))).map(\.reading)
    var engine = try selectedEngine()
    func measure(_ id: String, _ scope: String, _ readings: [String]) async {
        var times: [Double] = [], stages: [String: [Double]] = [:], failures = 0, timeouts = 0
        for reading in readings {
            let start = ContinuousClock.now
            do {
                let (found, spent) = try await engine.timedCandidates(reading: reading, limit: 100)
                let total = milliseconds(start)
                guard !found.isEmpty else { failures += 1; continue }
                times.append(total)
                for (stage, time) in spent { stages[stage, default: []].append(time) }
                if let worker = spent["worker"] { stages["transport", default: []].append(max(0, total - worker)) }
            } catch EngineError.timedOut { failures += 1; timeouts += 1 } catch { failures += 1 }
        }
        scenarios.append(Scenario(id: id, scope: scope, milliseconds: Distribution(times, failures: failures, timeouts: timeouts), stages: stages.mapValues { Distribution($0) }))
    }
    func remember(_ id: String, _ scope: String) async {
        memory.append(MemoryState(id: id, scope: scope, processes: ProcessMemory.family(of: await engine.processIdentifier)))
    }
    /// Sentences one after another, starting at another one each time.
    func text(_ length: Int, _ index: Int) -> String {
        var result = ""
        for i in 0... where result.count < length { result += sentences[(index * 7 + i * (1 + index % 5)) % sentences.count]; if result.count >= length { break } }
        return String(result.prefix(length))
    }
    var cold: [Double] = []
    for i in 0..<3 {
        await engine.shutdown(); engine = try selectedEngine()
        let start = ContinuousClock.now
        _ = try await engine.candidates(reading: sentences[i], limit: 100)
        cold.append(milliseconds(start))
    }
    scenarios.append(Scenario(id: "first-conversion", scope: "Starting the engine and converting one sentence; files may be in the system's cache", milliseconds: Distribution(cold)))
    await remember("memory-started", "After one conversion")
    await measure("cache-hit", "The same reading again", Array(repeating: sentences[2], count: 100))
    var seen = Set(sentences.prefix(3))
    func new(_ readings: [String]) -> [String] { readings.filter { seen.insert($0).inserted } }
    await measure("miss-short", "Unseen readings of 2 to 5 characters", new((0..<100).map { String(sentences[$0 % sentences.count].dropFirst($0 % 4).prefix(2 + $0 / sentences.count + $0 % 2)) }))
    await measure("miss-ambiguous", "Readings with very many spellings", new(["こう", "しょう", "かん", "せい", "し", "か", "き", "こうしょう", "せいし", "かんき", "こうせい", "しこう", "かいこう", "きかん", "しんこう", "そうし", "せんこう", "こうき", "かんし", "いし"]))
    await measure("miss-sentence", "Unseen sentences of 10 to 20 characters", new(sentences))
    await measure("miss-mixed", "Kana with letters and digits", new((0..<30).map { "app\($0)の" + sentences[$0].prefix(8) + "2026ねん" }))
    await measure("miss-prefixes", "Every prefix while sentences are typed", new(sentences.prefix(10).flatMap { sentence in (1..<sentence.count).map { String(sentence.prefix($0)) } }))
    await remember("memory-ordinary", "After ordinary readings")
    await measure("miss-long", "Unseen text of 60 characters", new((0..<20).map { text(60, $0) }))
    await measure("miss-longest", "Unseen text of 256 characters, the most that is accepted", new((0..<6).map { text(256, $0) }))
    // Given up at different moments, so that every stage is interrupted.
    var released: [Double] = [], finishedAnyway = 0
    for i in 0..<20 {
        let reading = text(250, 50 + i), current = engine
        let work = Task { try await current.candidates(reading: reading, limit: 100) }
        try await Task.sleep(for: .milliseconds(5 + 15 * i))
        let start = ContinuousClock.now
        work.cancel()
        do { _ = try await work.value; finishedAnyway += 1 } catch is CancellationError { released.append(milliseconds(start)) }
    }
    scenarios.append(Scenario(id: "give-up", scope: "From giving up 250 characters to the engine being free for the next request", milliseconds: Distribution(released), counts: ["finished": finishedAnyway]))
    await remember("memory-long", "After the longest text")
    await measure("after-long", "Ordinary readings after long text", new((0..<60).map { String(sentences[$0 % sentences.count].dropFirst(5).prefix(5 + $0 / sentences.count)) }))
    await remember("memory-settled", "After ordinary readings again")
    try await benchmarkTyping(directory, engine, sentences, &scenarios)
    await remember("memory-typed", "After typing")
    await engine.shutdown()
}

/// A person typing faster than the engine answers, then asking for candidates.
@MainActor private func benchmarkTyping(_ directory: URL, _ engine: EngineAdapter, _ sentences: [String], _ scenarios: inout [Scenario]) async throws {
    let store = try SQLiteStore(url: directory.appendingPathComponent("typing.sqlite3"))
    func run(_ id: String, _ scope: String, repeats: Int, _ act: (InputSession, BenchmarkClient, Int) async throws -> Bool) async throws {
        let counting = CountingEngine(engine), client = BenchmarkClient(), presenter = BenchmarkPresenter()
        let session = InputSession(composer: RomanComposer(), engine: counting, store: store, presenter: presenter,
                                   automaticSuggestionsEnabled: { true }, liveConversion: { .always }, liveDelay: .milliseconds(20), correctsMistakes: { true })
        var times: [Double] = [], failures = 0
        for i in 0..<repeats {
            session.activate(client)
            var waits = false, finished: ContinuousClock.Instant?
            guard try await act(session, client, i) else { failures += 1; continue }
            waits = true
            let start = ContinuousClock.now
            presenter.shown = { suggesting in if waits, !suggesting, finished == nil { finished = .now } }
            _ = session.handle(InputKey(49), client: client)
            while finished == nil, start.duration(to: .now) < .seconds(5) { try await Task.sleep(for: .milliseconds(1)) }
            presenter.shown = nil
            if let finished {
                let time = start.duration(to: finished).components
                times.append(Double(time.seconds) * 1000 + Double(time.attoseconds) / 1e15)
            } else { failures += 1 }
            _ = session.handle(InputKey(53), client: client)
            _ = session.handle(InputKey(53), client: client); session.deactivate()
            while session.hasPendingWork { try await Task.sleep(for: .milliseconds(5)) }
        }
        scenarios.append(Scenario(id: id, scope: scope, milliseconds: Distribution(times, failures: failures), counts: await counting.counts()))
    }
    func type(_ text: String, _ session: InputSession, _ client: BenchmarkClient, every pause: Duration) async throws {
        for character in text { _ = session.handle(InputKey(0, text: String(character)), client: client); try await Task.sleep(for: pause) }
    }
    try await run("type-then-convert", "From Space to candidates, right after typing 14 to 20 characters at 45 ms each", repeats: 20) { session, client, i in
        try await type(sentences[(i * 5 + 3) % sentences.count] + "\(i)", session, client, every: .milliseconds(45)); return true
    }
    try await run("type-long-convert", "The same after 80 characters at 30 ms each", repeats: 4) { session, client, i in
        try await type(sentences.dropFirst(i * 6).joined().prefix(79) + "\(i)", session, client, every: .milliseconds(30)); return true
    }
    try await run("edit-then-convert", "From Space to candidates after deleting and typing again", repeats: 10) { session, client, i in
        try await type(sentences[(i * 3 + 1) % sentences.count] + "\(i)", session, client, every: .milliseconds(30))
        for _ in 0..<4 { _ = session.handle(InputKey(51), client: client); try await Task.sleep(for: .milliseconds(30)) }
        try await type("ました", session, client, every: .milliseconds(30)); return true
    }
    let other = BenchmarkClient()
    try await run("switch-then-convert", "From Space to candidates in another field, right after leaving a long text", repeats: 6) { session, client, i in
        try await type(sentences.dropFirst(i * 5 + 2).joined().prefix(60) + "\(i)", session, client, every: .milliseconds(15))
        session.deactivate(); session.activate(other); session.deactivate(); session.activate(client)
        try await type("てすと\(i)", session, client, every: .milliseconds(30)); return true
    }
    await store.close()
}
