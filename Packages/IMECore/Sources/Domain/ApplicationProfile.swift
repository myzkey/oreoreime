import Foundation

/// What is different in one application. Nil follows the setting for all.
public struct ApplicationProfile: Codable, Equatable, Identifiable, Sendable {
    public enum StartingMode: String, Codable, CaseIterable, Sendable { case hiragana, direct }
    /// How candidates are ordered: with what was chosen before, as far as the
    /// learning settings allow, or as the dictionary has them.
    public enum CandidateOrder: String, Codable, CaseIterable, Sendable { case learned, standard }
    /// Only ever takes away, like words of the field: the whole field as JavaScript or
    /// TypeScript instead of Markdown, or not at all.
    public enum CodePlaceChoice: String, Codable, CaseIterable, Sendable { case source, off }
    public let application: String
    public var suggestions: Bool?
    public var corrections: Bool?
    public var live: String?
    public var starts: StartingMode?
    /// The words the user registered or imported.
    public var dictionary: Bool?
    public var order: String?
    public var kaomoji: Bool?
    /// English spellings of loanwords.
    public var english: Bool?
    /// Only ever takes away: words of the field are offered where they are turned on for all.
    public var fieldWords: Bool?
    /// How the places of code are told here (docs/code-places.md); nil is Markdown, where they are told at all.
    public var places: String?
    public var id: String { application }
    public var codePlaces: CodePlaceChoice? {
        get { places.flatMap(CodePlaceChoice.init(rawValue:)) }
        set { places = newValue?.rawValue }
    }
    public var liveConversion: LiveConversionMode? {
        get { live.flatMap(LiveConversionMode.init(rawValue:)) }
        set { live = newValue?.rawValue }
    }
    public var candidateOrder: CandidateOrder? {
        get { order.flatMap(CandidateOrder.init(rawValue:)) }
        set { order = newValue?.rawValue }
    }
    public init(application: String, suggestions: Bool? = nil, corrections: Bool? = nil, liveConversion: LiveConversionMode? = nil, starts: StartingMode? = nil,
                dictionary: Bool? = nil, candidateOrder: CandidateOrder? = nil, kaomoji: Bool? = nil, english: Bool? = nil, fieldWords: Bool? = nil, codePlaces: CodePlaceChoice? = nil) {
        self.application = application; self.suggestions = suggestions; self.corrections = corrections; self.starts = starts; live = liveConversion?.rawValue
        self.dictionary = dictionary; order = candidateOrder?.rawValue; self.kaomoji = kaomoji; self.english = english; self.fieldWords = fieldWords; places = codePlaces?.rawValue
    }
    /// What conversion may offer here. There is no setting for all of these, so
    /// what is not chosen offers everything that is allowed anyway.
    public var conversion: ConversionOptions {
        ConversionOptions(usesDictionary: dictionary ?? true, usesHistory: candidateOrder != .standard, offersKaomoji: kaomoji ?? true, offersEnglish: english ?? true)
    }
}

/// What one application lets conversion offer. It only ever takes away: what the
/// learning settings, private input or a protected field leave out stays out.
public struct ConversionOptions: Equatable, Sendable {
    public var usesDictionary: Bool, usesHistory: Bool, offersKaomoji: Bool, offersEnglish: Bool
    public init(usesDictionary: Bool = true, usesHistory: Bool = true, offersKaomoji: Bool = true, offersEnglish: Bool = true) {
        self.usesDictionary = usesDictionary; self.usesHistory = usesHistory; self.offersKaomoji = offersKaomoji; self.offersEnglish = offersEnglish
    }
    public static let all = ConversionOptions()
}
public extension PolicySnapshot {
    /// Rules stay, whatever the application: they are how the user hides words.
    func limited(by options: ConversionOptions) -> PolicySnapshot {
        guard options != .all else { return self }
        var result = self
        if !options.usesDictionary { result.dictionary = [] }
        if !options.usesHistory { result.statistics = [:]; result.contexts = PhraseContexts(); result.useLearning = false }
        return result
    }
}

public struct ApplicationProfiles: Codable, Equatable, Sendable {
    public static let preferenceKey = Preferences.applicationProfiles.key, maximumCount = 200
    public private(set) var version = 1
    public private(set) var profiles: [ApplicationProfile] = []
    public init() {}
    /// Leaves out what cannot be used. The first one for an application counts.
    public init(keeping given: [ApplicationProfile]) {
        var seen = Set<String>()
        profiles = Array(given.filter { profile in
            let name = profile.application
            return !name.isEmpty && name.count <= 256 && !name.contains { $0.isNewline || $0 == "\0" }
                && (profile.live == nil || profile.liveConversion != nil) && (profile.order == nil || profile.candidateOrder != nil) && (profile.places == nil || profile.codePlaces != nil) && seen.insert(name).inserted
        }.prefix(Self.maximumCount))
    }
    public subscript(application: String?) -> ApplicationProfile? {
        application.flatMap { name in profiles.first { $0.application == name } }
    }
    public func setting(_ profile: ApplicationProfile) -> ApplicationProfiles {
        var all = profiles
        if let index = all.firstIndex(where: { $0.application == profile.application }) { all[index] = profile } else { all.append(profile) }
        return ApplicationProfiles(keeping: all)
    }
    public func removing(_ application: String) -> ApplicationProfiles { ApplicationProfiles(keeping: profiles.filter { $0.application != application }) }
    public func encoded() -> String { (try? JSONEncoder().encode(self)).map { String(decoding: $0, as: UTF8.self) } ?? "" }
    public static func decode(_ value: String?) -> ApplicationProfiles {
        guard let value, let stored = try? JSONDecoder().decode(ApplicationProfiles.self, from: Data(value.utf8)), stored.version == 1 else { return ApplicationProfiles() }
        return ApplicationProfiles(keeping: stored.profiles)
    }
}

/// The profiles in the preferences, read again only when they change.
public final class ApplicationProfilePreference {
    private let read: () -> String?
    private var raw: String?
    private var profiles = ApplicationProfiles()
    public init(read: @escaping () -> String? = { UserDefaults.standard.string(forKey: ApplicationProfiles.preferenceKey) }) { self.read = read }
    public func current() -> ApplicationProfiles {
        let value = read()
        if value != raw { raw = value; profiles = ApplicationProfiles.decode(value) }
        return profiles
    }
}

/// Decides the mode in which an application starts. What the user chooses there
/// holds until it is left, and does not follow into the next one.
public struct StartingModes: Equatable, Sendable {
    private var application: String?
    /// The mode before the first application that starts in its own.
    private var outside: ApplicationProfile.StartingMode?
    public init() {}
    /// The mode to change to, or nil to leave it as it is.
    public mutating func enter(_ next: String?, now: ApplicationProfile.StartingMode, profiles: ApplicationProfiles) -> ApplicationProfile.StartingMode? {
        guard let next, next != application else { return nil }
        application = next
        let wanted: ApplicationProfile.StartingMode?
        if let starts = profiles[next]?.starts { outside = outside ?? now; wanted = starts } else { wanted = outside; outside = nil }
        return wanted == now ? nil : wanted
    }
}
