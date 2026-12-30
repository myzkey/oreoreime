import Foundation
import Domain

/// The session owns editing; a concrete transliterator is supplied at the edge.
/// Implementations may be value types and never cross the session's main actor.
public protocol CompositionEditing {
    var text: String { get }
    var committedText: String { get }
    /// The keys as typed, for turning a composition into Latin letters.
    var typedText: String { get }
    /// The same for some of the characters; nil unless those keys were really typed.
    func typedText(in range: Range<Int>) -> String?
    /// What keys would have become if typed on their own.
    func spelled(_ keys: String) -> String?
    var cursorUTF16: Int { get }
    mutating func insert(_ text: String)
    /// A kana from a key of a kana keyboard, and the key as typed.
    mutating func insertKana(_ kana: Character, keys: String)
    /// Start over with text that is already in its final form.
    mutating func load(_ text: String)
    mutating func deleteBackward()
    /// Drop the beginning, which has been confirmed on its own.
    mutating func removeFirst(_ count: Int)
    mutating func move(_ delta: Int)
    mutating func clear()
}

public extension CompositionEditing {
    var typedText: String { text }
    mutating func load(_ text: String) { clear(); insert(text) }
    mutating func insertKana(_ kana: Character, keys: String) { insert(String(kana)) }
    func typedText(in range: Range<Int>) -> String? { nil }
    func spelled(_ keys: String) -> String? { nil }
}

/// Addresses for a postal code of seven digits; none when it is not in use.
public protocol AddressLookup: Sendable {
    func addresses(postalCode: String) -> [String]
}

/// English spellings of a loanword written in hiragana; none for other readings.
public protocol LoanwordLookup: Sendable {
    func spellings(reading: String) -> [String]
}

/// Conversion can read policy but cannot mutate rules or learning preferences.
public protocol PolicySnapshotReading: Sendable {
    func snapshot() async throws -> PolicySnapshot
}
public protocol PolicyStore: PolicySnapshotReading {
    func setRule(_ rule: CandidateRule) async throws
    func removeRule(_ id: UUID) async throws
    func undoRule() async throws
    func undoRule(expectedRevision: UInt64) async throws
}
public enum PolicyWriteError: Error { case staleRevision }
public extension PolicyStore {
    func undoRule(expectedRevision: UInt64) async throws {
        guard try await snapshot().revision == expectedRevision else { throw PolicyWriteError.staleRevision }
        try await undoRule()
    }
}
public protocol SessionPolicyStore: PolicyStore {
    /// `passedOver` are the candidates offered above the confirmed one, `pairs`
    /// the words in it with the phrases before them.
    func recordConfirmation(_ key: CandidateKey, passedOver: [CandidateKey], pairs: [PhrasePair], application: String?, secure: Bool) async throws
    /// Whether anything of this application may be kept or used at all.
    func learns(from application: String?) async throws -> Bool
    /// Forget what the latest confirmations of these keys taught.
    func withdrawConfirmations(_ keys: [CandidateKey]) async throws
}
public extension SessionPolicyStore {
    func recordConfirmation(_ key: CandidateKey, application: String?, secure: Bool) async throws {
        try await recordConfirmation(key, passedOver: [], pairs: [], application: application, secure: secure)
    }
    func recordConfirmation(_ key: CandidateKey, passedOver: [CandidateKey], application: String?, secure: Bool) async throws {
        try await recordConfirmation(key, passedOver: passedOver, pairs: [], application: application, secure: secure)
    }
}

