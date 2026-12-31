import Foundation
import Domain
import Application

public enum EngineError: Error, Equatable { case disconnected, invalidResponse, inputTooLong, invalidRequest, timedOut, unavailable(String) }

/// What an engine is asked, whether it runs in a process of its own or in this
/// one. The limits are those of the engine.
package struct WorkerRequest: Codable {
    package var id: UInt64 = 0
    package let reading: String
    package let limit: Int
    package var written: Bool? = nil
    package var among: [String]? = nil
    package var timed: Bool? = nil
    /// Also what the search found before it was ranked, for development tools.
    package var trace: Bool? = nil
    /// For an engine that is not followed by a ranking model.
    package var final: Bool? = nil
    /// Set only when true, so that other requests stay as they are.
    package var protected: Bool? = nil, `private`: Bool? = nil

    package func marked(_ privacy: RequestPrivacy) -> WorkerRequest {
        var request = self
        request.protected = privacy.isProtected ? true : nil; request.private = privacy.isPrivate ? true : nil
        return request
    }

    package static func candidates(reading: String, limit: Int) throws -> WorkerRequest {
        guard reading.count <= 256 else { throw EngineError.inputTooLong }
        guard !reading.isEmpty, (1...100).contains(limit) else { throw EngineError.invalidRequest }
        return WorkerRequest(reading: reading, limit: limit)
    }
    package static func readings(of text: String, limit: Int) throws -> WorkerRequest {
        // The engine counts code points.
        guard text.unicodeScalars.count <= 100 else { throw EngineError.inputTooLong }
        guard !text.isEmpty, !text.contains("\0"), (1...100).contains(limit) else { throw EngineError.invalidRequest }
        return WorkerRequest(reading: text, limit: limit, written: true)
    }
    package static func compare(_ readings: [String]) throws -> WorkerRequest {
        guard (2...160).contains(readings.count), readings.allSatisfy({ !$0.isEmpty && !$0.contains("\0") && $0.unicodeScalars.count <= 24 }) else { throw EngineError.invalidRequest }
        return WorkerRequest(reading: readings[0], limit: readings.count, among: Array(readings.dropFirst()))
    }
}
package struct WorkerResponse: Codable {
    /// How many characters of the reading a phrase covers, and its spelling.
    package struct Phrase: Codable {
        package let count: Int, surface: String
        package init(from decoder: any Decoder) throws {
            var values = try decoder.unkeyedContainer()
            count = try values.decode(Int.self); surface = try values.decode(String.self)
        }
        package func encode(to encoder: any Encoder) throws {
            var values = encoder.unkeyedContainer()
            try values.encode(count); try values.encode(surface)
        }
    }
    package let surfaces: [String]
    package var id: UInt64? = nil
    package var cancelled: Bool? = nil
    package var costs: [Double]? = nil
    /// Milliseconds spent on each stage, when the request asked for them.
    package var timings: [String: Double]? = nil
    package var phrases: [[Phrase]?]? = nil
    package var decoder: [String]? = nil
    package var origins: [String]? = nil
    /// Places that the list shown while typing leaves out, as the ranking doubts them.
    package var doubted: [Int]? = nil
    /// Phrases that do not add up to the candidate are ignored: they only help editing.
    package func phrases(at index: Int, reading: String) -> [CandidateKey] {
        guard let phrases, phrases.indices.contains(index), let found = phrases[index], found.count > 1,
              found.allSatisfy({ $0.count > 0 && $0.count <= 256 && !$0.surface.isEmpty }) else { return [] }
        let scalars = Array(reading.unicodeScalars)
        guard found.reduce(0, { $0 + $1.count }) == scalars.count, found.map(\.surface).joined() == surfaces[index] else { return [] }
        var start = 0, result: [CandidateKey] = []
        for phrase in found {
            var text = String.UnicodeScalarView(); text.append(contentsOf: scalars[start..<(start + phrase.count)])
            guard let key = try? CandidateKey(reading: String(text), surface: phrase.surface) else { return [] }
            result.append(key); start += phrase.count
        }
        return result
    }
    package var workerPeakResidentBytes: Int? = nil
    package static func decoded(_ data: Data, for request: WorkerRequest) throws -> WorkerResponse {
        guard let response = try? JSONDecoder().decode(WorkerResponse.self, from: data),
              response.surfaces.count <= request.limit, response.surfaces.allSatisfy({ !$0.isEmpty }) else { throw EngineError.invalidResponse }
        return response
    }
    /// Spellings go into other applications, some of which act on control characters.
    private static func usable(_ surface: String) -> Bool {
        surface.unicodeScalars.count <= 2_000 && !surface.unicodeScalars.contains { $0.properties.generalCategory == .control }
    }
    package func candidates(reading: String) throws -> [Domain.Candidate] {
        // The first is never left out.
        let doubted = Set(doubted ?? []).subtracting([0])
        return try surfaces.enumerated().compactMap { rank, surface in
            guard Self.usable(surface) else { return nil }
            return Domain.Candidate(key: try CandidateKey(reading: reading, surface: surface), span: TextSpan(count: reading.count),
                             engineRank: rank, phrases: phrases(at: rank, reading: reading), doubted: doubted.contains(rank))
        }
    }
    package func comparison(of readings: [String]) throws -> [ReadingCost] {
        guard let costs, costs.count == readings.count, surfaces.count == readings.count, costs.allSatisfy(\.isFinite), surfaces.allSatisfy(Self.usable) else { throw EngineError.invalidResponse }
        return zip(surfaces, costs).map { ReadingCost(surface: $0, cost: $1) }
    }
}
