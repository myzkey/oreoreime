import Foundation
import Domain
import Application
import Infrastructure
import ProcessEngine

/// Answers with what the engine once answered, so that the parts after it can be
/// checked where there is no engine. One JSON object in each line; those without
/// candidates say where the rest is from.
public struct RecordedEngine: TraceableEngine {
    private struct Line: Decodable { let reading: String?, candidates: [String]? }
    private let answers: [String: [String]]
    public init?(url: URL) {
        guard let text = try? String(contentsOf: url, encoding: .utf8) else { return nil }
        var answers: [String: [String]] = [:]
        for line in text.split(separator: "\n") {
            guard let line = try? JSONDecoder().decode(Line.self, from: Data(line.utf8)) else { return nil }
            if let reading = line.reading, let candidates = line.candidates { answers[reading] = candidates }
        }
        if answers.isEmpty { return nil }
        self.answers = answers
    }
    public func trace(reading: String, limit: Int) throws -> EngineTrace {
        guard let found = answers[reading]?.prefix(limit) else { throw EngineError.unavailable("not recorded") }
        return EngineTrace(decoder: Array(found), ranked: Array(found), origins: found.map { _ in "recorded" }, milliseconds: [:])
    }
    /// Nothing for the readings on the way to the one that was recorded.
    public func candidates(reading: String, limit: Int, privacy: RequestPrivacy) throws -> [Candidate] {
        try (answers[reading] ?? []).prefix(limit).enumerated().map { Candidate(key: try CandidateKey(reading: reading, surface: $1), span: TextSpan(count: reading.count), engineRank: $0) }
    }
}
