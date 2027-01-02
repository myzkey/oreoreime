import Foundation
import Testing
import Domain
@testable import Session

@Suite("キーの意図") struct KeyIntentTests {
    private typealias State = KeyIntent.State
    private static let composing = State(composing: true)
    private static let suggesting = State(composing: true, suggesting: true, hasCandidates: true)
    private static let selecting = State(composing: true, selecting: true, hasCandidates: true)
    private static let phrases = State(composing: true, selecting: true, hasCandidates: true, choosingPhrases: true)
    private static let latin = State(composing: true, latin: true)

    private func intent(_ code: UInt16, _ text: String? = nil, modifiers: KeyModifiers = [], in state: State = State(),
                        shortcuts: CandidateShortcuts = .defaults) -> KeyIntent {
        KeyIntent.decode(InputKey(code, text: text, modifiers: modifiers), state: state, shortcuts: shortcuts)
    }

    @Test func controlStandsForTheEmacsKeys() {
        let keys: [(UInt16, UInt16)] = [(45, 125), (35, 126), (4, 51), (38, 97), (40, 98)]
        for (code, meant) in keys {
            #expect(KeyIntent.normalized(InputKey(code, modifiers: .control)) == (meant, []))
            // Only Control alone, and only these keys.
            #expect(KeyIntent.normalized(InputKey(code, modifiers: [.control, .shift])) == (code, [.control, .shift]))
            #expect(KeyIntent.normalized(InputKey(code)) == (code, []))
        }
        #expect(KeyIntent.normalized(InputKey(9, modifiers: .control)) == (9, .control))
    }

    @Test func pageKeys() {
        #expect(KeyIntent.page(code: 9, modifiers: .control) == 1)
        #expect(KeyIntent.page(code: 15, modifiers: .control) == -1)
        #expect(KeyIntent.page(code: 125, modifiers: .shift) == 1)
        #expect(KeyIntent.page(code: 126, modifiers: .shift) == -1)
        #expect(KeyIntent.page(code: 121, modifiers: []) == 1)
        #expect(KeyIntent.page(code: 116, modifiers: []) == -1)
        #expect(KeyIntent.page(code: 125, modifiers: []) == nil)
        #expect(KeyIntent.page(code: 9, modifiers: [.control, .shift]) == nil)
        #expect(KeyIntent.page(code: 121, modifiers: .shift) == nil)
    }

    @Test func pagesTurnOnlyWhileSelecting() {
        #expect(intent(9, modifiers: .control, in: Self.selecting) == .scrollPage(1))
        #expect(intent(15, modifiers: .control, in: Self.selecting) == .scrollPage(-1))
        #expect(intent(125, modifiers: .shift, in: Self.selecting) == .scrollPage(1))
        #expect(intent(126, modifiers: .shift, in: Self.selecting) == .scrollPage(-1))
        #expect(intent(121, in: Self.selecting) == .scrollPage(1))
        #expect(intent(116, in: Self.selecting) == .scrollPage(-1))
        #expect(intent(9, modifiers: .control, in: Self.composing) == .passThrough)
        #expect(intent(121, in: Self.composing) == .passThrough)
        // Shift-Down while suggesting opens the candidates: it is Down with Shift.
        #expect(intent(125, modifiers: .shift, in: Self.suggesting) == .openCandidates)
    }

    @Test func undoAndBlockWhileCandidatesAreShown() {
        let undo = CandidateShortcuts.defaults.undo, block = CandidateShortcuts.defaults.block
        for state in [Self.selecting, Self.suggesting] {
            #expect(intent(undo.code, modifiers: undo.modifiers, in: state) == .undoRule)
            #expect(intent(block.code, modifiers: block.modifiers, in: state) == .blockCandidate)
        }
        #expect(intent(undo.code, modifiers: undo.modifiers, in: Self.composing) == .passThrough)
        #expect(intent(block.code, modifiers: block.modifiers, in: Self.composing) == .passThrough)
        // The keys the user chose win over those they would otherwise be.
        let chosen = CandidateShortcuts(block: CandidateShortcut(code: 9, modifiers: .control), undo: CandidateShortcut(code: 35, modifiers: [.control, .option]))
        #expect(intent(9, modifiers: .control, in: Self.selecting, shortcuts: chosen) == .blockCandidate)
        #expect(intent(35, modifiers: [.control, .option], in: Self.selecting, shortcuts: chosen) == .undoRule)
        // The key itself counts, not what Control makes of it.
        let down = CandidateShortcuts(block: CandidateShortcut(code: 125, modifiers: []), undo: undo)
        #expect(intent(45, modifiers: .control, in: Self.selecting, shortcuts: down) == .moveSelection(1))
    }

