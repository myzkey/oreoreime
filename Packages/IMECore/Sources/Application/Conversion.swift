import Foundation
import Domain

public protocol ConversionEngine: Sendable {
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) async throws -> [Candidate]
    /// How written text may be read, likeliest first; none when that is not known.
    func readings(of text: String, limit: Int, privacy: RequestPrivacy) async throws -> [String]
    /// The best spelling of each reading and its cost, lower being more natural.
    /// Costs are only comparable within one call; none when that is not known.
    func compare(_ readings: [String], privacy: RequestPrivacy) async throws -> [ReadingCost]
    /// Nothing is to be left of the requests that were made until now. Their marks
    /// said that they may be kept, and that has changed.
    func forgetRequests() async
}
public struct ReadingCost: Equatable, Sendable {
    public let surface: String, cost: Double
    public init(surface: String, cost: Double) { self.surface = surface; self.cost = cost }
}
public extension ConversionEngine {
    func readings(of text: String, limit: Int, privacy: RequestPrivacy) async throws -> [String] { [] }
    func compare(_ readings: [String], privacy: RequestPrivacy) async throws -> [ReadingCost] { [] }
    func forgetRequests() async {}
}
public struct ConversionResult: Sendable {
    public let candidates: [Candidate]
    public let policyRevision: UInt64
}

