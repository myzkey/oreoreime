import Foundation

/// Whether keys spell kana in romaji or stand for kana themselves.
public enum KeyboardInput: String, CaseIterable, Sendable {
    case romaji, kana
    public static let key = "KeyboardInput"
    public init(preferences: UserDefaults) {
        self = preferences.string(forKey: Self.key).flatMap(Self.init(rawValue:)) ?? .romaji
    }
}

/// The kana printed on a JIS keyboard. Keys are the macOS key codes, which
/// name the place of a key and not what the active layout makes of it, so
/// that a US or other layout chosen in the system does not change the kana.
///
/// An ANSI keyboard has no ¥ and no ろ key (93 and 94), so it cannot type ー
/// and ろ here; its other keys sit in the same places and give the same kana.
/// A key that is not in the table, such as ` on ANSI, the section key on ISO
/// or the numeric keypad, types what it types with romaji input.
public enum JISKanaLayout {
    /// The dakuten and handakuten keys. They join the kana before them when it
    /// has such a form and otherwise stand on their own.
    public static let dakuten: Character = "゛", handakuten: Character = "゜"

    /// Each key with its kana, and with Shift where that differs.
    public static let keys: [UInt16: (plain: Character, shifted: Character)] = {
        var keys: [UInt16: (plain: Character, shifted: Character)] = [:]
        func key(_ code: UInt16, _ plain: Character, _ shifted: Character? = nil) { keys[code] = (plain, shifted ?? plain) }
        // Number row: 1 2 3 4 5 6 7 8 9 0 - ^ ¥
        key(18, "ぬ"); key(19, "ふ"); key(20, "あ", "ぁ"); key(21, "う", "ぅ"); key(23, "え", "ぇ")
        key(22, "お", "ぉ"); key(26, "や", "ゃ"); key(28, "ゆ", "ゅ"); key(25, "よ", "ょ"); key(29, "わ", "を")
        key(27, "ほ"); key(24, "へ"); key(93, "ー")
        // Q W E R T Y U I O P @ [
        key(12, "た"); key(13, "て"); key(14, "い", "ぃ"); key(15, "す"); key(17, "か"); key(16, "ん")
        key(32, "な"); key(34, "に"); key(31, "ら"); key(35, "せ"); key(33, dakuten); key(30, handakuten, "「")
        // A S D F G H J K L ; : ]
        key(0, "ち"); key(1, "と"); key(2, "し"); key(3, "は"); key(5, "き"); key(4, "く")
        key(38, "ま"); key(40, "の"); key(37, "り"); key(41, "れ"); key(39, "け"); key(42, "む", "」")
        // Z X C V B N M , . / _
        key(6, "つ", "っ"); key(7, "さ"); key(8, "そ"); key(9, "ひ"); key(11, "こ"); key(45, "み")
        key(46, "も"); key(43, "ね", "、"); key(47, "る", "。"); key(44, "め", "・"); key(94, "ろ")
        return keys
    }()

    /// The kana of a key, or nil for a key that has none.
    public static func kana(for code: UInt16, shift: Bool) -> Character? {
        keys[code].map { shift ? $0.shifted : $0.plain }
    }

    /// The kana with the mark, when there is a single character for it.
    public static func joining(_ kana: Character, _ mark: Character) -> Character? {
        let combining = mark == dakuten ? "\u{3099}" : mark == handakuten ? "\u{309A}" : nil
        guard let combining, kana.unicodeScalars.count == 1 else { return nil }
        let joined = (String(kana) + combining).precomposedStringWithCanonicalMapping
        guard joined.unicodeScalars.count == 1, let result = joined.first else { return nil }
        return result
    }
}
