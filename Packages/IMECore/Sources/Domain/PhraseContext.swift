import Foundation

/// A word and the phrase that was confirmed right before it.
public struct PhrasePair: Hashable, Sendable {
    public let previous: String, key: CandidateKey
    public init(previous: String, key: CandidateKey) { self.previous = previous; self.key = key }
    /// What of confirmed text says something about the next word: a short phrase
    /// that goes on. After 「。」 or 「、」 something else begins.
    public static func context(_ phrase: String) -> String? {
        guard (2...20).contains(phrase.count), let last = phrase.unicodeScalars.last, last.properties.isAlphabetic || last == "ー",
              !phrase.unicodeScalars.contains(where: CharacterSet.newlines.contains) else { return nil }
        return phrase.precomposedStringWithCanonicalMapping
    }
}

/// How often the spellings of a reading were chosen after a phrase.
public struct PhraseContexts: Sendable {
    private struct Place: Hashable { let previous: String, reading: String }
    private var chosen: [Place: [String: Int]] = [:]
    public private(set) var count = 0
    public init() {}
    /// More would only make it slower to change one's mind.
    public static let limit = 20
    public subscript(pair: PhrasePair) -> Int {
        get { chosen[Place(previous: pair.previous, reading: pair.key.reading)]?[pair.key.surface] ?? 0 }
        set {
            let place = Place(previous: pair.previous, reading: pair.key.reading)
            let known = chosen[place]?[pair.key.surface] != nil
            chosen[place, default: [:]][pair.key.surface] = newValue > 0 ? newValue : nil
            if chosen[place]?.isEmpty == true { chosen[place] = nil }
            count += (newValue > 0 ? 1 : 0) - (known ? 1 : 0)
        }
    }
    /// Count one more choice, against the other spellings there. Returns every
    /// pair whose count is another one now, with the count it had.
    public mutating func add(_ pair: PhrasePair) -> [PhrasePair: Int] {
        let others = chosen[Place(previous: pair.previous, reading: pair.key.reading)] ?? [:]
        var before = [pair: self[pair]]
        for (surface, count) in others where surface != pair.key.surface {
            guard let key = try? CandidateKey(reading: pair.key.reading, surface: surface) else { continue }
            let other = PhrasePair(previous: pair.previous, key: key)
            before[other] = count; self[other] = count / 2
        }
        self[pair] = min(Self.limit, self[pair] + 1)
        return before
    }
    /// 0 for what was not chosen at least twice there, and at most `ceiling`,
    /// which is about what the whole history of a word can add.
    static let ceiling = 0.4
    func bonus(_ candidate: Candidate, after previous: String?) -> Double {
        guard !chosen.isEmpty else { return 0 }
        let words = candidate.phrases.count > 1 ? candidate.phrases : [candidate.corrected ?? candidate.key]
        var before = previous, sum = 0.0
        for word in words.prefix(32) {
            if let before, let known = chosen[Place(previous: before, reading: word.reading)], let count = known[word.surface], count > 1 {
                sum += Self.ceiling * Double(count) / Double(known.values.reduce(0, +) + 1)
            }
            before = word.surface
        }
        return min(Self.ceiling, sum)
    }
}
