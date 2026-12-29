import Foundation
import Domain

public protocol ConversionEngine: Sendable {
    func candidates(reading: String, limit: Int) async throws -> [Candidate]
}
public struct ConversionResult: Sendable {
    public let candidates: [Candidate]
    public let policyRevision: UInt64
}

public struct ConversionService: Sendable {
    public let engine: any ConversionEngine
    public let store: any PolicySnapshotReading
    public init(engine: any ConversionEngine, store: any PolicySnapshotReading) { self.engine = engine; self.store = store }
    public func convert(_ reading: String) async throws -> ConversionResult {
        let normalized = try CandidateKey(reading: reading, surface: reading).reading
        let snapshot = try await store.snapshot()
        // Personal confirmations remain useful when a replacement engine no
        // longer emits that spelling. They are not user-dictionary entries and
        // still pass through the same exclusion/pin policy below.
        let remembered = snapshot.useLearning ? snapshot.statistics.values.filter {
            $0.key.reading == normalized && $0.positiveCount > 0
        }.map {
            Candidate(key: $0.key, span: TextSpan(count: normalized.count), engineRank: 100)
        } : []
        let calculated = try Calculation.result(of: normalized).map {
            [Candidate(key: try CandidateKey(reading: normalized, surface: $0), span: TextSpan(count: normalized.count), engineRank: 100)]
        } ?? []
        var pool: [Candidate] = []
        for limit in [30, 60, 100] {
            pool = try await engine.candidates(reading: normalized, limit: limit)
            pool += snapshot.dictionary.filter { $0.key.reading == normalized }.map {
                Candidate(key: $0.key, span: TextSpan(count: normalized.count), engineRank: 100, isDictionary: true)
            }
            pool += remembered
            let ranked = Self.offeringCalculation(in: RankingPolicy.rank(pool + calculated, snapshot: snapshot))
            if ranked.count >= 9 || limit == 100 { return ConversionResult(candidates: ranked, policyRevision: snapshot.revision) }
        }
        return ConversionResult(candidates: [], policyRevision: snapshot.revision)
    }
    /// Right below the expression, which stays the default. A pinned result is
    /// already first.
    private static func offeringCalculation(in ranked: [Candidate]) -> [Candidate] {
        guard let index = ranked.firstIndex(where: \.key.isCalculation), index > 1 else { return ranked }
        var result = ranked
        result.insert(result.remove(at: index), at: 1)
        return result
    }
}

/// Each request carries a session generation. Results never survive an edit, commit or focus change.
@MainActor public final class RevisionGate {
    public private(set) var revision: UInt64 = 0
    public init() {}
    @discardableResult public func invalidate() -> UInt64 { revision &+= 1; return revision }
    public func accepts(_ value: UInt64) -> Bool { value == revision }
}
