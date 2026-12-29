import Foundation
import Testing
import Infrastructure

// These deliberately block pipe reads; serialize fault injection so the test
// executor is not exhausted by many simultaneous poll() calls.
@Suite("worker通信の障害と復旧", .serialized, .timeLimit(.minutes(1))) struct EngineTransportTests {
    /// The first Python launch on a fresh machine can outlast the response timeout.
    private static let interpreterIsReady: Void = {
        let python = Process()
        python.executableURL = URL(fileURLWithPath: "/usr/bin/python3")
        python.arguments = ["-c", "import json, pathlib"]
        if (try? python.run()) != nil { python.waitUntilExit() }
    }()
    private func fixture(_ scenario: String, timeout: TimeInterval = 5, body: (EngineAdapter, URL) async throws -> Void) async throws {
        Self.interpreterIsReady
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("oreoreime-worker-test-\(UUID())")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let script = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Fixtures/engine-worker.py")
        let engine = EngineAdapter(executable: URL(fileURLWithPath: "/usr/bin/python3"), arguments: [script.path, scenario, directory.appendingPathComponent("state").path], responseTimeout: timeout)
        do { try await body(engine, directory) }
        catch { await engine.shutdown(); try? FileManager.default.removeItem(at: directory); throw error }
        await engine.shutdown(); try FileManager.default.removeItem(at: directory)
    }
    @Test(arguments: ["crash", "partial-eof", "malformed", "empty-surface", "wrong-type", "too-many", "oversized", "timeout", "slow-drip"])
    func badWorkerIsDiscardedAndFreshWorkerSucceeds(scenario: String) async throws {
        try await fixture(scenario, timeout: ["slow-drip", "timeout"].contains(scenario) ? 0.4 : 5) { engine, _ in
            let start = ContinuousClock.now
            let error: EngineError = ["crash", "partial-eof"].contains(scenario) ? .disconnected : ["timeout", "slow-drip"].contains(scenario) ? .timedOut : .invalidResponse
            await #expect(throws: error) { try await engine.candidates(reading: "そしき", limit: 30) }
            if ["timeout", "slow-drip"].contains(scenario) { #expect(start.duration(to: .now) < .seconds(1)) }
            let recovered = try await engine.candidates(reading: "まーじ", limit: 30)
            #expect(recovered.map(\.key.surface) == ["まーじ候補"])
            #expect(recovered.allSatisfy { $0.key.reading == "まーじ" && $0.span.count == 3 && $0.engineRank == 0 })
        }
    }
    @Test func phrasesThatDoNotFitTheCandidateAreIgnored() async throws {
        try await fixture("phrases") { engine, _ in
            let found = try await engine.candidates(reading: "きょうはあめ", limit: 30)
            #expect(found.count == 5 && found[0].phrases.map(\.reading) == ["きょうは", "あめ"])
            #expect(found[0].phrases.map(\.surface) == ["今日は", "雨"])
            #expect(found.dropFirst().allSatisfy { $0.phrases.isEmpty })
        }
    }
    @Test(arguments: ["fragmented", "debug-prefix", "fragmented-debug", "coalesced-debug", "large-debug-line"])
    func validResponseCanBeSplitOrFollowDebugOutput(scenario: String) async throws {
        try await fixture(scenario) { engine, _ in
            for reading in ["そしき", "まーじ", "そしき"] {
                let candidates = try await engine.candidates(reading: reading, limit: 30)
                #expect(candidates.map(\.key.surface) == [reading + "候補"])
            }
        }
    }
    @Test func preparationWarmsOneWorkerAndGivesUpAfterAFailure() async throws {
        try await fixture("debug-prefix") { engine, _ in
            await engine.prepare(); await engine.prepare()
            let candidates = try await engine.candidates(reading: "そしき", limit: 30)
            #expect(candidates.map(\.key.surface) == ["そしき候補"])
        }
        try await fixture("crash") { engine, directory in
            // Every launch writes this file, and only a launch without it fails.
            let state = directory.appendingPathComponent("state")
            await engine.prepare()
            try FileManager.default.removeItem(at: state)
            await engine.prepare()
            #expect(!FileManager.default.fileExists(atPath: state.path))
            try Data().write(to: state)
            let recovered = try await engine.candidates(reading: "まーじ", limit: 30)
            #expect(recovered.count == 1)
        }
    }
    @Test(arguments: [0, 101, -1]) func invalidLimitsAreRejectedBeforeWorkerLaunch(limit: Int) async throws {
        let engine = EngineAdapter(executable: URL(fileURLWithPath: "/nonexistent/worker"))
        await #expect(throws: EngineError.invalidRequest) { try await engine.candidates(reading: "そしき", limit: limit) }
        await engine.shutdown()
    }
    @Test func inputLengthBoundaryAndShutdownAreRepeatable() async throws {
        try await fixture("debug-prefix") { engine, _ in
            let reading = String(repeating: "あ", count: 256)
            let boundary = try await engine.candidates(reading: reading, limit: 100)
            #expect(boundary.first?.span.count == 256)
            await #expect(throws: EngineError.inputTooLong) { try await engine.candidates(reading: reading + "あ", limit: 100) }
            await #expect(throws: EngineError.invalidRequest) { try await engine.candidates(reading: "", limit: 30) }
            await engine.shutdown(); await engine.shutdown()
            let restarted = try await engine.candidates(reading: "そしき", limit: 1)
            #expect(restarted.count == 1)
        }
    }
}
