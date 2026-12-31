import Foundation
import Testing
import Domain
import Application
import Infrastructure
import ProcessEngine
import QualityObservation

/// Answers with made-up words; how many depends on the reading.
private actor MadeUpEngine: TraceableEngine {
    enum Trouble { case none, noAnswer, noTrace }
    let count: Int, trouble: Trouble
    init(count: Int = 100, trouble: Trouble = .none) { self.count = count; self.trouble = trouble }
    private func words(_ reading: String, _ limit: Int) -> [String] { (0..<min(count, limit)).map { "\(reading)語\($0)" } }
    func trace(reading: String, limit: Int) throws -> EngineTrace {
        if trouble != .none { throw EngineError.timedOut }
        let ranked = words(reading, limit)
        return EngineTrace(decoder: ranked.reversed(), ranked: ranked, origins: ranked.indices.map { $0 == 1 ? "emoji" : "search" }, milliseconds: ["search": 1, "worker": 2])
    }
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) throws -> [Candidate] {
        if trouble == .noAnswer { throw EngineError.timedOut }
        return try words(reading, limit).enumerated().map { Candidate(key: try CandidateKey(reading: reading, surface: $1), span: TextSpan(count: reading.count), engineRank: $0) }
    }
    func compare(_ readings: [String], privacy: RequestPrivacy) -> [ReadingCost] {
        readings.map { ReadingCost(surface: $0 == "うろおぼえ" ? "うろ覚え" : $0, cost: $0 == "うろおぼえ" ? 10 : 200) }
    }
}
private extension ProbeAnswer {
    func observation(_ mode: ProbeMode, _ stage: Stage, limit: Int? = nil) -> Observation? { observations.first { $0.mode == mode && $0.stage == stage && (limit == nil || $0.limit == limit) } }
    func surfaces(_ mode: ProbeMode, _ stage: Stage) -> [String]? { observation(mode, stage)?.candidates.map(\.surface) }
}

