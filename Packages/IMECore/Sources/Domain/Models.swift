import Foundation

public enum ValidationError: Error { case emptyText, invalidWeight }

public struct CandidateKey: Hashable, Codable, Sendable {
    public let reading: String
    public let surface: String
    public init(reading: String, surface: String) throws {
        // ICU's reverse kana transform expands ー to the preceding vowel
        // (まーじ → まあじ), the half-width one too. Preserve it as part of the
        // exact reading key.
        let normalized = reading.precomposedStringWithCanonicalMapping
            .replacingOccurrences(of: "ｰ", with: "ー")
            .components(separatedBy: "ー")
            .map { $0.applyingTransform(.hiraganaToKatakana, reverse: true) ?? $0 }
            .joined(separator: "ー")
        guard !normalized.isEmpty, !surface.isEmpty else { throw ValidationError.emptyText }
        self.reading = normalized.precomposedStringWithCanonicalMapping
        self.surface = surface.precomposedStringWithCanonicalMapping
    }
}

public struct TextSpan: Hashable, Sendable {
    public let start: Int
    public let count: Int
    public init(start: Int = 0, count: Int) { self.start = start; self.count = count }
}

public struct Candidate: Hashable, Sendable, Identifiable {
    public struct ID: Hashable, Sendable {
        public let key: CandidateKey
        public let span: TextSpan
    }
    public let key: CandidateKey
    public let span: TextSpan
    public let engineRank: Int
    public let isDictionary: Bool
    /// The parts that can be corrected one at a time; empty when unknown.
    public let phrases: [CandidateKey]
    /// Set when the reading seems mistyped: the word under the reading it really has.
    public let corrected: CandidateKey?
    /// Set for a snippet, which the surface only names.
    public let snippet: Snippet?
    /// Said beside the surface instead of how a snippet begins.
    public let detail: String?
    /// Set when the engine doubts that this is Japanese at all. It is then not
    /// offered while typing, but conversion still shows it.
    public let doubted: Bool
    /// Set when the user registered this very word in their own dictionary: the
    /// annotation given to it, empty when there is none. An entry counts even when
    /// the engine knows the same word too.
    public let registration: String?
    public var isRegistered: Bool { registration != nil }
    public var id: ID { ID(key: key, span: span) }
    public init(key: CandidateKey, span: TextSpan, engineRank: Int, isDictionary: Bool = false, phrases: [CandidateKey] = [], corrected: CandidateKey? = nil, snippet: Snippet? = nil, detail: String? = nil, doubted: Bool = false, registration: String? = nil) {
        self.snippet = snippet; self.detail = detail; self.key = key; self.span = span; self.engineRank = engineRank; self.isDictionary = isDictionary
        self.phrases = phrases; self.corrected = corrected; self.doubted = doubted; self.registration = registration
    }
    /// The same candidate, marked as a word of the user's dictionary.
    public func registered(_ annotation: String) -> Candidate {
        Candidate(key: key, span: span, engineRank: engineRank, isDictionary: isDictionary, phrases: phrases, corrected: corrected,
                  snippet: snippet, detail: detail, doubted: doubted, registration: annotation)
    }
}

public enum RuleKind: String, Codable, CaseIterable, Sendable { case block, pin, boost, demote }
public struct CandidateRule: Identifiable, Codable, Equatable, Sendable {
    public let id: UUID
    public let key: CandidateKey
    public var kind: RuleKind
    public var weight: Int
    public var enabled: Bool
    public init(id: UUID = UUID(), key: CandidateKey, kind: RuleKind, weight: Int = 0, enabled: Bool = true) throws {
        guard ((kind == .block || kind == .pin) && weight == 0) ||
                ((kind == .boost || kind == .demote) && (1...3).contains(weight)) else { throw ValidationError.invalidWeight }
        self.id = id; self.key = key; self.kind = kind; self.weight = weight; self.enabled = enabled
    }
}
public struct DictionaryEntry: Identifiable, Codable, Equatable, Sendable {
    public let id: UUID
    public let key: CandidateKey
    public let annotation: String
    public init(id: UUID = UUID(), key: CandidateKey, annotation: String = "") {
        self.id = id; self.key = key; self.annotation = annotation
    }
}
public extension String {
    var isEmoji: Bool {
        !isEmpty && allSatisfy { $0.unicodeScalars.contains { $0.properties.isEmojiPresentation || $0 == "\u{FE0F}" } }
    }
}
/// `positiveCount`: times confirmed. `negativeCount`: times passed over for a
/// candidate further down since it was last confirmed.
public struct CandidateStatistics: Codable, Equatable, Sendable {
    public let key: CandidateKey
    public var positiveCount: Int
    public var negativeCount: Int
    public init(key: CandidateKey, positiveCount: Int = 0, negativeCount: Int = 0) {
        self.key = key; self.positiveCount = positiveCount; self.negativeCount = negativeCount
    }
}
public struct PolicySnapshot: Sendable {
    public var revision: UInt64
    public var rules: [CandidateKey: CandidateRule]
    public var dictionary: [DictionaryEntry]
    public var statistics: [CandidateKey: CandidateStatistics]
    public var contexts = PhraseContexts()
    public var useLearning: Bool
    /// Right when asked for, but not offered while the user types.
    public var typingOnly = DefaultCandidateExclusions.typingOnly
    public init(revision: UInt64 = 0, rules: [CandidateKey: CandidateRule] = [:], dictionary: [DictionaryEntry] = [],
                statistics: [CandidateKey: CandidateStatistics] = [:], useLearning: Bool = true) {
        self.revision = revision; self.rules = rules; self.dictionary = dictionary
        self.statistics = statistics; self.useLearning = useLearning
    }
    /// Only what hides words. Everything else would tell what the user writes.
    public var impersonal: PolicySnapshot {
        PolicySnapshot(revision: revision, rules: rules.filter { $0.value.kind == .block }, useLearning: false)
    }
    public func isBlocked(_ key: CandidateKey) -> Bool {
        if let rule = rules[key] {
            if rule.enabled { return rule.kind == .block }
            // Explicitly disabling a block also permits a default exclusion.
            if rule.kind == .block { return false }
        }
        guard DefaultCandidateExclusions.contains(key) else { return false }
        // A deliberately registered personal spelling takes priority over the
        // shared defaults. An enabled personal block still wins above.
        if dictionary.contains(where: { $0.key == key }) { return false }
        return DefaultCandidateExclusions.contains(key, allowing: { base in
            if let rule = rules[base] {
                if rule.enabled { return rule.kind != .block }
                if rule.kind == .block { return true }
            }
            return dictionary.contains { $0.key == base }
        })
    }
    /// What the user registered, chose before or gave a rule of their own. The
    /// engine's doubt does not hide it.
    public func vouches(for key: CandidateKey) -> Bool {
        if let rule = rules[key], rule.enabled, rule.kind != .block { return true }
        if dictionary.contains(where: { $0.key == key }) { return true }
        return useLearning && (statistics[key]?.positiveCount ?? 0) > 0
    }
    /// Right when asked for, but not offered while the user types. What the user
    /// chose, registered or kept by a rule of their own is offered all the same.
    public func hidesWhileTyping(_ key: CandidateKey) -> Bool {
        guard typingOnly.contains(key), !isBlocked(key) else { return false }
        if let rule = rules[key], rule.enabled ? rule.kind != .block && rule.kind != .demote : rule.kind == .block { return false }
        if dictionary.contains(where: { $0.key == key }) { return false }
        return !(useLearning && (statistics[key]?.positiveCount ?? 0) > 0)
    }
}

