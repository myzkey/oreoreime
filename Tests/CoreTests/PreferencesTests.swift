import Foundation
import Testing
import Domain
import Application
@testable import SettingsFeature

@Suite("設定のキー") struct PreferencesTests {
    /// What earlier versions wrote. Renaming one would lose the user's choice.
    @Test func keysAreTheOnesAlreadyStored() {
        #expect(Preferences.all.map(\.key) == [
            "AutomaticSuggestionsEnabled", "CorrectionCandidatesEnabled", "ProofreadingEnabled", "FieldWordCompletionEnabled", "ClosingBracketMatchingEnabled", "LiveConversionMode",
            "CandidateShortcutsV1", "RomanTableV1", "CandidatePanelTransparency", "CandidatePanelAnimationEnabled", "CandidatePanelMarksUserDictionary",
            "Snippets", "SnippetsByUse", "SnippetUses", "ApplicationProfiles",
            "PrivateInputEnabled", "PrivateInputApplications", "PrivateInputUsesDictionary", "PrivateInputUsesSnippets",
            "ClipboardHistoryEnabled", "ClipboardHidesPreview", "OreoreIMEPersistentInputMode", "IMKDiagnosticsEnabled"])
        #expect(Set(Preferences.all.map(\.key)).count == Preferences.all.count)
        #expect(Misreading.preferenceKey == Preferences.correctionCandidates.key && Proofreader.preferenceKey == Preferences.proofreading.key)
        #expect(LiveConversionMode.key == Preferences.liveConversion.key && PrivateInput.enabledKey == Preferences.privateInput.key)
    }

    @Test func defaultsAreThoseUsedWhenNothingWasChosen() throws {
        let name = "preferences-\(UUID().uuidString)", empty = try #require(UserDefaults(suiteName: name)); defer { empty.removePersistentDomain(forName: name) }
        #expect(Preferences.automaticSuggestions.value(in: empty) && Preferences.correctionCandidates.value(in: empty) && !Preferences.proofreading.value(in: empty) && !Preferences.fieldWords.value(in: empty) && !Preferences.closingBrackets.value(in: empty))
        #expect(LiveConversionMode(preferences: empty) == .learned && CandidateAppearance(preferences: empty) == CandidateAppearance())
        #expect(PrivateInput(preferences: empty) == PrivateInput() && SnippetUsePreference.isOn(empty))
    }

    /// Every key marked as backed up moves to another Mac, and no other does.
    @Test func backupCarriesExactlyWhatIsMarked() throws {
        let sourceName = "preferences-source-\(UUID().uuidString)", targetName = "preferences-target-\(UUID().uuidString)"
        let source = try #require(UserDefaults(suiteName: sourceName)), target = try #require(UserDefaults(suiteName: targetName))
        defer { source.removePersistentDomain(forName: sourceName); target.removePersistentDomain(forName: targetName) }
        func flip(_ preference: Preference<Bool>) { source.set(!preference.defaultValue, forKey: preference.key) }
        for preference in [Preferences.automaticSuggestions, Preferences.correctionCandidates, Preferences.proofreading, Preferences.panelAnimation,
                           Preferences.panelMarksRegistered, Preferences.snippetsByUse, Preferences.privateUsesDictionary, Preferences.privateUsesSnippets,
                           Preferences.privateInput, Preferences.clipboardHistory, Preferences.clipboardHidesPreview, Preferences.imkDiagnostics, Preferences.fieldWords, Preferences.closingBrackets] { flip(preference) }
        source.set(LiveConversionMode.always.rawValue, forKey: Preferences.liveConversion.key)
        source.set(0.25, forKey: Preferences.panelTransparency.key)
        source.set(CandidateShortcuts(block: .init(code: 51, modifiers: .shift)).encoded(), forKey: Preferences.candidateShortcuts.key)
        source.set(try RomanTable.standard.setting([".": "．"]).encoded(), forKey: Preferences.romanTable.key)
        source.set(SnippetLibrary(keeping: [Snippet(name: "挨拶", command: "aisatsu", text: "こんにちは")]).encoded(), forKey: Preferences.snippets.key)
        source.set(ApplicationProfiles(keeping: [ApplicationProfile(application: "test.app", suggestions: false)]).encoded(), forKey: Preferences.applicationProfiles.key)
        source.set("test.app", forKey: Preferences.privateApplications.key)
        source.set(Data([1]), forKey: Preferences.snippetUses.key)
        source.set("hiragana", forKey: Preferences.persistentInputMode.key)

        let snapshot = SettingsSnapshot(policy: PolicySnapshot(), learningEnabled: true, allowedApplications: [])
        let written = try JSONEncoder().encode(BackupSettings(snapshot, source))
        try JSONDecoder().decode(BackupSettings.self, from: written).apply(to: target, replacing: true)
        // Settings kept as JSON are written again on restore, perhaps in another order.
        func same(_ value: Any?) -> NSObject? {
            if let text = value as? String, let object = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? NSObject { return object }
            return value as? NSObject
        }
        for (key, isBackedUp) in Preferences.all {
            #expect(source.object(forKey: key) != nil, "\(key) was not set by this test")
            if isBackedUp { #expect(same(target.object(forKey: key)) == same(source.object(forKey: key)), "\(key)") }
            else { #expect(target.object(forKey: key) == nil, "\(key)") }
        }
    }
}