/// Policy and learning preferences captured in one repository operation.
public struct SettingsSnapshot: Sendable {
    public let policy: PolicySnapshot
    public let learningEnabled: Bool
    /// Every application may be learned from; `allowedApplications` is then unused.
    public let learnsEverywhere: Bool
    public let allowedApplications: Set<String>
    public let canUndoRule: Bool
    public init(policy: PolicySnapshot, learningEnabled: Bool, allowedApplications: Set<String>, learnsEverywhere: Bool = false, canUndoRule: Bool = false) {
        self.policy = policy; self.learningEnabled = learningEnabled; self.allowedApplications = allowedApplications
        self.learnsEverywhere = learnsEverywhere; self.canUndoRule = canUndoRule
    }
}
public struct DictionaryImportResult: Sendable {
    public let added: Int
    /// Words already there whose annotation was replaced.
    public let updated: Int
    public let skipped: Int
    public init(added: Int, updated: Int = 0, skipped: Int) { self.added = added; self.updated = updated; self.skipped = skipped }
}
/// Where a file of words came from, kept with the words it added. Only text:
/// nothing here is opened or followed.
public struct DictionarySource: Equatable, Sendable, Identifiable {
    public let id: UUID
    public var fileName: String
    /// SKK, TSV, CSV or plist.
    public var format: String
    public var url: String
    public var version: String
    public var license: String
    /// The copyright notice that has to go with the words.
    public var notice: String
    /// Of the file as it was read.
    public var sha256: String
    public var importedAt: Date
    /// Written by the store: words that were new.
    public var added: Int
    /// Records of the file that were left out.
    public var excluded: Int
    public init(id: UUID = UUID(), fileName: String, format: String, url: String = "", version: String = "", license: String = "", notice: String = "",
                sha256: String = "", importedAt: Date = Date(), added: Int = 0, excluded: Int = 0) {
        self.id = id; self.fileName = fileName; self.format = format; self.url = url; self.version = version; self.license = license
        self.notice = notice; self.sha256 = sha256; self.importedAt = importedAt; self.added = added; self.excluded = excluded
    }
}
public struct LearningPreferences: Equatable, Sendable {
    public let enabled: Bool
    public let applications: Set<String>
    public let everywhere: Bool
    public let useSaved: Bool
    public init(enabled: Bool, applications: Set<String>, everywhere: Bool, useSaved: Bool) {
        self.enabled = enabled; self.applications = applications; self.everywhere = everywhere; self.useSaved = useSaved
    }
}
/// Everything to bring back at once. What is nil stays as it is.
public struct RestoreRequest: Sendable {
    public let entries: [DictionaryEntry]
    public let rules: [CandidateRule]
    public let statistics: [CandidateStatistics]?
    public let learning: LearningPreferences?
    public let replacing: Bool
    /// On a conflict, the incoming record wins instead of the stored one.
    public let preferringIncoming: Bool
    public init(entries: [DictionaryEntry], rules: [CandidateRule], statistics: [CandidateStatistics]?, learning: LearningPreferences?, replacing: Bool, preferringIncoming: Bool) {
        self.entries = entries; self.rules = rules; self.statistics = statistics; self.learning = learning
        self.replacing = replacing; self.preferringIncoming = preferringIncoming
    }
}
public protocol SettingsStore: PolicyStore {
    /// All or nothing: after a failure everything is as it was.
    func restore(_ request: RestoreRequest) async throws
    func settingsSnapshot() async throws -> SettingsSnapshot
    func saveEntry(_ entry: DictionaryEntry) async throws
    /// Atomic append. Existing entries keep their ID, and their annotation too
    /// unless a new one is given and `replacingAnnotations` is set.
    /// `source`, when given, is recorded in the same transaction.
    func importEntries(_ entries: [DictionaryEntry], replacingAnnotations: Bool, source: DictionarySource?) async throws -> DictionaryImportResult
    /// The files imported so far, the latest first.
    func dictionarySources() async throws -> [DictionarySource]
    func removeEntry(_ id: UUID) async throws
    func setLearning(enabled: Bool, applications: Set<String>, everywhere: Bool, useSaved: Bool) async throws
    func resetStatistics(key: CandidateKey?) async throws
}
public extension SettingsStore {
    func importEntries(_ entries: [DictionaryEntry]) async throws -> DictionaryImportResult {
        try await importEntries(entries, replacingAnnotations: false, source: nil)
    }
    func importEntries(_ entries: [DictionaryEntry], replacingAnnotations: Bool) async throws -> DictionaryImportResult {
        try await importEntries(entries, replacingAnnotations: replacingAnnotations, source: nil)
    }
    func setLearning(enabled: Bool, applications: Set<String>, useSaved: Bool) async throws {
        try await setLearning(enabled: enabled, applications: applications, everywhere: false, useSaved: useSaved)
    }
}

/// The copied text that is there now comes first in `items`.
public struct ClipboardResult: Equatable, Sendable {
    public let current: ClipboardContent
    public let items: [ClipboardItem]
    public init(current: ClipboardContent, items: [ClipboardItem]) { self.current = current; self.items = items }
}
/// Asked only when the user calls for it. The system may ask the user first, so
/// the answer can take any time.
@MainActor public protocol ClipboardReading: AnyObject {
    func read() async -> ClipboardResult
    var hidesPreview: Bool { get }
}
