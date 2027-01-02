import Foundation

/// One value kept in the user's defaults: its name there, what it is when it was
/// never chosen, and whether a backup carries it to another Mac.
public struct Preference<Value: Sendable>: Sendable {
    public let key: String
    public let defaultValue: Value
    public let isBackedUp: Bool
    init(_ key: String, _ defaultValue: Value, backedUp: Bool) {
        self.key = key; self.defaultValue = defaultValue; self.isBackedUp = backedUp
    }
}

public extension Preference where Value == Bool {
    /// The stored choice, or the default when there is none.
    func value(in preferences: UserDefaults) -> Bool { preferences.object(forKey: key) as? Bool ?? defaultValue }
}

/// Every key this input method keeps in UserDefaults. The names are what earlier
/// versions wrote, so they must never change; everything else refers to them here.
public enum Preferences {
    // Input and shortcuts
    public static let automaticSuggestions = Preference("AutomaticSuggestionsEnabled", true, backedUp: true)
    public static let correctionCandidates = Preference("CorrectionCandidatesEnabled", true, backedUp: true)
    /// Off until it is turned on.
    public static let proofreading = Preference("ProofreadingEnabled", false, backedUp: true)
    /// Words of the field offered with Tab. Off until it is turned on, and a permission
    /// for this Mac, so not backed up. See docs/field-words.md.
    public static let fieldWords = Preference("FieldWordCompletionEnabled", false, backedUp: false)
    /// Keys that begin text where code stands go in as they are. Off until it is turned on,
    /// and a permission for this Mac to read before the caret, so not backed up. See docs/code-places.md.
    public static let codePlaces = Preference("CodePlacesEnabled", false, backedUp: false)
    public static let liveConversion = Preference("LiveConversionMode", LiveConversionMode.learned, backedUp: true)
    public static let candidateShortcuts = Preference("CandidateShortcutsV1", "", backedUp: true)
    public static let romanTable = Preference("RomanTableV1", "", backedUp: true)
    // Candidate panel
    public static let panelTransparency = Preference("CandidatePanelTransparency", 1.0, backedUp: true)
    public static let panelAnimation = Preference("CandidatePanelAnimationEnabled", true, backedUp: true)
    /// Whether a word from the user dictionary says so beside it.
    public static let panelMarksRegistered = Preference("CandidatePanelMarksUserDictionary", true, backedUp: true)
    // Snippets and applications
    public static let snippets = Preference("Snippets", "", backedUp: true)
    public static let snippetsByUse = Preference("SnippetsByUse", true, backedUp: true)
    /// How often each snippet was used. Never written to a backup.
    public static let snippetUses = Preference("SnippetUses", Data?.none, backedUp: false)
    public static let applicationProfiles = Preference("ApplicationProfiles", "", backedUp: true)
    // Private input. Whether it is on now is about the moment, so it is not backed up.
    public static let privateInput = Preference("PrivateInputEnabled", false, backedUp: false)
    public static let privateApplications = Preference("PrivateInputApplications", "", backedUp: true)
    public static let privateUsesDictionary = Preference("PrivateInputUsesDictionary", true, backedUp: true)
    public static let privateUsesSnippets = Preference("PrivateInputUsesSnippets", true, backedUp: true)
    // Clipboard
    public static let clipboardHistory = Preference("ClipboardHistoryEnabled", false, backedUp: false)
    public static let clipboardHidesPreview = Preference("ClipboardHidesPreview", false, backedUp: false)
    // Kept by the input method itself
    /// The last base mode, hiragana or direct, so that it survives a restart.
    public static let persistentInputMode = Preference("OreoreIMEPersistentInputMode", String?.none, backedUp: false)
    /// Opt-in connection diagnostics; set by hand for a bug report.
    public static let imkDiagnostics = Preference("IMKDiagnosticsEnabled", false, backedUp: false)

    /// Each key with whether it is backed up, for checking that none is used twice
    /// and that the backup carries what it should.
    public static let all: [(key: String, isBackedUp: Bool)] = {
        func entry<Value>(_ preference: Preference<Value>) -> (key: String, isBackedUp: Bool) { (preference.key, preference.isBackedUp) }
        return [entry(automaticSuggestions), entry(correctionCandidates), entry(proofreading), entry(fieldWords), entry(codePlaces), entry(liveConversion),
                entry(candidateShortcuts), entry(romanTable), entry(panelTransparency), entry(panelAnimation), entry(panelMarksRegistered),
                entry(snippets), entry(snippetsByUse), entry(snippetUses), entry(applicationProfiles),
                entry(privateInput), entry(privateApplications), entry(privateUsesDictionary), entry(privateUsesSnippets),
                entry(clipboardHistory), entry(clipboardHidesPreview), entry(persistentInputMode), entry(imkDiagnostics)]
    }()
}
