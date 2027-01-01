import Foundation
import Testing
import Domain
import Infrastructure
import ProcessEngine

// These deliberately block pipe reads; serialize fault injection so the test
// executor is not exhausted by many simultaneous poll() calls.
@Suite("worker通信の障害と復旧", .serialized, .timeLimit(.minutes(1))) struct EngineTransportTests {
    private func fixture(_ scenario: String, timeout: TimeInterval = 5, body: (EngineAdapter, URL) async throws -> Void) async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("oreoreime-worker-test-\(UUID())")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let script = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Fixtures/engine-worker.sh")
        let engine = EngineAdapter(executable: URL(fileURLWithPath: "/bin/sh"), arguments: [script.path, scenario, directory.appendingPathComponent("state").path], responseTimeout: timeout)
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
    @Test func theWorkerIsToldOfProtectedAndPrivateInput() async throws {
        try await fixture("echo") { engine, _ in
            var asked: [String] = []
            for (isProtected, isPrivate) in [(false, false), (true, false), (false, true)] {
                asked += try await engine.candidates(reading: "あ", limit: 9, privacy: RequestPrivacy(isProtected: isProtected, isPrivate: isPrivate)).map(\.key.surface)
            }
            let both = RequestPrivacy(isProtected: true, isPrivate: true)
            asked += try await engine.readings(of: "亜", limit: 9, privacy: both)
            asked += try await engine.compare(["あ", "い"], privacy: both).prefix(1).map(\.surface)
            // The fields come in any order.
            asked = try asked.map { String(decoding: try JSONSerialization.data(withJSONObject: JSONSerialization.jsonObject(with: Data($0.utf8)), options: .sortedKeys), as: UTF8.self) }
            #expect(asked == [#"{"id":1,"limit":9,"reading":"あ"}"#, #"{"id":2,"limit":9,"protected":true,"reading":"あ"}"#,
                              #"{"id":3,"limit":9,"private":true,"reading":"あ"}"#,
                              #"{"id":4,"limit":9,"private":true,"protected":true,"reading":"亜","written":true}"#,
                              #"{"among":["い"],"id":5,"limit":2,"private":true,"protected":true,"reading":"あ"}"#])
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
    /// A worker that is told goes on with the next request; an older one that
    /// answers anyway is not believed either. Neither is restarted.
    @Test(arguments: ["cancellable", "ignores-cancel"]) func givingUpFreesTheWorkerForTheNextRequest(scenario: String) async throws {
        try await fixture(scenario) { engine, directory in
            func log() -> [String] { ((try? String(contentsOf: directory.appendingPathComponent("log"), encoding: .utf8)) ?? "").split(separator: "\n").map(String.init) }
            for i in 0..<3 {
                let slow = Task { try await engine.candidates(reading: "おそい", limit: 30) }
                while log().filter({ $0 == "おそい" }).count <= i { try await Task.sleep(for: .milliseconds(2)) }
                // This one never reaches the worker.
                let waiting = Task { try await engine.candidates(reading: "まつ", limit: 30) }
                waiting.cancel(); slow.cancel()
                await #expect(throws: CancellationError.self) { try await slow.value }
                await #expect(throws: CancellationError.self) { try await waiting.value }
                let next = try await engine.candidates(reading: "はやい", limit: 30)
                #expect(next.map(\.key.surface) == ["はやい候補"])
            }
            #expect(log() == ["start"] + Array(repeating: ["おそい", "cancelled", "はやい"], count: 3).flatMap { $0 })
        }
    }
    @Test func preparationThatWasGivenUpIsTriedAgain() async throws {
        try await fixture("debug-prefix") { engine, directory in
            let given = Task { await engine.prepare() }; given.cancel(); await given.value
            await engine.prepare()
            #expect(FileManager.default.fileExists(atPath: directory.appendingPathComponent("state").path))
        }
    }
    /// The worker has none of the app's variables, folder or descriptors; after a
    /// restart neither.
    @Test func theWorkerIsGivenOnlyWhatItNeeds() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("oreoreime-worker-test-\(UUID())")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let file = directory.appendingPathComponent("open"); try Data().write(to: file)
        // Without close-on-exec, as a library of the app might leave one.
        let descriptor = open(file.path, O_RDONLY); defer { close(descriptor) }
        #expect(descriptor > 2 && ProcessInfo.processInfo.environment["HOME"] != nil)
        let script = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Fixtures/engine-worker.sh")
        let engine = EngineAdapter(executable: URL(fileURLWithPath: "/bin/sh"), arguments: [script.path, "environment", directory.appendingPathComponent("state").path, "\(descriptor)"])
        for _ in 0..<2 {
            let found = try await engine.candidates(reading: "あ", limit: 3).map(\.key.surface)
            #expect(found.count == 3)
            // What the shell sets itself is all there is besides PATH.
            let names = Set(found.first?.split(separator: " ").map(String.init) ?? [])
            #expect(names.contains("PATH") && names.isSubset(of: ["PATH", "PWD", "OLDPWD", "SHLVL", "_"]))
            #expect(found.dropFirst().first == "/usr/bin:/bin /")
            #expect(found.last == "closed")
            await engine.shutdown()
        }
    }
}
