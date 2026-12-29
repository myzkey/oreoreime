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
    private let clock: LocalClock
    private let addresses: (any AddressLookup)?
    public init(engine: any ConversionEngine, store: any PolicySnapshotReading, clock: LocalClock = .system, addresses: (any AddressLookup)? = nil) {
        self.engine = engine; self.store = store; self.clock = clock; self.addresses = addresses
    }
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
        // Neither moves what the reading ordinarily converts to.
        let result = Calculation.result(of: normalized).map { [$0] } ?? []
        let found = result.isEmpty ? PostalCode.digits(of: normalized).flatMap { addresses?.addresses(postalCode: $0) } ?? [] : []
        let direct = result + found
        let made = direct.isEmpty ? DateConversion.candidates(for: normalized, clock: clock) : direct
        func offered(_ surfaces: [String]) throws -> [Candidate] {
            try surfaces.enumerated().map {
                Candidate(key: try CandidateKey(reading: normalized, surface: $1), span: TextSpan(count: normalized.count), engineRank: 100 + $0)
            }
        }
        let momentary = try offered(made), faces = try offered(Kaomoji.candidates(for: normalized))
        var pool: [Candidate] = []
        for limit in [30, 60, 100] {
            pool = try await engine.candidates(reading: normalized, limit: limit)
            pool += snapshot.dictionary.filter { $0.key.reading == normalized }.map {
                Candidate(key: $0.key, span: TextSpan(count: normalized.count), engineRank: 100, isDictionary: true)
            }
            pool += remembered
            let ranked = RankingPolicy.rank(pool, snapshot: snapshot)
            if ranked.count >= 9 || limit == 100 {
                var shown = Self.offering(faces, at: Kaomoji.place(for: normalized), in: ranked, snapshot: snapshot)
                shown = Self.offering(momentary, at: direct.isEmpty ? 3 : 1, in: shown, snapshot: snapshot)
                return ConversionResult(candidates: shown, policyRevision: snapshot.revision)
            }
        }
        return ConversionResult(candidates: [], policyRevision: snapshot.revision)
    }
    /// Below the ordinary candidates, so that they are only ever chosen on purpose.
    private static func offering(_ extra: [Candidate], at index: Int, in ranked: [Candidate], snapshot: PolicySnapshot) -> [Candidate] {
        guard !extra.isEmpty else { return ranked }
        let known = Set(ranked.map(\.key))
        let new = extra.filter { !known.contains($0.key) && !snapshot.isBlocked($0.key) }
        func pinned(_ candidate: Candidate) -> Bool { snapshot.rules[candidate.key].map { $0.enabled && $0.kind == .pin } ?? false }
        var result = ranked
        result.insert(contentsOf: new.filter { !pinned($0) }, at: min(index, ranked.count))
        return new.filter(pinned) + result
    }
}

/// Each request carries a session generation. Results never survive an edit, commit or focus change.
@MainActor public final class RevisionGate {
    public private(set) var revision: UInt64 = 0
    public init() {}
    @discardableResult public func invalidate() -> UInt64 { revision &+= 1; return revision }
    public func accepts(_ value: UInt64) -> Bool { value == revision }
}
