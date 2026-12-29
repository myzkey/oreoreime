import Foundation
import Domain

/// The phrases (文節) of a conversion while they are corrected one at a time.
/// Only text lives here; the session asks the engine for what is not settled.
struct PhraseSelection {
    enum State {
        case settled
        /// Kana whose spelling has not been looked up since its boundary moved.
        case unconverted
        /// Everything after a moved boundary, still to be converted and divided.
        case undivided
    }
    struct Phrase {
        var key: CandidateKey
        var state = State.settled
        /// The spelling proposed by the engine, to tell a correction from a glance.
        var proposed: CandidateKey
        var passedOver: [CandidateKey] = []
        var corrected: Bool { key != proposed }
        init(_ key: CandidateKey, state: State = .settled) { self.key = key; self.state = state; proposed = key }
    }
    /// The candidates of the whole reading, restored by Escape. They no longer
    /// fit once the beginning has been confirmed.
    var origin: (candidates: [Candidate], selected: Int)?
    private(set) var phrases: [Phrase]
    private(set) var focus: Int

    init(_ candidate: Candidate, origin: (candidates: [Candidate], selected: Int), atEnd: Bool) {
        phrases = (candidate.phrases.isEmpty ? [candidate.key] : candidate.phrases).map { Phrase($0) }
        focus = atEnd ? phrases.count - 1 : 0
        self.origin = origin
    }
    var focused: Phrase { phrases[focus] }
    var isLast: Bool { focus == phrases.count - 1 }
    var reading: String { phrases.map(\.key.reading).joined() }
    var text: String { phrases.map(\.key.surface).joined() }
    /// UTF-16 ranges of the phrases in `text`.
    var ranges: [NSRange] {
        var start = 0
        return phrases.map { phrase in
            defer { start += phrase.key.surface.utf16.count }
            return NSRange(location: start, length: phrase.key.surface.utf16.count)
        }
    }

    mutating func move(_ delta: Int) { focus = (focus + delta + phrases.count) % phrases.count }

    mutating func choose(_ key: CandidateKey, passedOver: [CandidateKey]) {
        phrases[focus].key = key; phrases[focus].state = .settled
        phrases[focus].passedOver = passedOver
    }
    /// The engine's own spelling for a phrase whose boundary moved.
    mutating func propose(_ key: CandidateKey) { phrases[focus] = Phrase(key) }

    var unconverted: CandidateKey? { phrases.first { $0.state == .unconverted }?.key }
    mutating func convert(to key: CandidateKey) {
        guard let index = phrases.firstIndex(where: { $0.state == .unconverted }) else { return }
        phrases[index] = Phrase(key)
    }

    /// Move the end of the focused phrase by one character. A small kana never
    /// begins a phrase, so 「きょう」 is not divided inside 「きょ」.
    mutating func resize(_ delta: Int) -> Bool {
        let following = phrases[focus...].map(\.key.reading).joined()
        let characters = Array(following)
        var end = phrases[focus].key.reading.count + delta
        while characters.indices.contains(end), "ぁぃぅぇぉっゃゅょゎー".contains(characters[end]) { end += delta }
        guard (1...characters.count).contains(end),
              let head = Self.kana(characters[..<end]) else { return false }
        phrases.removeSubrange(focus...)
        phrases.append(Phrase(head, state: .unconverted))
        if let tail = Self.kana(characters[end...]) { phrases.append(Phrase(tail, state: .undivided)) }
        return true
    }
    private static func kana(_ characters: ArraySlice<Character>) -> CandidateKey? {
        let text = String(characters)
        return try? CandidateKey(reading: text, surface: text)
    }
    var undivided: CandidateKey? { phrases.last.flatMap { $0.state == .undivided ? $0.key : nil } }
    mutating func divide(into candidate: Candidate?) {
        guard undivided != nil else { return }
        guard let candidate else { phrases[phrases.count - 1].state = .settled; return }
        phrases.removeLast()
        phrases += (candidate.phrases.isEmpty ? [candidate.key] : candidate.phrases).map { Phrase($0) }
    }

    /// Take out the phrases up to the focus, which are being confirmed.
    mutating func removeConfirmed() -> [Phrase] {
        let confirmed = Array(phrases[...focus])
        phrases.removeSubrange(...focus); focus = 0; origin = nil
        return confirmed
    }
}