public enum RankingPolicy {
    public static func rank(_ candidates: [Candidate], snapshot: PolicySnapshot, after previous: String? = nil) -> [Candidate] {
        var unique: [Candidate.ID: Candidate] = [:]
        for candidate in candidates where !snapshot.isBlocked(candidate.key) {
            if let existing = unique[candidate.id] {
                // Engine score wins when a dictionary entry already exists in the pool.
                if existing.isDictionary && !candidate.isDictionary || candidate.engineRank < existing.engineRank {
                    unique[candidate.id] = candidate
                }
            } else { unique[candidate.id] = candidate }
        }
        func score(_ c: Candidate) -> (Bool, Double) {
            let rule = snapshot.rules[c.key].flatMap { $0.enabled ? $0 : nil }
            let stat = snapshot.useLearning ? snapshot.statistics[c.key] : nil
            // A word chosen before stays above words that never were.
            let floor = (stat?.positiveCount ?? 0) > 0 ? -0.05 : -0.35
            let learned = min(0.35, max(floor, 0.08 * log1p(Double(stat?.positiveCount ?? 0)) - 0.15 * log1p(Double(stat?.negativeCount ?? 0))))
            let manual = rule.map { ($0.kind == .boost ? 1.0 : $0.kind == .demote ? -1.0 : 0) * Double($0.weight) * 0.2 } ?? 0
            let engineBase = c.isDictionary ? 0.95 : 1 / (1 + 0.1 * Double(c.engineRank))
            // A repeatedly confirmed spelling can outrank the engine even if
            // it was originally far below the head or restored from history.
            let base = (stat?.positiveCount ?? 0) > 0 && !c.isDictionary ? 0.9 : engineBase
            let context = snapshot.useLearning ? snapshot.contexts.bonus(c, after: previous) : 0
            return (rule?.kind == .pin, base + learned + context + manual)
        }
        let scores = unique.mapValues(score)
        return unique.values.sorted {
            let a = scores[$0.id]!, b = scores[$1.id]!
            if a.0 != b.0 { return a.0 }
            if a.1 != b.1 { return a.1 > b.1 }
            if snapshot.useLearning {
                // Keep learning after the numerical bonus saturates. Equal
                // learned scores use actual confirmations before engine rank.
                let left = snapshot.statistics[$0.key]?.positiveCount ?? 0
                let right = snapshot.statistics[$1.key]?.positiveCount ?? 0
                if left != right { return left > right }
            }
            if $0.engineRank != $1.engineRank { return $0.engineRank < $1.engineRank }
            if $0.key.reading != $1.key.reading { return $0.key.reading < $1.key.reading }
            if $0.key.surface != $1.key.surface { return $0.key.surface < $1.key.surface }
            if $0.span.start != $1.span.start { return $0.span.start < $1.span.start }
            return $0.span.count < $1.span.count
        }
    }
}

/// Character offsets stay inside grapheme boundaries; bridge only at the OS boundary.
public struct CompositionBuffer: Sendable {
    public private(set) var text = ""
    public private(set) var cursor = 0
    public init() {}
    public mutating func insert(_ value: String) {
        text.insert(contentsOf: value, at: text.index(text.startIndex, offsetBy: cursor)); cursor += value.count
    }
    public mutating func deleteBackward() {
        guard cursor > 0 else { return }
        text.remove(at: text.index(text.startIndex, offsetBy: cursor - 1)); cursor -= 1
    }
    public mutating func move(_ delta: Int) { cursor = min(text.count, max(0, cursor + delta)) }
    public mutating func clear() { text = ""; cursor = 0 }
    public var utf16Cursor: Int { String(text.prefix(cursor)).utf16.count }
}
