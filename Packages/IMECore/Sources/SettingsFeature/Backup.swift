import Foundation
import Domain
import Application

public enum BackupError: Error, LocalizedError {
    case tooLarge, notABackup, newerVersion, tooManyRecords
    case wrongPassphrase, shortPassphrase, encryptionUnavailable
    public var errorDescription: String? {
        switch self {
        case .wrongPassphrase: "パスフレーズが違うか、ファイルが壊れています。"
        case .shortPassphrase: "パスフレーズは\(BackupSeal.minimumPassphrase)文字以上にしてください。"
        case .encryptionUnavailable: "このシステムでは、暗号化したバックアップを扱えません。"
        case .tooLarge: "ファイルが大きすぎます。OreoreIMEで書き出したバックアップを選んでください。"
        case .tooManyRecords: "登録できる件数を超えています。OreoreIMEで書き出したバックアップを選んでください。"
        case .notABackup: "OreoreIMEのバックアップとして読み取れません。壊れているか、別の種類のファイルです。"
        case .newerVersion: "このバックアップは、対応していない版で作られています。OreoreIMEを更新してから復元してください。"
        }
    }
}

/// Preferences worth moving to another Mac. Only what is named here is ever
/// written to a file, so nothing secret can slip in; nil means never chosen.
public struct BackupSettings: Codable, Equatable, Sendable {
    public var learningEnabled: Bool?
    public var learnsEverywhere: Bool?
    public var learningApplications: [String]?
    public var usesLearning: Bool?
    public var automaticSuggestions: Bool?
    public var correctionCandidates: Bool?
    public var proofreading: Bool?
    public var closingBrackets: Bool?
    public var liveConversion: String?
    public var panelTransparency: Double?
    public var panelAnimation: Bool?
    public var panelMarksRegistered: Bool?
    public var shortcuts: CandidateShortcuts?
    public var romanTable: RomanTable?
    public var snippets: [Snippet]?
    /// Only the choice; how often each was used is not written out.
    public var snippetsByUse: Bool?
    public var profiles: [ApplicationProfile]?
    /// Whether it is on now is left out: that is about the moment.
    public var privateApplications: [String]?
    public var privateUsesDictionary: Bool?
    public var privateUsesSnippets: Bool?

