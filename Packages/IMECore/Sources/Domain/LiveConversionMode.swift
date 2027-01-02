import Foundation

/// How much is converted while typing, before the user asks for it.
public enum LiveConversionMode: String, CaseIterable, Sendable {
    case off
    /// Only readings for which the user has always chosen the same word.
    case learned
    case always
    public static let key = Preferences.liveConversion.key
    /// The on/off setting this replaced. A choice made there still counts.
    public static let earlierKey = Preferences.liveConversionEarlier.key
    public init(preferences: UserDefaults) {
        if let saved = preferences.string(forKey: Self.key).flatMap(Self.init(rawValue:)) { self = saved }
        else if let earlier = preferences.object(forKey: Self.earlierKey) as? Bool { self = earlier ? .always : .off }
        else { self = Preferences.liveConversion.defaultValue }
    }
}

public extension PolicySnapshot {
    /// The only word ever chosen for a reading, chosen more than once. Short
    /// readings are too often the beginning of something longer.
    func settledChoice(for reading: String) -> CandidateKey? {
        guard useLearning, reading.count >= 3 else { return nil }
        let chosen = statistics.values.filter { $0.key.reading == reading && $0.positiveCount > 0 }
        guard chosen.count == 1, let only = chosen.first, only.positiveCount >= 2,
              !only.key.surface.isPicture, !isBlocked(only.key) else { return nil }
        return only.key
    }
}
