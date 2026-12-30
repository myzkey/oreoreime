/// What a key can be chosen for, besides the keys that always work.
public enum InputAction: String, CaseIterable, Sendable {
    case convert, previousCandidate, nextPage, previousPage, confirm, cancel
    case nextPhrase, previousPhrase, widenPhrase, narrowPhrase, confirmPhrase
    case hiragana, katakana, halfKatakana, fullLatin, halfLatin
    case pin, boost, demote, proofread
    case takeBack, reconvert, kanaMode, directMode, privateInput

    /// When a chosen key counts. At any other time it means what it meant before,
    /// so that the application still receives it.
    public enum Scope: Sendable { case composing, selecting, justConfirmed, always }
    public var scope: Scope {
        switch self {
        case .convert, .confirm, .cancel, .hiragana, .katakana, .halfKatakana, .fullLatin, .halfLatin: .composing
        case .previousCandidate, .nextPage, .previousPage, .nextPhrase, .previousPhrase, .widenPhrase, .narrowPhrase, .confirmPhrase, .pin, .boost, .demote, .proofread: .selecting
        case .takeBack: .justConfirmed
        case .reconvert, .kanaMode, .directMode, .privateInput: .always
        }
    }
    /// Keys that always do this. The first one stands for the action itself; one
    /// without any only has the key that the user chooses.
    public var standardKeys: [CandidateShortcut] {
        func key(_ code: UInt16, _ modifiers: ShortcutModifiers = []) -> CandidateShortcut { CandidateShortcut(code: code, modifiers: modifiers) }
        return switch self {
        case .convert: [key(49), key(48), key(125), key(45, .control)]
        case .previousCandidate: [key(49, .shift), key(48, .shift), key(126), key(35, .control)]
        case .nextPage: [key(121), key(125, .shift), key(9, .control)]
        case .previousPage: [key(116), key(126, .shift), key(15, .control)]
        case .confirm: [key(36), key(76)]
        case .cancel: [key(53)]
        case .nextPhrase: [key(124)]
        case .previousPhrase: [key(123)]
        case .widenPhrase: [key(124, .shift)]
        case .narrowPhrase: [key(123, .shift)]
        case .confirmPhrase: [key(36, .control), key(76, .control)]
        case .hiragana: [key(97), key(38, .control)]
        case .katakana: [key(98), key(40, .control)]
        case .halfKatakana: [key(100)]
        case .fullLatin: [key(101)]
        case .halfLatin: [key(109)]
        case .pin: [key(35, [.control, .option])]
        case .boost: [key(126, [.control, .option])]
        case .demote: [key(125, [.control, .option])]
        case .proofread: [key(40, [.control, .option])]
        case .takeBack: [key(51, .control)]
        case .reconvert: [key(15, [.control, .shift])]
        case .kanaMode: [key(104)]
        case .directMode: [key(102)]
        case .privateInput: []
        }
    }
    /// The action that a key does without being chosen for it.
    public static func standard(for key: CandidateShortcut) -> InputAction? { allCases.first { $0.standardKeys.contains(key) } }
}

public extension CandidateShortcut {
    static let functionKeys: Set<UInt16> = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79, 80, 90]
    /// Keys that type nothing, so that Shift alone sets them apart.
    private static let silentKeys: Set<UInt16> = [36, 76, 49, 51, 117, 115, 116, 119, 121, 123, 124, 125, 126]
    static let actionKeyNames: [UInt16: String] = [
        36: "Return", 76: "Enter", 48: "Tab", 49: "Space", 53: "Esc", 115: "Home", 119: "End", 116: "Page Up", 121: "Page Down",
        123: "←", 124: "→", 125: "↓", 126: "↑", 102: "英数", 104: "かな",
        122: "F1", 120: "F2", 99: "F3", 118: "F4", 96: "F5", 97: "F6", 98: "F7", 100: "F8", 101: "F9", 109: "F10",
        103: "F11", 111: "F12", 105: "F13", 107: "F14", 113: "F15", 106: "F16", 64: "F17", 79: "F18", 80: "F19", 90: "F20"
    ]
    /// Why this key cannot be chosen for an action. It must never be one that types,
    /// that belongs to the application, or that macOS takes first.
    var actionError: ShortcutValidationError? {
        guard modifiers.rawValue & ~UInt8(15) == 0, code != 48, code != 53, code != 102, code != 104,
              Self.keyNames[code] ?? Self.actionKeyNames[code] != nil else { return .unsupportedKey }
        guard !modifiers.contains(.command) else { return .reserved }
        if modifiers.intersection([.control, .option]).isEmpty {
            guard Self.functionKeys.contains(code) || modifiers == .shift && Self.silentKeys.contains(code) else { return .modifierRequired }
        }
        // Switching input sources, moving between spaces, and deleting a character.
        if modifiers.contains(.control), code == 49 { return .reserved }
        if modifiers == .control, (123...126).contains(code) || code == 4 { return .reserved }
        return nil
    }
}
