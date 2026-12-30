import Foundation
import Testing
@testable import Domain
import Application
import Infrastructure
@testable import SettingsFeature
@testable import Session

private struct Engine: ConversionEngine {
    func candidates(reading: String, limit: Int) throws -> [Candidate] { [Candidate(key: try CandidateKey(reading: reading, surface: reading == "そしき" ? "組織" : reading), span: TextSpan(count: reading.count), engineRank: 0)] }
}
@MainActor private final class Fixture {
    var profiles = ApplicationProfiles(), privacy = PrivateInput(), suggests = true, live = LiveConversionMode.off
    let client = TestClient(), presenter = TestPresenter(), preferences: UserDefaults, name = "profiles-\(UUID().uuidString)", library: SnippetLibrary
    private(set) var session: InputSession!
    init(_ store: SQLiteStore, _ snippets: [Snippet] = []) {
        preferences = UserDefaults(suiteName: name)!; library = SnippetLibrary(keeping: snippets)
        session = InputSession(composer: RomanComposer(), engine: Engine(), store: store, presenter: presenter, automaticSuggestionsEnabled: { [unowned self] in suggests },
                               liveConversion: { [unowned self] in live }, liveDelay: .milliseconds(1), snippets: { [unowned self] in library }, privacy: { [unowned self] in privacy },
                               profiles: { [unowned self] in profiles }, snippetUses: SnippetUsePreference(preferences: preferences))
        session.activate(client)
    }
    func close() { preferences.removePersistentDomain(forName: name) }
    func press(_ code: UInt16, text: String? = nil) async { _ = session.handle(InputKey(code, text: text), client: client); await session.waitForIdle() }
    func type(_ keys: String) async { for key in keys { await press(0, text: String(key)) } }
    func enter(_ application: String) { session.deactivate(); client.applicationIdentifier = application; session.activate(client) }
    var names: [String] { presenter.candidates.map(\.key.surface) }
    var uses: SnippetUses { SnippetUsePreference(preferences: preferences).current() }
    func use(_ command: String) async { await type(";" + command); await press(49); await press(36) }
}
private let first = Snippet(name: "一", command: "aa", text: "1"), second = Snippet(name: "二", command: "ab", text: "2"), third = Snippet(name: "三", command: "abc", text: "3")