@Suite("候補の観測", .timeLimit(.minutes(1))) @MainActor struct QualityObserverTests {
    @Test func stagesAndWaysToAskAreKeptApart() async throws {
        let answer = try await QualityObserver(engine: MadeUpEngine()).answer(ProbeRequest(id: "a", keys: "soshiki"))
        #expect(answer.reading == "そしき" && answer.unfinished.isEmpty && answer.error == nil)
        #expect(answer.surfaces(.diagnostic, .decoder)?.first == "そしき語99" && answer.surfaces(.diagnostic, .ranked)?.first == "そしき語0")
        #expect(answer.observation(.diagnostic, .ranked)?.candidates.count == 100)
        // The app asks for fewer, and only once when these are enough.
        #expect(answer.observations.filter { $0.mode == .suggestion && $0.stage == .ranked }.map(\.limit) == [30])
        #expect(answer.surfaces(.suggestion, .ranked) == (0..<30).map { "そしき語\($0)" })
        #expect(answer.surfaces(.suggestion, .presented)?[7] == "soshiki" && answer.observation(.suggestion, .presented)?.candidates[7].origin == "typed")
        #expect(answer.surfaces(.conversion, .presented) == answer.surfaces(.suggestion, .presented))
        // Taking over what is shown asks nothing again, and origins are still known.
        #expect(answer.observation(.handover, .ranked) == nil)
        #expect(answer.observation(.handover, .presented)?.candidates == answer.observation(.suggestion, .presented)?.candidates)
        #expect(answer.observation(.handover, .presented)?.candidates[1].origin == "emoji")
        #expect(answer.stages == ["search": 1, "worker": 2])
    }
    @Test func theAppAsksAgainForMoreWhenThereAreFew() async throws {
        let answer = try await QualityObserver(engine: MadeUpEngine(count: 3)).answer(ProbeRequest(id: "a", reading: "そしき", modes: [.conversion]))
        #expect(answer.observations.map(\.limit) == [30, 60, 100, 100] && answer.observations.last?.stage == .presented)
    }
    @Test func theLimitIsOnlyForAskingDirectly() async throws {
        let answer = try await QualityObserver(engine: MadeUpEngine()).answer(ProbeRequest(id: "a", reading: "そしき", modes: [.diagnostic, .conversion], limit: 5))
        #expect(answer.observation(.diagnostic, .ranked, limit: 5)?.candidates.count == 5 && answer.observation(.conversion, .ranked)?.limit == 30)
    }
    @Test func theSameInputGivesTheSameAnswer() async throws {
        let observer = QualityObserver(engine: MadeUpEngine())
        let first = try await observer.answer(ProbeRequest(id: "a", keys: "kyou")), between = try await observer.answer(ProbeRequest(id: "b", keys: "uruoboe")), again = try await observer.answer(ProbeRequest(id: "a", keys: "kyou"))
        #expect(first == again && first != between)
        // Dates come from a clock that stands still.
        #expect(first.observation(.conversion, .presented)?.candidates.contains(ObservedCandidate(reading: "きょう", surface: "2026/01/15", origin: "date")) == true)
    }
    @Test func correctionsAreSeenAsAnotherList() async throws {
        let answer = try await QualityObserver(engine: MadeUpEngine()).answer(ProbeRequest(id: "a", keys: "uruoboe"))
        for mode in [ProbeMode.suggestion, .conversion] {
            #expect(answer.surfaces(mode, .presented)?.contains("うろ覚え") == false)
            #expect(answer.observation(mode, .corrected)?.candidates[2] == ObservedCandidate(reading: "うるおぼえ", surface: "うろ覚え", origin: "correction"))
        }
    }
    @Test func unfinishedLettersAreNotPartOfWhatIsSuggested() async throws {
        let observer = QualityObserver(engine: MadeUpEngine()), answer = try await observer.answer(ProbeRequest(id: "a", keys: "kaigis"))
        #expect(answer.reading == "かいぎ" && answer.unfinished == "s")
        #expect(answer.observation(.suggestion, .presented)?.reading == "かいぎ" && answer.observation(.conversion, .presented)?.reading == "かいぎs")
        #expect(try await observer.answer(ProbeRequest(id: "a", keys: "nihon")).reading == "にほん")
        let letter = try await observer.answer(ProbeRequest(id: "a", keys: "k"))
        #expect(letter.reading.isEmpty && letter.unfinished == "k" && letter.observations.isEmpty && letter.error == nil)
    }
    @Test func nothingFoundAndNoAnswerAreDifferent() async throws {
        let none = try await QualityObserver(engine: MadeUpEngine(count: 0)).answer(ProbeRequest(id: "a", reading: "そしき", modes: [.diagnostic]))
        #expect(none.observations.count == 2 && none.observations.allSatisfy { $0.candidates.isEmpty && $0.error == nil })
        let failed = try await QualityObserver(engine: MadeUpEngine(trouble: .noAnswer)).answer(ProbeRequest(id: "a", reading: "そしき"))
        #expect(!failed.observations.isEmpty && failed.observations.allSatisfy { $0.error != nil && $0.candidates.isEmpty })
        // One way of asking may fail alone.
        let partly = try await QualityObserver(engine: MadeUpEngine(trouble: .noTrace)).answer(ProbeRequest(id: "a", reading: "そしき"))
        #expect(partly.observation(.diagnostic, .ranked)?.error != nil && partly.observation(.conversion, .presented)?.error == nil)
    }
    @Test(arguments: [ProbeRequest(id: "a"), ProbeRequest(id: "a", reading: ""), ProbeRequest(id: "a", reading: "あ", keys: "a"), ProbeRequest(id: "a", keys: "a\n"), ProbeRequest(id: "a", reading: "あ", limit: 0), ProbeRequest(id: "a", reading: "あ", limit: 101), ProbeRequest(id: "a", reading: String(repeating: "あ", count: 257))])
    func unusableInputIsRefused(request: ProbeRequest) async throws {
        let answer = try await QualityObserver(engine: MadeUpEngine()).answer(request)
        #expect(answer.error != nil && answer.observations.isEmpty)
    }
    @Test func recordedAnswersGoThroughTheApp() async throws {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID()).jsonl")
        defer { try? FileManager.default.removeItem(at: file) }
        try Data(#"{"version":1}"#.utf8 + [10] + #"{"id":"a","reading":"そしき","candidates":["組織","葬式"]}"#.utf8).write(to: file)
        let observer = QualityObserver(engine: try #require(RecordedEngine(url: file)))
        let answer = try await observer.answer(ProbeRequest(id: "a", keys: "soshiki"))
        #expect(answer.surfaces(.diagnostic, .ranked) == ["組織", "葬式"] && answer.surfaces(.conversion, .presented)?.prefix(2) == ["組織", "葬式"])
        // What was not recorded is no empty answer.
        #expect(try await observer.answer(ProbeRequest(id: "b", reading: "ほか")).observation(.diagnostic, .ranked)?.error != nil)
        for damaged in ["", #"{"version":1}"#, "not JSON"] {
            try Data(damaged.utf8).write(to: file)
            #expect(RecordedEngine(url: file) == nil)
        }
        #expect(RecordedEngine(url: file.appendingPathExtension("missing")) == nil)
    }
    @Test func aRequestCanBeGivenUp() async throws {
        let observer = QualityObserver(engine: MadeUpEngine()), task = Task { try await observer.answer(ProbeRequest(id: "a", keys: "soshiki", modes: [.conversion])) }
        task.cancel()
        await #expect(throws: CancellationError.self) { try await task.value }
        #expect(try await !observer.answer(ProbeRequest(id: "b", keys: "soshiki")).observations.isEmpty)
    }
}