    @Test func rulesAndProofreadingWhileSelecting() {
        let both: KeyModifiers = [.control, .option]
        #expect(intent(126, modifiers: both, in: Self.selecting) == .changeRule(.boost))
        #expect(intent(125, modifiers: both, in: Self.selecting) == .changeRule(.demote))
        #expect(intent(35, modifiers: both, in: Self.selecting) == .changeRule(.pin))
        #expect(intent(40, modifiers: both, in: Self.selecting) == .proofread)
        #expect(intent(0, modifiers: both, in: Self.selecting) == .passThrough)
        for state in [Self.suggesting, Self.composing] {
            #expect(intent(126, modifiers: both, in: state) == .passThrough)
            #expect(intent(40, modifiers: both, in: state) == .passThrough)
        }
    }

    @Test func reconversionOnlyInHiragana() {
        let key = KeyIntent.reconvertShortcut
        #expect(intent(key.code, modifiers: key.modifiers) == .reconvert)
        #expect(intent(key.code, modifiers: key.modifiers, in: Self.selecting) == .reconvert)
        for mode: InputSession.Mode in [.katakana, .halfKatakana, .fullLatin, .halfLatin, .direct] {
            #expect(intent(key.code, modifiers: key.modifiers, in: State(mode: mode)) == .passThrough)
        }
        // Control-R alone turns a page back.
        #expect(intent(15, modifiers: .control, in: Self.selecting) == .scrollPage(-1))
    }

    @Test func controlReturnConfirmsThroughTheFocusedPhrase() {
        #expect(intent(36, modifiers: .control, in: Self.phrases) == .confirmThroughFocus)
        #expect(intent(76, modifiers: .control, in: Self.phrases) == .confirmThroughFocus)
        #expect(intent(36, modifiers: .control, in: Self.selecting) == .passThrough)
        #expect(intent(36, in: Self.phrases) == .confirm)
    }

    @Test func otherModifiersGoToTheApplication() {
        for modifiers: KeyModifiers in [.command, .control, .option, [.command, .shift]] {
            #expect(intent(0, "a", modifiers: modifiers, in: Self.composing) == .passThrough)
            #expect(intent(36, modifiers: modifiers, in: Self.selecting) == .passThrough)
        }
    }

    @Test func inputModeKeys() {
        #expect(intent(102) == .switchInputMode(direct: true))
        #expect(intent(104, in: Self.selecting) == .switchInputMode(direct: false))
        #expect(intent(102, in: State(mode: .direct)) == .switchInputMode(direct: true))
        #expect(intent(104, in: State(mode: .direct)) == .switchInputMode(direct: false))
    }

    @Test func shapesWhileComposing() {
        let shapes: [(UInt16, InputSession.Mode)] = [(97, .hiragana), (98, .katakana), (100, .halfKatakana), (101, .fullLatin), (109, .halfLatin)]
        for (code, mode) in shapes {
            #expect(intent(code, in: Self.composing) == .reshape(mode))
            #expect(intent(code) == .passThrough)
            #expect(intent(code, in: State(composing: true, mode: .direct)) == .reshape(mode))
        }
        #expect(intent(38, modifiers: .control, in: Self.composing) == .reshape(.hiragana))
        #expect(intent(40, modifiers: .control, in: Self.composing) == .reshape(.katakana))
    }

