import Foundation
import Domain

/// What the session keeps of places of code between keys (docs/code-places.md):
/// never any of the text that was read, only what was decided from it.
struct CodePlaceMemory {
    /// The user chose kana, so that keys are not let through at this kind of place.
    /// The kind is the first one typed at afterwards.
    private(set) var kanaChosen = false
    private(set) var chosenPlace: CodePlaces.Place?
    /// Where the caret is after a key went through as it is, and how the text is told
    /// there: a letter typed there needs no reading.
    private(set) var next: (location: Int, syntax: CodePlaces.Syntax)?

    /// Kana chosen by the user: nothing goes through at the next place until another kind is typed at.
    mutating func chooseKana() { self = CodePlaceMemory(); kanaChosen = true }
    mutating func forget() { self = CodePlaceMemory() }
    mutating func forgetNext() { next = nil }

    /// Whether the key may go through unread, where the last one went through.
    func continues(_ typed: String, at caret: NSRange?, syntax: CodePlaces.Syntax) -> Bool {
        guard !kanaChosen, let next, next.syntax == syntax, CodePlaces.continuesPlace(typed) else { return false }
        return caret == NSRange(location: next.location, length: 0)
    }
    mutating func went(_ typed: String, from caret: NSRange?, syntax: CodePlaces.Syntax) {
        next = caret.flatMap { $0.length == 0 ? ($0.location + typed.utf16.count, syntax) : nil }
    }

    /// Whether the key goes in as it is. After kana was chosen, it does not while keys
    /// are typed at the same kind of place.
    mutating func keepsRaw(_ judgment: CodePlaces.Judgment, typed: String) -> Bool {
        if kanaChosen {
            let place = chosenPlace ?? judgment.here
            if judgment.here == place && judgment.after == place { chosenPlace = place; return false }
            forget()
        }
        return judgment.keepsRaw(typed)
    }
}
