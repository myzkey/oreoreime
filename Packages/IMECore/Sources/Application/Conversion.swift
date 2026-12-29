import Foundation
import Domain

public protocol ConversionEngine: Sendable {
    func candidates(reading: String, limit: Int) async throws -> [Candidate]
    /// How written text may be read, likeliest first; none when that is not known.
    func readings(of text: String, limit: Int) async throws -> [String]
}
public extension ConversionEngine {
    func readings(of text: String, limit: Int) async throws -> [String] { [] }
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
    private let loanwords: (any LoanwordLookup)?
    public init(engine: any ConversionEngine, store: any PolicySnapshotReading, clock: LocalClock = .system, addresses: (any AddressLookup)? = nil, loanwords: (any LoanwordLookup)? = nil) {
        self.engine = engine; self.store = store; self.clock = clock; self.addresses = addresses; self.loanwords = loanwords
    }
    /// Readings of written text, for converting it again. How the user has written
    /// or registered it before says more than the dictionary.
    public func readings(of text: String) async throws -> [String] {
        let written = text.precomposedStringWithCanonicalMapping
        let snapshot = try await store.snapshot()
        let chosen = snapshot.useLearning ? snapshot.statistics.values.filter { $0.key.surface == written && $0.positiveCount > 0 } : []
        let own = snapshot.dictionary.map(\.key).filter { $0.surface == written }.map(\.reading)
            + chosen.sorted { ($1.positiveCount, $0.key.reading) < ($0.positiveCount, $1.key.reading) }.map(\.key.reading)
        let known = try await engine.readings(of: written, limit: 5)
        var seen = Set<String>()
        return (own + known).filter { seen.insert($0).inserted }
    }
    /// `typed` are the keys behind the reading, offered as they are.
    public func convert(_ reading: String, typed: String? = nil) async throws -> ConversionResult {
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
        let english = try offered(loanwords?.spellings(reading: normalized) ?? [])
        let latin = try offered(typed.map { [$0] } ?? [])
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
                if !english.isEmpty {
                    // Right after the katakana when that comes first. Otherwise the
                    // reading is an ordinary word, which keeps its whole first page.
                    let katakana = normalized.applyingTransform(.hiraganaToKatakana, reverse: false)
                    let first = ranked.first { word in !english.contains { $0.key == word.key } }
                    shown = Self.raising(english, to: first?.key.surface == katakana ? 2 : 8, in: shown, snapshot: snapshot)
                }
                shown = Self.offering(momentary, at: direct.isEmpty ? 3 : 1, in: shown, snapshot: snapshot)
                if let typed = latin.first, !ranked.isEmpty {
                    // Letters left over mean that this was not Japanese. Otherwise the
                    // last place of the first page, so that it always has the same number.
                    let place = normalized.contains { $0.isASCII && $0.isLetter } ? 1 : typed.key.surface.count <= 16 ? 7 : shown.count
                    shown = Self.raising(latin, to: place, in: shown, snapshot: snapshot)
                }
                return ConversionResult(candidates: shown, policyRevision: snapshot.revision)
            }
        }
        return ConversionResult(candidates: [], policyRevision: snapshot.revision)
    }
    /// Like `offering`, for words that the engine may know too, further down. One
    /// with a rule of its own stays where the rule put it.
    private static func raising(_ extra: [Candidate], to index: Int, in ranked: [Candidate], snapshot: PolicySnapshot) -> [Candidate] {
        let above = Set(ranked.prefix(index + 1).map(\.key))
        let raised = Set(extra.map(\.key).filter { !above.contains($0) && snapshot.rules[$0]?.enabled != true })
        return offering(extra, at: index, in: ranked.filter { !raised.contains($0.key) }, snapshot: snapshot)
    }
    /// Below the ordinary candidates, so that they are only ever chosen on purpose.
    private static func offering(_ extra: [Candidate], at index: Int, in ranked: [Candidate], snapshot: PolicySnapshot) -> [Candidate] {
        guard !extra.isEmpty else { return ranked }
        let known = Set(ranked.map(\.key))
        let new = extra.filter { !known.contains($0.key) && !snapshot.isBlocked($0.key) }
        func pinned(_ candidate: Candidate) -> Bool { snapshot.rules[candidate.key].map { $0.enabled && $0.kind == .pin } ?? false }
        var result = ranked
        result.insert(contentsOf: new.filter { !pinned($0) }, at: min(index, result.count))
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
