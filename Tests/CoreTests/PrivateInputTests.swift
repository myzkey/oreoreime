import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import SettingsFeature
@testable import Session

private func key(_ reading: String, _ surface: String) throws -> CandidateKey { try CandidateKey(reading: reading, surface: surface) }
private struct Engine: ConversionEngine {
    var forgets: @Sendable () async -> Void = {}
    func forgetRequests() async { await forgets() }
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) throws -> [Candidate] {
        try (reading == "そしき" ? ["組織", "相識", "素敷"] : [reading]).enumerated().map { Candidate(key: try key(reading, $1), span: TextSpan(count: reading.count), engineRank: $0) }
    }
}
@MainActor private final class Fixture {
    var privacy = PrivateInput(), toggles = 0, shortcuts = CandidateShortcuts.defaults
    let client = TestClient(), presenter = TestPresenter(), store: SQLiteStore
    private(set) var session: InputSession!
    init(_ store: SQLiteStore, live: LiveConversionMode = .off, suggestions: Bool = false, engine: Engine = Engine()) {
        self.store = store
        session = InputSession(composer: RomanComposer(), engine: engine, store: store, presenter: presenter, automaticSuggestionsEnabled: { suggestions },
                               liveConversion: { live }, liveDelay: .milliseconds(1), shortcutSettings: { [unowned self] in shortcuts },
                               snippets: { SnippetLibrary(keeping: [Snippet(name: "署名", command: "sig", text: "よろしく")]) }, privacy: { [unowned self] in privacy })
        session.onTogglePrivateInput = { [unowned self] in toggles += 1; privacy.enabled.toggle() }
        session.activate(client)
    }
    @discardableResult func press(_ code: UInt16, text: String? = nil, _ modifiers: KeyModifiers = []) async -> Bool {
        let handled = session.handle(InputKey(code, text: text, modifiers: modifiers), client: client); await session.waitForIdle(); return handled
    }
    func type(_ keys: String) async { for letter in keys { await press(0, text: String(letter)) } }
    func convert() async -> [String] { await type("soshiki"); await press(49); return presenter.candidates.map(\.key.surface) }
    var learned: Int { get async { await store.snapshot().statistics.values.map(\.positiveCount).reduce(0, +) } }
}
private func taught(_ store: SQLiteStore) async throws {
    for _ in 0..<5 { try await store.recordConfirmation(key("そしき", "素敷"), application: "a", secure: false) }
    try await store.saveEntry(DictionaryEntry(key: key("そしき", "其四季")))
}

