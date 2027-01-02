import Foundation
import Domain

/// What a key means to the session, decided from the key, the state of the
/// session and the keys the user has chosen. Nothing here changes anything: the
/// session does what the intent says in one place.
enum KeyIntent: Equatable {
    /// The key goes to the application.
    case passThrough
    case undoRule
    /// The key chosen for excluding a candidate, also where there is nothing to exclude.
    case blockCandidate
    case changeRule(RuleKind)
    case proofread
    case scrollPage(Int)
    /// Read the text being converted again differently, or convert the selection.
    case reconvert
    /// Confirm the phrases up to the focused one.
    case confirmThroughFocus
    case switchInputMode(direct: Bool)
    case reshape(InputSession.Mode)
    case confirm
    case cancel
    /// Convert what is typed, which the key starts.
    case convert
    /// Show all candidates where only suggestions were shown.
    case openCandidates
    case moveSelection(Int)
    case moveCaret(Int, resizing: Bool)
    case deleteBackward
    /// A space or a tab while English is typed.
    case latinSpace, latinTab
    /// Letters typed with Shift, which begin English.
    case latinLetters(String)
    /// The line of the shown candidates, from 0.
    case pickCandidate(line: Int)
    case insert(String)

    /// What the session is like when a key comes.
    struct State: Equatable {
        var composing = false
        var latin = false
        var selecting = false
        var suggesting = false
        var hasCandidates = false
        /// The phrases of the selected candidate are being corrected one by one.
        var choosingPhrases = false
        var mode: InputSession.Mode = .hiragana
    }

    /// Emacs keys with Control stand for the keys they move or delete with.
    static func normalized(_ event: InputKey) -> (code: UInt16, modifiers: KeyModifiers) {
        guard event.modifiers == .control, let key = controlKeys[event.code] else { return (event.code, event.modifiers) }
        return (key, [])
    }
    private static let controlKeys: [UInt16: UInt16] = [45: 125, 35: 126, 4: 51, 38: 97, 40: 98]

    /// The keys that turn a page of the candidates: Control-V and Control-R,
    /// Shift with the arrows, and Page Down and Page Up.
    static func page(code key: UInt16, modifiers: KeyModifiers) -> Int? {
        if modifiers == .control, key == 9 || key == 15 { return key == 9 ? 1 : -1 }
        if modifiers == .shift, key == 125 || key == 126 { return key == 125 ? 1 : -1 }
        if modifiers.isEmpty, key == 121 || key == 116 { return key == 121 ? 1 : -1 }
        return nil
    }

    static func matches(_ event: InputKey, _ shortcut: CandidateShortcut) -> Bool {
        event.code == shortcut.code && event.modifiers == shortcut.modifiers
    }

    static let reconvertShortcut = CandidateShortcut(code: 15, modifiers: [.control, .shift])
    static let shapes: [UInt16: InputSession.Mode] = [97: .hiragana, 98: .katakana, 100: .halfKatakana, 101: .fullLatin, 109: .halfLatin]

    /// The checks come in the order in which the first that applies wins.
    static func decode(_ event: InputKey, state: State, shortcuts: CandidateShortcuts) -> KeyIntent {
        let (key, modifiers) = normalized(event)
        let listing = state.selecting || state.suggesting
        if listing, matches(event, shortcuts.undo) { return .undoRule }
        if listing, matches(event, shortcuts.block) { return .blockCandidate }
        if state.selecting, modifiers == [.control, .option] {
            switch key {
            case 126: return .changeRule(.boost)
            case 125: return .changeRule(.demote)
            case 35: return .changeRule(.pin)
            case 40: return .proofread
            default: break
            }
        }
        if state.selecting, let delta = page(code: key, modifiers: modifiers) { return .scrollPage(delta) }
        // What is not done with it is left to the application: it has Control.
        if matches(event, reconvertShortcut), state.mode == .hiragana { return .reconvert }
        if modifiers == .control, key == 36 || key == 76, state.choosingPhrases, state.selecting { return .confirmThroughFocus }
        if !modifiers.intersection([.command, .control, .option]).isEmpty { return .passThrough }
        if key == 102 { return .switchInputMode(direct: true) }
        if key == 104 { return .switchInputMode(direct: false) }
        if let shape = shapes[key] { return state.composing ? .reshape(shape) : .passThrough }
        guard state.mode != .direct else { return .passThrough }
        switch key {
        case 36, 76: return state.composing ? .confirm : .passThrough
        case 53: return state.composing ? .cancel : .passThrough
        case 49, 48:
            guard state.composing else { return .passThrough }
            if state.latin { return key == 48 ? .latinTab : .latinSpace }
            if state.suggesting { return .openCandidates }
            if state.selecting { return .moveSelection(modifiers.contains(.shift) ? -1 : 1) }
            return .convert
        case 125, 126:
            if state.suggesting { return .openCandidates }
            return state.selecting ? .moveSelection(key == 125 ? 1 : -1) : .passThrough
        case 123, 124:
            return state.composing ? .moveCaret(key == 123 ? -1 : 1, resizing: modifiers.contains(.shift)) : .passThrough
        case 51: return state.composing ? .deleteBackward : .passThrough
        default: break
        }
        guard let text = event.text, !text.isEmpty,
              text.unicodeScalars.allSatisfy({ !CharacterSet.controlCharacters.contains($0) && !(0xF700...0xF8FF).contains($0.value) }) else { return .passThrough }
        if modifiers.contains(.shift), text.utf8.allSatisfy({ (65...90).contains($0) || (97...122).contains($0) }) { return .latinLetters(text) }
        if state.selecting, state.hasCandidates, let number = Int(text), (1...8).contains(number) { return .pickCandidate(line: number - 1) }
        return .insert(text)
    }
}
