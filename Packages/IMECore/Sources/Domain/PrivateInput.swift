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

/// Whether what is typed now is protected, private or neither, and why. It is
/// worked out in one place, `InputProtection.of`, and everything that decides
/// what may be shown, learned, kept or sent reads it from there.
///
/// Protected input leaves nothing behind and gets nothing personal. Private
/// input leaves nothing behind but may use what the user registered. Both may
/// hold at once; protected then decides.
public struct InputProtection: Equatable, Sendable {
    public enum ProtectedReason: Equatable, Sendable {
        /// The field takes secure input now: a password field or a locked screen.
        case secureField
        /// No field is known. What cannot be told counts as protected.
        case unknownField
        /// Some of the text was typed while the field was protected; that stays so
        /// until the text is gone.
        case typedWhileProtected
    }
    public enum PrivateReason: Equatable, Sendable {
        /// Switched on by hand, for every application.
        case switchedOn
        /// The application is one of those chosen, or is not known while some are.
        case application
        /// Some of the text was typed while it was private; turning it off in the
        /// middle of a word does not release that.
        case typedWhilePrivate
    }
    public enum State: Equatable, Sendable {
        case normal
        case protected(ProtectedReason)
        case `private`(PrivateReason)
    }
    public let protected: ProtectedReason?
    public let `private`: PrivateReason?
    public init(protected: ProtectedReason? = nil, private isPrivate: PrivateReason? = nil) {
        self.protected = protected; self.private = isPrivate
    }
    public static let normal = InputProtection()

    /// The one place where the signals become a state. `secureInput` is nil when no
    /// field is known.
    public static func of(secureInput: Bool?, typedWhileProtected: Bool, privacy: PrivateInput, application: String?, typedWhilePrivate: Bool) -> InputProtection {
        let protected: ProtectedReason? = switch secureInput {
        case nil: .unknownField
        case true?: .secureField
        case false?: typedWhileProtected ? .typedWhileProtected : nil
        }
        let isPrivate: PrivateReason? = privacy.enabled ? .switchedOn
            : privacy.applies(to: application) ? .application
            : typedWhilePrivate ? .typedWhilePrivate : nil
        return InputProtection(protected: protected, private: isPrivate)
    }

    public var state: State {
        if let protected { return .protected(protected) }
        if let `private` { return .private(`private`) }
        return .normal
    }
    public var isProtected: Bool { protected != nil }
    public var isPrivate: Bool { `private` != nil }
    /// Either: nothing of it may be kept.
    public var isSheltered: Bool { isProtected || isPrivate }
    /// The field takes secure input at this moment, not only earlier.
    public var isSecureNow: Bool { protected == .secureField }
    /// Private at this moment, not only for what was typed earlier.
    public var isPrivateNow: Bool { `private` == .switchedOn || `private` == .application }
    /// Goes with every request to the engine.
    public var request: RequestPrivacy { RequestPrivacy(isProtected: isProtected, isPrivate: isPrivate) }
    /// How much of what belongs to the user a conversion may use.
    public func personal(usesDictionary: Bool) -> PersonalData {
        isProtected ? .none : isPrivate ? .withoutHistory(dictionary: usesDictionary) : .all
    }
    /// Snippets are what the user registered; private input may keep them.
    public func offersSnippets(usesSnippets: Bool) -> Bool { !isProtected && (!isPrivate || usesSnippets) }
    /// Copies tell what was written elsewhere.
    public var offersClipboard: Bool { !isSheltered }
    /// Words of the field are read out of it, so neither may be (docs/field-words.md).
    public var offersFieldWords: Bool { !isSheltered }
    /// The text before the caret is read to tell where code stands (docs/code-places.md).
    public var readsCodePlaces: Bool { !isSheltered }
}
