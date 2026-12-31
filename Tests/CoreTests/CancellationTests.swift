import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import Session

/// Works on one request at a time, like the real one, until it is told to stop.
private actor SlowEngine: ConversionEngine {
    private(set) var started: [String] = [], cancelled: [String] = [], finished: [String] = []
    private var working = false, most = 0, waiting = 0
    var longestQueue: Int { most }
    let quick: Set<String>
    init(quick: Set<String> = []) { self.quick = quick }
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) async throws -> [Candidate] {
        waiting += 1; most = max(most, waiting); defer { waiting -= 1 }
        while working { try Task.checkCancellation(); await Task.yield() }
        try Task.checkCancellation()
        working = true; defer { working = false }
        started.append(reading)
        if !quick.contains(reading) {
            do { try await Task.sleep(for: .seconds(20)) } catch { cancelled.append(reading); throw CancellationError() }
        }
        finished.append(reading)
        return try (0..<10).map { try testCandidate("\(reading)\($0)", reading: reading, rank: $0, count: reading.count) }
    }
    func waitUntilStarted(_ reading: String) async {
        let end = ContinuousClock.now + .seconds(10)
        while !started.contains(reading), .now < end { try? await Task.sleep(for: .milliseconds(1)) }
    }
}

@MainActor @Suite("古い変換の取り消し", .timeLimit(.minutes(1))) struct CancellationTests {
    @Test func theLastInputWinsWhileOlderRequestsAreGivenUp() async throws {
        let engine = SlowEngine(quick: ["そしき"])
        let h = try SessionFixture(engine: engine, automaticSuggestionsEnabled: { true }, liveConversionEnabled: { true })
        h.type("so"); await engine.waitUntilStarted("そ")
        h.type("shi"); await engine.waitUntilStarted("そし")
        h.type("ki"); await h.session.waitForIdle()
        #expect(await engine.cancelled == ["そ", "そし"]); #expect(await engine.finished.contains("そしき"))
        #expect(h.session.suggesting && h.session.candidates.first?.key.reading == "そしき" && h.presenter.message == nil)
        #expect(await engine.longestQueue <= 2)
    }
    @Test func askingForCandidatesDoesNotWaitForSuggestions() async throws {
        let engine = SlowEngine(quick: ["そしき"])
        let h = try SessionFixture(engine: engine, automaticSuggestionsEnabled: { true })
        h.type("soshi"); await engine.waitUntilStarted("そし"); h.type("ki"); h.press(49)
        await h.session.waitForIdle()
        #expect(h.session.selecting && h.session.candidates.first?.key.reading == "そしき")
        #expect(await engine.cancelled.contains("そし"))
    }
    @Test func whatWasAskedForAheadOfTimeIsNotStartedAgain() async throws {
        let engine = SlowEngine(), h = try SessionFixture(engine: engine, automaticSuggestionsEnabled: { true })
        h.type("soshiki"); await engine.waitUntilStarted("そしき"); h.press(49)
        try await Task.sleep(for: .milliseconds(20))
        #expect(await engine.cancelled.isEmpty)
        #expect(h.session.selecting)
        h.press(53); h.press(53); await h.session.waitForIdle()
        #expect(await engine.cancelled == ["そしき"])
    }
    @Test func confirmingEscapingAndLeavingStopTheWork() async throws {
        let ends: [@MainActor (SessionFixture) -> Void] = [{ $0.press(53); $0.press(53) }, { $0.press(36) }, { $0.session.deactivate() },
                                                         { $0.press(102) }, { $0.session.activate(TestClient()) }, { $0.session.commitComposition() }]
        for end in ends {
            let engine = SlowEngine(), h = try SessionFixture(engine: engine)
            h.type("soshiki"); h.press(49); await engine.waitUntilStarted("そしき")
            end(h); await h.session.waitForIdle()
            #expect(await engine.cancelled == ["そしき"])
            #expect(h.session.candidates.isEmpty && h.session.message == nil && h.presenter.message == nil)
            #expect(await h.store.confirmations.isEmpty)
        }
    }
    @Test func sessionsThatShareAnEngineDoNotDisturbEachOther() async throws {
        let engine = SlowEngine(quick: ["かいしゃ"])
        let first = try SessionFixture(engine: engine), second = try SessionFixture(engine: engine)
        first.type("soshiki"); first.press(49); await engine.waitUntilStarted("そしき")
        first.session.deactivate()
        second.type("kaisha"); second.press(49); await second.session.waitForIdle(); await first.session.waitForIdle()
        #expect(second.session.selecting && second.session.candidates.allSatisfy { $0.key.reading == "かいしゃ" })
        #expect(first.session.candidates.isEmpty && second.client.inserted.isEmpty)
    }
    @Test func manyKeysNeverLineUp() async throws {
        let engine = SlowEngine(), h = try SessionFixture(engine: engine, automaticSuggestionsEnabled: { true }, liveConversionEnabled: { true })
        for _ in 0..<60 { h.type("ka"); try await Task.sleep(for: .milliseconds(2)) }
        #expect(await engine.longestQueue <= 2)
        h.press(53); h.press(53); await h.session.waitForIdle()
        #expect(h.session.reading.isEmpty)
    }
}