    init(_ stored: SettingsSnapshot, _ preferences: UserDefaults) {
        learningEnabled = stored.learningEnabled; learnsEverywhere = stored.learnsEverywhere
        learningApplications = stored.allowedApplications.sorted(); usesLearning = stored.policy.useLearning
        automaticSuggestions = preferences.object(forKey: Preferences.automaticSuggestions.key) as? Bool
        correctionCandidates = preferences.object(forKey: Preferences.correctionCandidates.key) as? Bool
        proofreading = preferences.object(forKey: Preferences.proofreading.key) as? Bool
        closingBrackets = preferences.object(forKey: Preferences.closingBrackets.key) as? Bool
        liveConversion = LiveConversionMode(preferences: preferences).rawValue
        panelTransparency = preferences.object(forKey: Preferences.panelTransparency.key) as? Double
        panelAnimation = preferences.object(forKey: Preferences.panelAnimation.key) as? Bool
        panelMarksRegistered = preferences.object(forKey: Preferences.panelMarksRegistered.key) as? Bool
        shortcuts = preferences.string(forKey: Preferences.candidateShortcuts.key).map(CandidateShortcuts.decode)
        romanTable = preferences.string(forKey: Preferences.romanTable.key).map(RomanTable.decode)
        privateApplications = preferences.string(forKey: Preferences.privateApplications.key).map(PrivateInput.identifiers)
        snippetsByUse = preferences.object(forKey: Preferences.snippetsByUse.key) as? Bool
        let own = ApplicationProfiles.decode(preferences.string(forKey: Preferences.applicationProfiles.key)).profiles
        profiles = own.isEmpty ? nil : own
        privateUsesDictionary = preferences.object(forKey: Preferences.privateUsesDictionary.key) as? Bool
        privateUsesSnippets = preferences.object(forKey: Preferences.privateUsesSnippets.key) as? Bool
        let library = SnippetLibrary.decode(preferences.string(forKey: Preferences.snippets.key))
        snippets = library.snippets.isEmpty ? nil : library.snippets
    }
    /// Drop what this version would not accept, and say how much that was.
    mutating func validate() -> Int {
        var dropped = 0
        func check<Value>(_ value: inout Value?, _ valid: (Value) -> Bool) { if let known = value, !valid(known) { value = nil; dropped += 1 } }
        check(&liveConversion) { LiveConversionMode(rawValue: $0) != nil }
        check(&panelTransparency) { $0.isFinite && (0...1).contains($0) }
        check(&shortcuts) { $0.version == 1 && $0.validationError == nil }
        check(&romanTable) { $0.validationError == nil }
        func identifiers(_ list: [String]) -> Bool { list.count <= 1_000 && list.allSatisfy { !$0.isEmpty && $0.count <= 256 && !$0.contains(where: \.isNewline) && !$0.contains("\0") } }
        check(&privateApplications, identifiers)
        check(&learningApplications, identifiers)
        if let given = profiles {
            let kept = ApplicationProfiles(keeping: given).profiles
            dropped += given.count - kept.count; profiles = kept.isEmpty ? nil : kept
        }
        if let given = snippets {
            let kept = SnippetLibrary(keeping: given).snippets
            dropped += given.count - kept.count; snippets = kept.isEmpty ? nil : kept
        }
        return dropped
    }
    func learning(over current: SettingsSnapshot) -> LearningPreferences {
        LearningPreferences(enabled: learningEnabled ?? current.learningEnabled, applications: learningApplications.map(Set.init) ?? current.allowedApplications,
                            everywhere: learnsEverywhere ?? current.learnsEverywhere, useSaved: usesLearning ?? current.policy.useLearning)
    }
    /// What was never chosen returns to the standard only when replacing everything.
    func apply(to preferences: UserDefaults, replacing: Bool) {
        let values: [(String, Any?)] = [
            (Preferences.automaticSuggestions.key, automaticSuggestions), (Preferences.correctionCandidates.key, correctionCandidates), (Preferences.proofreading.key, proofreading), (Preferences.closingBrackets.key, closingBrackets), (Preferences.liveConversion.key, liveConversion), (Preferences.panelTransparency.key, panelTransparency),
            (Preferences.panelAnimation.key, panelAnimation), (Preferences.panelMarksRegistered.key, panelMarksRegistered),
            (Preferences.candidateShortcuts.key, shortcuts?.encoded()), (Preferences.romanTable.key, romanTable?.encoded()),
            (Preferences.privateUsesDictionary.key, privateUsesDictionary), (Preferences.privateUsesSnippets.key, privateUsesSnippets), (Preferences.snippetsByUse.key, snippetsByUse)
        ]
        // Adding never makes an application less private.
        let kept = replacing ? [] : PrivateInput.identifiers(preferences.string(forKey: Preferences.privateApplications.key) ?? "")
        let shut = Set(kept + (privateApplications ?? [])).sorted().joined(separator: "\n")
        if shut.isEmpty { preferences.removeObject(forKey: Preferences.privateApplications.key) } else { preferences.set(shut, forKey: Preferences.privateApplications.key) }
        // Like the other settings, the backup counts where both know an application.
        if replacing || profiles != nil {
            let here = replacing ? [] : ApplicationProfiles.decode(preferences.string(forKey: Preferences.applicationProfiles.key)).profiles
            let all = ApplicationProfiles(keeping: (profiles ?? []) + here)
            if all.profiles.isEmpty { preferences.removeObject(forKey: Preferences.applicationProfiles.key) } else { preferences.set(all.encoded(), forKey: Preferences.applicationProfiles.key) }
        }
        if snippetsByUse == false { preferences.removeObject(forKey: Preferences.snippetUses.key) }
        // Snippets are written by hand: adding a backup never takes one away.
        if replacing || snippets != nil {
            let here = replacing ? SnippetLibrary() : SnippetLibrary.decode(preferences.string(forKey: Preferences.snippets.key))
            let all = here.adding(SnippetLibrary(keeping: snippets ?? []))
            if all.snippets.isEmpty { preferences.removeObject(forKey: Preferences.snippets.key) } else { preferences.set(all.encoded(), forKey: Preferences.snippets.key) }
        }
        for (key, value) in values {
            if let value { preferences.set(value, forKey: key) } else if replacing { preferences.removeObject(forKey: key) }
        }
    }
}

