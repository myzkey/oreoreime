import Foundation
import Testing
import Domain
@testable import Session

@MainActor private final class ShortcutPreference { var value = CandidateShortcuts.defaults }

@Suite("候補ショートカット設定") struct CandidateShortcutTests {
    private var custom: CandidateShortcuts { CandidateShortcuts(block: .init(code:51,modifiers:.shift), undo:.init(code:6,modifiers:[.control,.shift])) }
    @Test func defaultsAndValidSettingsRoundTrip() {
        #expect(CandidateShortcuts.decode(nil) == .defaults)
        #expect(CandidateShortcuts.defaults.block.display == "⌃⌫")
        #expect(CandidateShortcuts.defaults.undo.display == "⌃Z")
        #expect(custom.validationError == nil && CandidateShortcuts.decode(custom.encoded()) == custom)
    }
    @Test func corruptedUnsupportedAndConflictingPreferencesFallBackSafely() throws {
        let invalid = ["", "not json", String(decoding: try JSONEncoder().encode(CandidateShortcuts(version:2)),as:UTF8.self),
            String(decoding: try JSONEncoder().encode(CandidateShortcuts(block:.init(code:51,modifiers:[]))),as:UTF8.self),
            String(decoding: try JSONEncoder().encode(CandidateShortcuts(block:.init(code:6,modifiers:.control))),as:UTF8.self),
            String(decoding: try JSONEncoder().encode(CandidateShortcuts(block:.init(code:45,modifiers:.control))),as:UTF8.self)]
        for raw in invalid { #expect(CandidateShortcuts.decode(raw) == .defaults) }
        #expect(CandidateShortcut(code:51,modifiers:ShortcutModifiers(rawValue:128)).validationError == .unsupportedKey)
    }
    @Test func validationProtectsTypingNavigationAndDistinctActions() {
        #expect(CandidateShortcut(code:0,modifiers:[]).validationError == .modifierRequired)
        #expect(CandidateShortcut(code:0,modifiers:.shift).validationError == .modifierRequired)
        #expect(CandidateShortcut(code:53,modifiers:.control).validationError == .unsupportedKey)
        for code: UInt16 in [45,35,4,38,40,15,9] { #expect(CandidateShortcut(code:code,modifiers:.control).validationError == .reserved) }
        #expect(CandidateShortcut(code:35,modifiers:[.control,.option]).validationError == .reserved)
        #expect(CandidateShortcut(code:12,modifiers:.command).validationError == .reserved)
        #expect(CandidateShortcuts(block:.init(code:6,modifiers:.control)).validationError == .duplicate)
        #expect(CandidateShortcut(code:51,modifiers:.command).validationError == nil)
    }
    @Test @MainActor func changesApplyImmediatelyToAnExistingSessionAndHints() async throws {
        let preference = ShortcutPreference(), h = try SessionFixture(automaticSuggestionsEnabled:{true},shortcutSettings:{preference.value})
        h.type("soshiki"); await h.session.waitForIdle(); h.press(125)
        let target = h.session.candidates[0]
        preference.value = custom
        #expect(!h.press(51,modifiers:.control))
        #expect(!h.press(51,modifiers:[.control,.option]))
        #expect(await h.store.rules().isEmpty)
        #expect(h.presenter.shortcuts == custom)
        h.press(51,modifiers:.shift); await h.session.waitForIdle()
        #expect(await h.store.rules()[target.key]?.kind == .block)
        #expect(h.client.inserted.isEmpty && !h.session.candidates.contains(target))
        #expect(!h.press(6,modifiers:.control))
        h.press(6,modifiers:[.control,.shift]); await h.session.waitForIdle()
        #expect(await h.store.rules().isEmpty)
        #expect(h.session.candidates.contains(target) && h.client.inserted.isEmpty)
    }
    @Test @MainActor func configuredShortcutsStillRequireCandidateContextAndExplicitSelection() async throws {
        let h = try SessionFixture(automaticSuggestionsEnabled:{true},shortcutSettings:{custom})
        #expect(!h.press(51,modifiers:.shift))
        h.type("soshiki"); await h.session.waitForIdle()
        h.press(51,modifiers:.shift)
        #expect(h.presenter.message?.contains("⇧⌫") == true && h.session.suggesting)
        #expect(await h.store.rules().isEmpty)
        h.press(53); h.press(53)
        #expect(!h.press(6,modifiers:[.control,.shift]))
    }
    @Test func encodedPreferencesCanBeReloadedFromAnIsolatedDefaultsDomain() throws {
        let name="oreoreime-shortcut-tests-\(UUID())", defaults=try #require(UserDefaults(suiteName:name))
        defer { defaults.removePersistentDomain(forName:name) }
        defaults.set(custom.encoded(),forKey:CandidateShortcuts.preferenceKey)
        let reloaded=CandidateShortcuts.decode(UserDefaults(suiteName:name)?.string(forKey:CandidateShortcuts.preferenceKey))
        #expect(reloaded == custom)
        defaults.set(CandidateShortcuts.defaults.encoded(),forKey:CandidateShortcuts.preferenceKey)
        #expect(CandidateShortcuts.decode(defaults.string(forKey:CandidateShortcuts.preferenceKey)) == .defaults)
    }
    @Test @MainActor func commandAndOptionBindingsWorkOnlyInCandidateContext() async throws {
        let settings = CandidateShortcuts(block:.init(code:51,modifiers:.option),undo:.init(code:6,modifiers:.command))
        let h = try SessionFixture(shortcutSettings:{settings}); await h.convert()
        let target = h.session.candidates[0]
        h.press(51,modifiers:.option); await h.session.waitForIdle()
        #expect(await h.store.rules()[target.key]?.kind == .block)
        h.press(6,modifiers:.command); await h.session.waitForIdle()
        #expect(await h.store.rules().isEmpty)
        #expect(h.session.candidates.contains(target) && h.client.inserted.isEmpty)
        h.press(53); h.press(53)
        #expect(!h.press(6,modifiers:.command))
    }

}