public struct ConversionService: Sendable {
    public let engine: any ConversionEngine
    public let store: any PolicySnapshotReading
    private let privacy: RequestPrivacy
    private let clock: LocalClock
    private let addresses: (any AddressLookup)?
    private let loanwords: (any LoanwordLookup)?
    private let personal: PersonalData
    private let options: ConversionOptions
    /// `options` are those of the application; they narrow `personal` further.
    /// `privacy` goes to the engine with every request.
    public init(engine: any ConversionEngine, store: any PolicySnapshotReading, privacy: RequestPrivacy, clock: LocalClock = .system, addresses: (any AddressLookup)? = nil, loanwords: (any LoanwordLookup)? = nil, personal: PersonalData = .all, options: ConversionOptions = .all) {
        self.personal = personal; self.options = options
        self.engine = engine; self.store = store; self.privacy = privacy; self.clock = clock; self.addresses = addresses; self.loanwords = loanwords
    }
    public func policy() async throws -> PolicySnapshot {
        try await store.snapshot().limited(to: personal).limited(by: options)
    }
    /// Readings of written text, for converting it again. How the user has written
    /// or registered it before says more than the dictionary.
    public func readings(of text: String) async throws -> [String] {
        let written = text.precomposedStringWithCanonicalMapping
        let snapshot = try await policy()
        let chosen = snapshot.useLearning ? snapshot.statistics.values.filter { $0.key.surface == written && $0.positiveCount > 0 } : []
        let own = snapshot.dictionary.map(\.key).filter { $0.surface == written }.map(\.reading)
            + chosen.sorted { ($1.positiveCount, $0.key.reading) < ($0.positiveCount, $1.key.reading) }.map(\.key.reading)
        let known = try await engine.readings(of: written, limit: 5, privacy: privacy)
        var seen = Set<String>()
        return (own + known).filter { seen.insert($0).inserted }
    }
    /// `typed` are the keys behind the reading, offered as they are, and `previous`
    /// is the phrase that it follows.
    public func convert(_ reading: String, typed: String? = nil, after previous: String? = nil) async throws -> ConversionResult {
        let normalized = try CandidateKey(reading: reading, surface: reading).reading
        let snapshot = try await policy()
        // Personal confirmations remain useful when a replacement engine no
        // longer emits that spelling. They are not user-dictionary entries and
        // still pass through the same exclusion/pin policy below.
        let remembered = snapshot.useLearning ? snapshot.statistics.values.filter {
            $0.key.reading == normalized && $0.positiveCount > 0
        }.map {
            Candidate(key: $0.key, span: TextSpan(count: normalized.count), engineRank: 100)
        } : []
        // Neither moves what the reading ordinarily converts to.
        let result = Calculation.result(of: normalized).map { [$0] + (NumberFormat.grouped($0).map { [$0] } ?? []) } ?? []
        let found = result.isEmpty ? PostalCode.digits(of: normalized).flatMap { addresses?.addresses(postalCode: $0) } ?? [] : []
        // A number's other forms come after the addresses that it may be the code of.
        let direct = result + found + (result.isEmpty ? NumberFormat.candidates(for: normalized) : [])
        let made = direct.isEmpty ? DateConversion.candidates(for: normalized, clock: clock) : direct
        func offered(_ surfaces: [String]) throws -> [Candidate] {
            try surfaces.enumerated().map {
                Candidate(key: try CandidateKey(reading: normalized, surface: $1), span: TextSpan(count: normalized.count), engineRank: 100 + $0)
            }
        }
        let english = try offered(options.offersEnglish ? loanwords?.spellings(reading: normalized) ?? [] : [])
        let latin = try offered(typed.map { [$0] } ?? [])
        let momentary = try offered(made), faces = try offered(options.offersKaomoji ? Kaomoji.candidates(for: normalized) : [])
        var pool: [Candidate] = []
        for limit in [30, 60, 100] {
            pool = try await engine.candidates(reading: normalized, limit: limit, privacy: privacy)
            // An imported dictionary may have any number of words for one reading.
            pool += snapshot.dictionary.lazy.filter { $0.key.reading == normalized }.prefix(500).map {
                Candidate(key: $0.key, span: TextSpan(count: normalized.count), engineRank: 100, isDictionary: true)
            }
            pool += remembered
            let ranked = RankingPolicy.rank(pool, snapshot: snapshot, after: previous)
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
                return ConversionResult(candidates: Self.marking(shown, reading: normalized, snapshot: snapshot), policyRevision: snapshot.revision)
            }
        }
        return ConversionResult(candidates: [], policyRevision: snapshot.revision)
    }
    /// Marks each word that the user registered under this reading, whether it came
    /// from their dictionary or the engine offered it as well. Whatever the policy
    /// leaves out, as in private input without the dictionary, is not marked.
    static func marking(_ candidates: [Candidate], reading: String, snapshot: PolicySnapshot) -> [Candidate] {
        var registered: [String: String] = [:]
        for entry in snapshot.dictionary where entry.key.reading == reading && registered[entry.key.surface] == nil {
            registered[entry.key.surface] = entry.annotation
        }
        guard !registered.isEmpty else { return candidates }
        return candidates.map { candidate in
            guard candidate.key.reading == reading, candidate.corrected == nil, candidate.snippet == nil,
                  let annotation = registered[candidate.key.surface] else { return candidate }
            return candidate.registered(annotation)
        }
    }
    /// What is offered while typing: the first page, without the candidates that
    /// the engine doubts. Nothing comes up in their place, so the page may be
    /// shorter; conversion shows them all again. The first candidate, the reading
    /// in kana, and what the user registered, chose or gave a rule are kept.
    public static func suggestions(_ candidates: [Candidate], snapshot: PolicySnapshot, page: Int = 8) -> [Candidate] {
        func hidden(_ index: Int, _ candidate: Candidate) -> Bool {
            guard index > 0, index < page, candidate.doubted, candidate.corrected == nil, candidate.snippet == nil else { return false }
            let reading = candidate.key.reading
            if candidate.key.surface == reading || candidate.key.surface == reading.applyingTransform(.hiraganaToKatakana, reverse: false) { return false }
            return !snapshot.vouches(for: candidate.key)
        }
        let kept = candidates.enumerated().filter { !hidden($0.offset, $0.element) }.map(\.element)
        return kept.count == candidates.count ? candidates : Array(kept.prefix(page - (candidates.count - kept.count)))
    }
    /// What was probably meant, when the reading as typed makes much less sense.
    /// Nothing for a reading that the user has registered or chosen a word for.
    public func corrections(of reading: String, among likely: [Misreading.Correction]) async throws -> [Candidate] {
        let normalized = try CandidateKey(reading: reading, surface: reading).reading
        guard !likely.isEmpty else { return [] }
        let snapshot = try await policy()
        guard !snapshot.dictionary.contains(where: { $0.key.reading == normalized }),
              !snapshot.useLearning || !snapshot.statistics.values.contains(where: { $0.key.reading == normalized && $0.positiveCount > 0 }) else { return [] }
        let costs = try await engine.compare([normalized] + likely.map(\.reading), privacy: privacy)
        guard costs.count == likely.count + 1, let original = costs.first else { return [] }
        // The engine lets letters pass, but here they are what went wrong.
        let letters = Double(normalized.filter(\.isASCII).count)
        let worth = zip(likely, costs.dropFirst()).compactMap { correction, found -> (gain: Double, correction: Misreading.Correction)? in
            let gain = original.cost + 25 * letters - found.cost
            let needed = correction.cost == 0 ? -10 : max(8 + 10 * correction.cost, 0.2 * original.cost)
            // Letters may have been meant, so what replaces them has to be good.
            guard gain >= needed, letters == 0 || found.cost <= 9 * Double(correction.reading.count) + 14, found.surface != original.surface else { return nil }
            return (gain - 10 * correction.cost + (correction.cost == 0 ? 100 : 0), correction)
        }.sorted { ($1.gain, $0.correction.reading) < ($0.gain, $1.correction.reading) }
        var seen = Set<String>(), result: [Candidate] = []
        // A second one only when it is about as likely as the first.
        for (gain, correction) in worth.prefix(4) where result.count < 2 && gain >= worth[0].gain - 12 {
            let right = correction.reading
            // The word that converting the right reading gives, with the user's own choices.
            var word = correction.surface
            if word == nil { word = try await convert(right).candidates.first?.key.surface }
            guard let surface = word, surface != original.surface, surface != normalized, seen.insert(surface).inserted else { continue }
            let corrected = try CandidateKey(reading: right, surface: surface)
            guard !snapshot.isBlocked(corrected) else { continue }
            result.append(Candidate(key: try CandidateKey(reading: normalized, surface: surface), span: TextSpan(count: normalized.count), engineRank: 100, corrected: corrected))
        }
        return result
    }
    /// Third, or further down when the user is already there. Rules for the
    /// reading as typed apply.
    public static func adding(_ corrections: [Candidate], to candidates: [Candidate], after selected: Int = 0, snapshot: PolicySnapshot) -> [Candidate] {
        corrections.reversed().reduce(candidates) { shown, correction in
            let rule = snapshot.rules[correction.key].flatMap { $0.enabled ? $0.kind : nil }
            let index = rule == .demote ? shown.count : max(rule == .boost ? 1 : 2, selected + 1)
            guard !shown.prefix(index + 1).contains(where: { $0.key == correction.key }) else { return shown }
            return offering([correction], at: index, in: shown.filter { $0.key != correction.key }, snapshot: snapshot)
        }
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