/// A file with the dictionary, the rules, the settings and, when asked for, the learning history.
public struct Backup: Sendable {
    public static let maximumBytes = 64 * 1024 * 1024
    static let format = "OreoreIME backup", version = 1
    public let created: Date?
    public let entries: [DictionaryEntry]
    public let rules: [CandidateRule]
    public let settings: BackupSettings
    /// nil when the history was left out.
    public let statistics: [CandidateStatistics]?
    /// Records that repeat an earlier one, and records and settings that cannot be used.
    public let duplicateCount: Int, invalidCount: Int
    /// Whether the file was locked with a passphrase. A plain one can be read by anyone who has it.
    public let encrypted: Bool

    private struct Word: Codable { let reading: String, surface: String, annotation: String? }
    private struct Rule: Codable { let reading: String, surface: String, kind: String, weight: Int, enabled: Bool }
    private struct Choice: Codable { let reading: String, surface: String, chosen: Int, passedOver: Int }
    private struct File: Encodable {
        let format: String, version: Int, created: String
        let dictionary: [Word], rules: [Rule], settings: BackupSettings, learning: [Choice]?
    }
    /// A record that does not decode must not take the others with it.
    private struct Lossy<Value: Decodable>: Decodable {
        let value: Value?
        init(from decoder: any Decoder) throws { value = try? Value(from: decoder) }
    }
    private struct Header: Decodable { let format: String, version: Int }
    private struct Contents: Decodable {
        let created: String?
        let dictionary: [Lossy<Word>], rules: [Lossy<Rule>], settings: Lossy<BackupSettings>?, learning: [Lossy<Choice>]?
    }

    public static func encode(_ stored: SettingsSnapshot, preferences: UserDefaults, includingLearning: Bool, now: Date = Date()) throws -> Data {
        func ordered(_ a: CandidateKey, _ b: CandidateKey) -> Bool { (a.reading, a.surface) < (b.reading, b.surface) }
        let policy = stored.policy
        let file = File(format: format, version: version, created: ISO8601DateFormatter().string(from: now),
            dictionary: policy.dictionary.sorted { ordered($0.key, $1.key) }.map { Word(reading: $0.key.reading, surface: $0.key.surface, annotation: $0.annotation) },
            rules: policy.rules.values.sorted { ordered($0.key, $1.key) }.map { Rule(reading: $0.key.reading, surface: $0.key.surface, kind: $0.kind.rawValue, weight: $0.weight, enabled: $0.enabled) },
            settings: BackupSettings(stored, preferences),
            learning: includingLearning ? policy.statistics.values.sorted { ordered($0.key, $1.key) }.map { Choice(reading: $0.key.reading, surface: $0.key.surface, chosen: $0.positiveCount, passedOver: $0.negativeCount) } : nil)
        let encoder = JSONEncoder(); encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        return try encoder.encode(file)
    }

    public static func read(_ url: URL) throws -> Backup {
        try Backup(SelectedFile.read(url, limit: maximumBytes))
    }
    /// The file as it is, which may be locked: base64 makes a locked file larger.
    static func readFile(_ url: URL) throws -> Data {
        let data = try SelectedFile.read(url, limit: maximumBytes * 2)
        guard data.count <= maximumBytes * 2 else { throw BackupError.tooLarge }
        return data
    }
    /// The backup, unlocked with the passphrase when it was locked with one.
    public init(_ data: Data, passphrase: String?) throws {
        if BackupSeal.isSealed(data) {
            guard let passphrase else { throw BackupError.wrongPassphrase }
            try self.init(plain: BackupSeal.open(data, passphrase: passphrase), encrypted: true)
        } else { try self.init(plain: data, encrypted: false) }
    }
    public init(_ data: Data) throws { try self.init(data, passphrase: nil) }

