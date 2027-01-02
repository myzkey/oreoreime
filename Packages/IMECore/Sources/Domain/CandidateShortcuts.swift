import Foundation

public struct ShortcutModifiers: OptionSet, Codable, Hashable, Sendable {
    public let rawValue: UInt8
    public init(rawValue: UInt8) { self.rawValue = rawValue }
    public static let control = Self(rawValue: 1)
    public static let option = Self(rawValue: 2)
    public static let command = Self(rawValue: 4)
    public static let shift = Self(rawValue: 8)
}

public struct CandidateShortcut: Codable, Equatable, Sendable {
    public let code: UInt16
    public let modifiers: ShortcutModifiers
    public init(code: UInt16, modifiers: ShortcutModifiers) { self.code = code; self.modifiers = modifiers }
    public static let keyNames: [UInt16: String] = [
        0:"A",1:"S",2:"D",3:"F",4:"H",5:"G",6:"Z",7:"X",8:"C",9:"V",11:"B",12:"Q",13:"W",14:"E",15:"R",16:"Y",17:"T",
        18:"1",19:"2",20:"3",21:"4",22:"6",23:"5",24:"=",25:"9",26:"7",27:"-",28:"8",29:"0",30:"]",31:"O",32:"U",33:"[",34:"I",35:"P",
        37:"L",38:"J",39:"'",40:"K",41:";",42:"\\",43:",",44:"/",45:"N",46:"M",47:".",50:"`",51:"⌫",117:"⌦"
    ]
    public var display: String {
        (modifiers.contains(.control) ? "⌃" : "") + (modifiers.contains(.option) ? "⌥" : "")
        + (modifiers.contains(.shift) ? "⇧" : "") + (modifiers.contains(.command) ? "⌘" : "") + (Self.keyNames[code] ?? Self.actionKeyNames[code] ?? "?")
    }
    public var validationError: ShortcutValidationError? {
        guard Self.keyNames[code] != nil, modifiers.rawValue & ~UInt8(15) == 0 else { return .unsupportedKey }
        guard !modifiers.intersection([.control,.option,.command]).isEmpty || modifiers == .shift && [UInt16(51),117].contains(code) else { return .modifierRequired }
        if modifiers == .control, [UInt16(45),35,4,38,40,15,9].contains(code) { return .reserved }
        if modifiers == [.control,.option], code == 35 { return .reserved }
        if modifiers == [.control,.shift], code == 15 { return .reserved }
        if modifiers.contains(.command), [UInt16(12),13,4,46].contains(code) { return .reserved }
        return nil
    }
}

public enum ShortcutValidationError: Error, Equatable, Sendable { case unsupportedKey, modifierRequired, reserved, duplicate }

/// The keys that the user has chosen. Settings from before `keys` existed stay
/// valid as they are, and an earlier version simply does not see it.
public struct CandidateShortcuts: Codable, Equatable, Sendable {
    public static let preferenceKey = Preferences.candidateShortcuts.key
    public static let defaults = Self()
    public let version: Int
    public var block: CandidateShortcut
    public var undo: CandidateShortcut
    /// One more key for an action, next to those that always work.
    public var keys: [InputAction: CandidateShortcut]
    public init(block: CandidateShortcut = .init(code: 51, modifiers: .control), undo: CandidateShortcut = .init(code: 6, modifiers: .control), keys: [InputAction: CandidateShortcut] = [:], version: Int = 1) {
        self.block = block; self.undo = undo; self.keys = keys; self.version = version
    }
    private enum CodingKeys: String, CodingKey { case version, block, undo, keys }
    /// One key that cannot be used does not take the others with it.
    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        version = try values.decode(Int.self, forKey: .version)
        block = try values.decode(CandidateShortcut.self, forKey: .block); undo = try values.decode(CandidateShortcut.self, forKey: .undo)
        keys = [:]
        let stored = (try? values.decodeIfPresent([String: CandidateShortcut].self, forKey: .keys)) ?? [:]
        for action in InputAction.allCases {
            if let key = stored[action.rawValue], error(assigning: key, to: action) == nil { keys[action] = key }
        }
    }
    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: CodingKeys.self)
        try values.encode(version, forKey: .version); try values.encode(block, forKey: .block); try values.encode(undo, forKey: .undo)
        if !keys.isEmpty { try values.encode(Dictionary(uniqueKeysWithValues: keys.map { ($0.key.rawValue, $0.value) }), forKey: .keys) }
    }
    /// The first settings for excluding and undoing, with the chosen keys that still fit.
    public func resettingCandidateKeys() -> Self {
        var value = Self.defaults
        for action in InputAction.allCases {
            if let key = keys[action], value.error(assigning: key, to: action) == nil { value.keys[action] = key }
        }
        return value
    }
    public func action(for key: CandidateShortcut) -> InputAction? { keys.first { $0.value == key }?.key }
    public func error(assigning key: CandidateShortcut, to action: InputAction) -> ShortcutValidationError? {
        key.actionError ?? (key == block || key == undo || keys.contains { $0.key != action && $0.value == key } ? .duplicate : nil)
    }
    public var validationError: ShortcutValidationError? { block.validationError ?? undo.validationError ?? (block == undo ? .duplicate : nil) ?? keys.lazy.compactMap { error(assigning: $0.value, to: $0.key) }.first }
    public static func decode(_ raw: String?) -> Self {
        guard let raw, let data = raw.data(using: .utf8), let value = try? JSONDecoder().decode(Self.self, from: data), value.version == 1, value.validationError == nil else { return .defaults }
        return value
    }
    public func encoded() -> String {
        guard version == 1, validationError == nil, let data = try? JSONEncoder().encode(self) else { return "" }
        return String(decoding: data, as: UTF8.self)
    }
}