    @Test func directInputLeavesTheRestAlone() {
        let direct = State(composing: true, mode: .direct)
        for code: UInt16 in [36, 76, 53, 49, 48, 125, 126, 123, 124, 51] {
            #expect(intent(code, in: direct) == .passThrough)
        }
        #expect(intent(0, "a", in: direct) == .passThrough)
    }

    @Test func returnAndEscapeNeedText() {
        for code: UInt16 in [36, 76] {
            #expect(intent(code, in: Self.composing) == .confirm)
            #expect(intent(code, in: Self.selecting) == .confirm)
            #expect(intent(code) == .passThrough)
        }
        #expect(intent(53, in: Self.composing) == .cancel)
        #expect(intent(53, in: Self.latin) == .cancel)
        #expect(intent(53) == .passThrough)
    }

    @Test func spaceAndTab() {
        for code: UInt16 in [49, 48] {
            #expect(intent(code) == .passThrough)
            #expect(intent(code, in: Self.composing) == .convert)
            #expect(intent(code, in: Self.suggesting) == .openCandidates)
            #expect(intent(code, in: Self.selecting) == .moveSelection(1))
            #expect(intent(code, modifiers: .shift, in: Self.selecting) == .moveSelection(-1))
        }
        #expect(intent(49, in: Self.latin) == .latinSpace)
        #expect(intent(48, in: Self.latin) == .latinTab)
    }

    @Test func upAndDown() {
        #expect(intent(125, in: Self.selecting) == .moveSelection(1))
        #expect(intent(126, in: Self.selecting) == .moveSelection(-1))
        #expect(intent(45, modifiers: .control, in: Self.selecting) == .moveSelection(1))
        #expect(intent(35, modifiers: .control, in: Self.selecting) == .moveSelection(-1))
        #expect(intent(125, in: Self.suggesting) == .openCandidates)
        #expect(intent(126, in: Self.suggesting) == .openCandidates)
        #expect(intent(125, in: Self.composing) == .passThrough)
        #expect(intent(126) == .passThrough)
    }

    @Test func leftRightAndDelete() {
        #expect(intent(123, in: Self.composing) == .moveCaret(-1, resizing: false))
        #expect(intent(124, in: Self.selecting) == .moveCaret(1, resizing: false))
        #expect(intent(123, modifiers: .shift, in: Self.selecting) == .moveCaret(-1, resizing: true))
        #expect(intent(123) == .passThrough)
        #expect(intent(51, in: Self.composing) == .deleteBackward)
        #expect(intent(4, modifiers: .control, in: Self.selecting) == .deleteBackward)
        #expect(intent(51) == .passThrough)
    }

    @Test func text() {
        #expect(intent(0, "a") == .insert("a"))
        #expect(intent(0, "a", in: Self.selecting) == .insert("a"))
        #expect(intent(41, ";") == .insert(";"))
        #expect(intent(0, "A", modifiers: .shift) == .latinLetters("A"))
        #expect(intent(0, "A", modifiers: .shift, in: Self.selecting) == .latinLetters("A"))
        #expect(intent(18, "!", modifiers: .shift) == .insert("!"))
        // Nothing to type: no text, control characters or the function keys' own.
        #expect(intent(0) == .passThrough)
        #expect(intent(0, "") == .passThrough)
        #expect(intent(0, "\u{1}") == .passThrough)
        #expect(intent(122, "\u{F704}") == .passThrough)
    }

    @Test func numbersPickWhileSelecting() {
        for number in 1...8 {
            #expect(intent(18, "\(number)", in: Self.selecting) == .pickCandidate(line: number - 1))
            #expect(intent(18, "\(number)", in: Self.composing) == .insert("\(number)"))
            #expect(intent(18, "\(number)", in: Self.suggesting) == .insert("\(number)"))
        }
        #expect(intent(25, "9", in: Self.selecting) == .insert("9"))
        #expect(intent(29, "0", in: Self.selecting) == .insert("0"))
        #expect(intent(18, "1", in: State(composing: true, selecting: true)) == .insert("1"))
        #expect(intent(18, "1", modifiers: .shift, in: Self.selecting) == .pickCandidate(line: 0))
    }
}