@Suite("アプリごとの設定", .timeLimit(.minutes(1))) @MainActor struct ApplicationProfileTests {
    @Test func eachApplicationHasItsOwnAndOthersFollowAll() async throws {
        try await withTestStore { store, _ in
            let h = Fixture(store); defer { h.close() }
            h.profiles = ApplicationProfiles(keeping: [ApplicationProfile(application: "terminal", suggestions: false), ApplicationProfile(application: "chat", liveConversion: .always)])
            h.enter("terminal"); await h.type("soshiki"); #expect(!h.presenter.visible && h.client.marked.last?.text == "そしき")
            // Asked for, conversion works as everywhere.
            await h.press(49); #expect(h.names.first == "組織"); await h.press(36); #expect(h.client.inserted.last == "組織")
            h.enter("chat"); await h.type("soshiki"); #expect(h.presenter.visible && h.client.marked.last?.text == "組織")
            h.enter("other"); await h.type("soshiki"); #expect(h.presenter.visible && h.client.marked.last?.text == "そしき")
            h.suggests = false; h.profiles = ApplicationProfiles(keeping: [ApplicationProfile(application: "other", suggestions: true)])
            h.enter("other"); await h.type("soshiki"); #expect(h.presenter.visible); h.enter("unknown"); await h.type("soshiki"); #expect(!h.presenter.visible)
        }
    }
    @Test func theModeStartsAndReturns() {
        let profiles = ApplicationProfiles(keeping: [ApplicationProfile(application: "terminal", starts: .direct), ApplicationProfile(application: "code", starts: .direct), ApplicationProfile(application: "chat", starts: .hiragana), ApplicationProfile(application: "plain", suggestions: false)])
        var modes = StartingModes()
        #expect(modes.enter("mail", now: .hiragana, profiles: profiles) == nil); #expect(modes.enter("terminal", now: .hiragana, profiles: profiles) == .direct)
        // Another field, or an unknown one, leaves the user's own choice alone.
        #expect(modes.enter("terminal", now: .hiragana, profiles: profiles) == nil && modes.enter(nil, now: .hiragana, profiles: profiles) == nil)
        #expect(modes.enter("code", now: .direct, profiles: profiles) == nil); #expect(modes.enter("mail", now: .direct, profiles: profiles) == .hiragana)
        #expect(modes.enter("other", now: .direct, profiles: profiles) == nil); #expect(modes.enter("chat", now: .direct, profiles: profiles) == .hiragana)
        #expect(modes.enter("plain", now: .hiragana, profiles: profiles) == .direct); #expect(modes.enter("mail", now: .hiragana, profiles: ApplicationProfiles()) == nil)
    }
    @Test func whatIsStoredIsChecked() {
        var broken = ApplicationProfile(application: "a"); broken.live = "sometimes"
        let kept = ApplicationProfiles(keeping: [broken, ApplicationProfile(application: ""), ApplicationProfile(application: "b", corrections: false), ApplicationProfile(application: "b"), ApplicationProfile(application: "x\ny")])
        #expect(kept.profiles == [ApplicationProfile(application: "b", corrections: false)] && ApplicationProfiles.decode(kept.encoded()) == kept && ApplicationProfiles.decode("{").profiles.isEmpty && kept[nil] == nil)
        #expect(ApplicationProfiles(keeping: (0..<300).map { ApplicationProfile(application: "\($0)") }).profiles.count == ApplicationProfiles.maximumCount)
    }
    @Test func theUsualSnippetsComeFirst() async throws {
        try await withTestStore { store, _ in
            let h = Fixture(store, [first, second, third]); defer { h.close() }
            await h.type(";a"); #expect(h.names == ["一", "二", "三"]); await h.press(53); await h.press(53)
            await h.use("abc"); await h.use("abc"); await h.use("ab"); #expect(h.client.inserted == ["3", "3", "2"])
            await h.type(";"); #expect(h.names == ["三", "二", "一"]); await h.press(53); await h.press(53)
            // The command itself still comes before a longer one.
            await h.type(";ab"); #expect(h.names == ["二", "三"]); await h.press(53); await h.press(53)
            // In private nothing is counted, and the order tells nothing.
            let before = h.uses; h.privacy.enabled = true; await h.type(";"); #expect(h.names == ["一", "二", "三"]); await h.press(49); await h.press(36); #expect(h.uses == before); h.privacy.enabled = false
            try await store.setLearning(enabled: false, applications: [], everywhere: true, useSaved: true); await h.use("aa"); #expect(h.uses == before && h.client.inserted.last == "1")
        }
    }
    @Test func usesFadeAndLeaveWithTheirSnippet() {
        let library = SnippetLibrary(keeping: [first, second]); var uses = SnippetUses()
        for _ in 0..<150 { uses = uses.adding(first.id, in: library) }; for _ in 0..<99 { uses = uses.adding(second.id, in: library) }
        #expect(uses.ordered(library.snippets).map(\.name) == ["二", "一"]); #expect(uses.adding(third.id, in: library) == uses)
        #expect(uses.adding(second.id, in: library.removing(first.id)).ordered([first, second]).first == second)
    }
    @Test func aBackupKeepsProfilesButNotHowOftenSnippetsWereUsed() throws {
        let name = "profiles-\(UUID().uuidString)", preferences = try #require(UserDefaults(suiteName: name)); defer { preferences.removePersistentDomain(forName: name) }
        func stored() -> [ApplicationProfile] { ApplicationProfiles.decode(preferences.string(forKey: ApplicationProfiles.preferenceKey)).profiles }
        let a = ApplicationProfile(application: "a", liveConversion: .off, starts: .direct), b = ApplicationProfile(application: "b", suggestions: false)
        preferences.set(ApplicationProfiles(keeping: [a]).encoded(), forKey: ApplicationProfiles.preferenceKey); preferences.set(true, forKey: SnippetUses.ordersKey)
        SnippetUsePreference(preferences: preferences).record(first.id, in: SnippetLibrary(keeping: [first]))
        let data = try Backup.encode(SettingsSnapshot(policy: PolicySnapshot(), learningEnabled: true, allowedApplications: []), preferences: preferences, includingLearning: false), backup = try Backup(data)
        #expect(backup.settings.profiles == [a] && backup.settings.snippetsByUse == true && backup.invalidCount == 0 && !String(decoding: data, as: UTF8.self).contains(first.id.uuidString))
        preferences.set(ApplicationProfiles(keeping: [ApplicationProfile(application: "a"), b]).encoded(), forKey: ApplicationProfiles.preferenceKey)
        backup.settings.apply(to: preferences, replacing: false); #expect(stored() == [a, b]); backup.settings.apply(to: preferences, replacing: true); #expect(stored() == [a])
    }
}
