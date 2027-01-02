import Foundation

/// Input that leaves nothing behind although its field is not protected: what was
/// chosen before is not used, and nothing new is kept.
public struct PrivateInput: Equatable, Sendable {
    public static let enabledKey = Preferences.privateInput.key, applicationsKey = Preferences.privateApplications.key
    public static let dictionaryKey = Preferences.privateUsesDictionary.key, snippetsKey = Preferences.privateUsesSnippets.key
    /// Switched on by hand, for every application.
    public var enabled: Bool
    public var applications: Set<String>
    /// What the user has registered is not a trace of what was typed, so it stays
    /// available unless that is not wanted either.
    public var usesDictionary: Bool, usesSnippets: Bool
    public init(enabled: Bool = false, applications: Set<String> = [], usesDictionary: Bool = true, usesSnippets: Bool = true) {
        self.enabled = enabled; self.applications = applications; self.usesDictionary = usesDictionary; self.usesSnippets = usesSnippets
    }
    public init(preferences: UserDefaults) {
        self.init(enabled: preferences.bool(forKey: Self.enabledKey), applications: Set(Self.identifiers(preferences.string(forKey: Self.applicationsKey) ?? "")),
                  usesDictionary: Preferences.privateUsesDictionary.value(in: preferences), usesSnippets: Preferences.privateUsesSnippets.value(in: preferences))
    }
    /// One identifier for each line.
    public static func identifiers(_ text: String) -> [String] {
        Set(text.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }).sorted()
    }
    /// An application that is not known may be one of those chosen.
    public func applies(to application: String?) -> Bool {
        enabled || (application.map(applications.contains) ?? !applications.isEmpty)
    }
}

/// Where the text of a request to a conversion engine was typed. With either
/// mark an engine must not keep the reading and its answer, not even in memory.
/// There is no default: whoever asks an engine has to say it.
public struct RequestPrivacy: Equatable, Sendable {
    public let isProtected: Bool, isPrivate: Bool
    public init(isProtected: Bool, isPrivate: Bool) { self.isProtected = isProtected; self.isPrivate = isPrivate }
    public static let ordinary = RequestPrivacy(isProtected: false, isPrivate: false)
}

/// How much of what belongs to the user a conversion may use.
public enum PersonalData: Equatable, Sendable {
    case all
    /// Rules are followed, but nothing that tells what was typed before.
    case withoutHistory(dictionary: Bool)
    case none
}
public extension PolicySnapshot {
    func limited(to personal: PersonalData) -> PolicySnapshot {
        switch personal {
        case .all: self
        case .withoutHistory(let words): PolicySnapshot(revision: revision, rules: rules, dictionary: words ? dictionary : [], useLearning: false)
        case .none: impersonal
        }
    }
}