    private init(plain data: Data, encrypted: Bool) throws {
        self.encrypted = encrypted
        guard data.count <= Self.maximumBytes else { throw BackupError.tooLarge }
        let decoder = JSONDecoder()
        guard let header = try? decoder.decode(Header.self, from: data), header.format == Self.format else { throw BackupError.notABackup }
        guard header.version == Self.version else { throw header.version > Self.version ? BackupError.newerVersion : .notABackup }
        guard let contents = try? decoder.decode(Contents.self, from: data) else { throw BackupError.notABackup }
        guard contents.dictionary.count <= ImportLimits.dictionaryWords, contents.rules.count <= ImportLimits.rules,
              contents.learning?.count ?? 0 <= ImportLimits.choices else { throw BackupError.tooManyRecords }
        var duplicates = 0, invalid = 0
        func unique<Record, Value>(_ records: [Lossy<Record>], _ key: (Value) -> CandidateKey, _ make: (Record) throws -> Value?) -> [Value] {
            var seen: Set<CandidateKey> = []
            return records.compactMap { record in
                guard let record = record.value, let value = try? make(record) else { invalid += 1; return nil }
                guard seen.insert(key(value)).inserted else { duplicates += 1; return nil }
                return value
            }
        }
        func key(_ reading: String, _ surface: String, _ annotation: String = "") throws -> CandidateKey? {
            guard ImportLimits.problem(reading: reading, surface: surface, annotation: annotation) == nil,
                  !surface.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
            return try CandidateKey(reading: reading, surface: surface)
        }
        entries = unique(contents.dictionary, \.key) { word in
            try key(word.reading, word.surface, word.annotation ?? "").map { DictionaryEntry(key: $0, annotation: word.annotation ?? "") }
        }
        rules = unique(contents.rules, \.key) { rule in
            guard let kind = RuleKind(rawValue: rule.kind) else { return nil }
            return try key(rule.reading, rule.surface).map { try CandidateRule(key: $0, kind: kind, weight: rule.weight, enabled: rule.enabled) }
        }
        statistics = contents.learning.map { records in
            unique(records, \.key) { choice in
                guard (0...1_000_000).contains(choice.chosen), (0...1_000).contains(choice.passedOver), choice.chosen + choice.passedOver > 0 else { return nil }
                return try key(choice.reading, choice.surface).map { CandidateStatistics(key: $0, positiveCount: choice.chosen, negativeCount: choice.passedOver) }
            }
        }
        var settings = contents.settings?.value ?? BackupSettings()
        if contents.settings != nil, contents.settings?.value == nil { invalid += 1 }
        invalid += settings.validate()
        self.settings = settings; duplicateCount = duplicates; invalidCount = invalid
        created = contents.created.flatMap { ISO8601DateFormatter().date(from: $0) }
    }
}
extension BackupSettings { init() {} }

/// What a restore would do to one kind of data.
public struct RestoreCount: Equatable, Sendable {
    public let added: Int, same: Int, conflicting: Int
}
public struct BackupPreview: Identifiable, Sendable {
    public let id = UUID()
    public let fileName: String
    public let backup: Backup
}
/// A backup that has to be unlocked before it can be shown.
public struct LockedBackup: Identifiable, Sendable {
    public let id = UUID()
    public let fileName: String
    let data: Data
}
public struct RestoreOptions: Equatable, Sendable {
    /// Remove what is here now instead of adding to it.
    public var replacing = false
    /// Which side wins when both know the same reading and spelling differently.
    public var preferringBackup = false
    public var settings = true
    public var learning = true
    public init() {}
}