@Suite("プライベート入力", .timeLimit(.minutes(1))) @MainActor struct PrivateInputTests {
    @Test func historyIsNeitherUsedNorWritten() async throws {
        try await withTestStore { store, _ in
            try await taught(store); let h = Fixture(store), before = await h.learned
            #expect(await h.convert().first == "素敷"); await h.press(53); await h.press(53)
            h.privacy.enabled = true
            let shown = await h.convert(); #expect(shown.first == "組織" && shown.contains("其四季") && h.session.isPrivateInput)
            await h.press(49); await h.press(36); #expect(h.client.inserted.last != nil); #expect(await h.learned == before)
            _ = await h.convert(); await h.press(35, [.control, .option]); #expect(await store.snapshot().rules.isEmpty); #expect(h.presenter.message?.contains("プライベート") == true)
            await h.press(53); await h.press(53); h.privacy.usesDictionary = false; #expect(await !h.convert().contains("其四季"))
            await h.press(53); await h.press(53)
            // Everything that was there before is there again.
            h.privacy = PrivateInput(); #expect(await h.convert().first == "素敷"); await h.press(36); #expect(await h.learned == before + 1)
        }
    }
    @Test func theEngineForgetsWhatWasAskedBefore() async throws {
        try await withTestStore { store, _ in
            await confirmation("once") { forgot in
                let h = Fixture(store, engine: Engine(forgets: { forgot() })); _ = await h.convert()
                h.privacy.enabled = true; h.session.protectionChanged(); await h.press(49); await h.press(36)
                h.privacy.enabled = false; h.session.protectionChanged(); await h.session.waitForIdle()
            }
        }
    }
    @Test func rulesAreStillFollowed() async throws {
        try await withTestStore { store, _ in
            try await store.setRule(CandidateRule(key: key("そしき", "組織"), kind: .block)); try await store.setRule(CandidateRule(key: key("そしき", "素敷"), kind: .pin))
            let h = Fixture(store); h.privacy.enabled = true; let shown = await h.convert(); #expect(shown.first == "素敷" && !shown.contains("組織"))
        }
    }
    @Test func turningItOnInTheMiddleDropsWhatWasShown() async throws {
        try await withTestStore { store, _ in
            try await taught(store); let h = Fixture(store); _ = await h.convert(); #expect(h.presenter.visible)
            h.privacy.enabled = true; h.session.protectionChanged()
            #expect(!h.presenter.visible && h.session.candidates.isEmpty && h.client.marked.last?.text == "そしき" && h.session.reading == "そしき")
            await h.press(49); #expect(h.presenter.candidates.first?.key.surface == "組織")
        }
    }
    @Test func turningItOffInTheMiddleDoesNotReleaseTheWord() async throws {
        try await withTestStore { store, _ in
            try await taught(store); let h = Fixture(store), before = await h.learned
            h.privacy.enabled = true; await h.type("soshiki"); h.privacy.enabled = false; await h.press(49)
            #expect(h.presenter.candidates.first?.key.surface == "組織"); await h.press(36); #expect(await h.learned == before)
            // Nor is it known as what came before the next word, or taken back into the open.
            _ = await h.convert(); await h.press(36); #expect(await store.snapshot().contexts.count == 0)
        }
    }
    @Test func learnedLiveConversionPausesAndTypingAheadStillWorks() async throws {
        try await withTestStore { store, _ in
            try await taught(store); let h = Fixture(store, live: .learned, suggestions: true)
            await h.type("soshiki"); #expect(h.client.marked.last?.text == "素敷"); await h.press(53); await h.press(53)
            h.privacy.enabled = true; await h.type("soshiki"); #expect(h.client.marked.last?.text == "そしき" && h.presenter.candidates.first?.key.surface == "組織" && h.presenter.visible)
        }
    }
    @Test func applicationsAreAlwaysPrivateAndAnUnknownOneMayBe() async throws {
        let privacy = PrivateInput(applications: ["secret"])
        #expect(privacy.applies(to: "secret") && !privacy.applies(to: "open") && privacy.applies(to: nil) && !PrivateInput().applies(to: nil) && PrivateInput(enabled: true).applies(to: "open"))
        try await withTestStore { store, _ in
            try await taught(store); let h = Fixture(store); h.privacy = privacy
            #expect(await h.convert().first == "素敷"); h.session.deactivate()
            h.client.applicationIdentifier = "secret"; h.session.activate(h.client); #expect(await h.convert().first == "組織"); h.session.deactivate()
            h.client.applicationIdentifier = "open"; h.session.activate(h.client); #expect(await h.convert().first == "素敷")
        }
    }
    @Test func snippetsFollowTheirOwnSwitchAndProtectionStaysAbove() async throws {
        try await withTestStore { store, _ in
            let h = Fixture(store); h.privacy.enabled = true; await h.type(";sig"); await h.press(49); await h.press(36); #expect(h.client.inserted == ["よろしく"])
            h.privacy.usesSnippets = false; await h.type(";sig"); await h.press(49); #expect(h.presenter.candidates.allSatisfy { $0.snippet == nil }); h.session.deactivate(); h.session.activate(h.client)
            try await taught(store); h.privacy = PrivateInput(); h.client.secureInput = true; #expect(await !h.convert().contains("其四季"))
        }
    }
    @Test func aChosenKeySwitchesItAndReachesNobodyElse() async throws {
        try await withTestStore { store, _ in
            let h = Fixture(store); #expect(await !h.press(35, [.control, .shift])); #expect(h.toggles == 0)
            h.shortcuts.keys[.privateInput] = CandidateShortcut(code: 35, modifiers: [.control, .shift])
            #expect(await h.press(35, [.control, .shift])); #expect(h.toggles == 1 && h.session.isPrivateInput)
            #expect(h.session.perform(.action(.privateInput), client: h.client)); #expect(h.toggles == 2 && !h.session.isPrivateInput)
        }
    }
    @Test func aBackupNeverMakesAnApplicationLessPrivate() throws {
        let name = "private-\(UUID().uuidString)", preferences = try #require(UserDefaults(suiteName: name)); defer { preferences.removePersistentDomain(forName: name) }
        let snapshot = SettingsSnapshot(policy: PolicySnapshot(), learningEnabled: true, allowedApplications: [])
        preferences.set("one\ntwo", forKey: PrivateInput.applicationsKey); preferences.set(false, forKey: PrivateInput.dictionaryKey); preferences.set(true, forKey: PrivateInput.enabledKey)
        let backup = try Backup(try Backup.encode(snapshot, preferences: preferences, includingLearning: false))
        #expect(backup.settings.privateApplications == ["one", "two"] && backup.settings.privateUsesDictionary == false && backup.settings.privateUsesSnippets == nil)
        preferences.removePersistentDomain(forName: name); preferences.set("three", forKey: PrivateInput.applicationsKey)
        backup.settings.apply(to: preferences, replacing: false); #expect(PrivateInput(preferences: preferences) == PrivateInput(applications: ["one", "two", "three"], usesDictionary: false))
        backup.settings.apply(to: preferences, replacing: true); #expect(PrivateInput(preferences: preferences).applications == ["one", "two"])
    }
}
