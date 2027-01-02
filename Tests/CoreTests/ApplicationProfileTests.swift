import Foundation
import Testing
@testable import Domain
import Application
import Infrastructure
@testable import SettingsFeature
@testable import Session

private struct Engine: ConversionEngine {
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) throws -> [Candidate] { [Candidate(key: try CandidateKey(reading: reading, surface: reading == "そしき" ? "組織" : reading), span: TextSpan(count: reading.count), engineRank: 0)] }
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
private struct Laughs: ConversionEngine {
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) throws -> [Candidate] {
        try (reading == "わらう" ? ["笑う", "嗤う"] : [reading]).enumerated().map { try testCandidate($1, reading: reading, rank: $0, count: reading.count) }
    }
}
private struct Spellings: LoanwordLookup { func spellings(reading: String) -> [String] { reading == "わらう" ? ["smile"] : [] } }
/// Two applications, each with a client of its own as IMK gives them.
@MainActor private final class Switching {
    var profiles = ApplicationProfiles(), suggests = false
    let presenter = TestPresenter(), mail = TestClient(), code = TestClient(), other = TestClient()
    private(set) var session: InputSession!
    init(_ engine: any ConversionEngine, store: any SessionPolicyStore) {
        mail.applicationIdentifier = "mail"; code.applicationIdentifier = "code"; other.applicationIdentifier = "other"
        session = InputSession(composer: RomanComposer(), engine: engine, store: store, presenter: presenter, automaticSuggestionsEnabled: { [unowned self] in suggests },
                               liveDelay: .milliseconds(1), loanwords: Spellings(), profiles: { [unowned self] in profiles })
        session.activate(mail)
    }
    func type(_ keys: String, in client: TestClient) async { for key in keys { _ = session.handle(InputKey(0, text: String(key)), client: client); await session.waitForIdle() } }
    func press(_ code: UInt16, in client: TestClient) async { _ = session.handle(InputKey(code), client: client); await session.waitForIdle() }
    /// The candidates of 「わらう」 there, given up again afterwards.
    func converted(in client: TestClient) async -> [String] {
        await type("warau", in: client); await press(49, in: client); let names = presenter.candidates.map(\.key.surface)
        await press(53, in: client); await press(53, in: client); return names
    }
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
        var unknownPlaces = ApplicationProfile(application: "c"); unknownPlaces.places = "python"
        let places = ApplicationProfiles(keeping: [unknownPlaces, ApplicationProfile(application: "d", codePlaces: .source)])
        #expect(places.profiles.map(\.application) == ["d"] && ApplicationProfiles.decode(places.encoded())["d"]?.codePlaces == .source)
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
    @Test func eachApplicationChoosesItsDictionaryAndExtras() async throws {
        try await withTestStore { store, _ in
            try await store.saveEntry(DictionaryEntry(key: CandidateKey(reading: "わらう", surface: "ワラウ堂")))
            let h = Switching(Laughs(), store: store)
            h.profiles = ApplicationProfiles(keeping: [ApplicationProfile(application: "code", dictionary: false, kaomoji: false, english: false), ApplicationProfile(application: "chat", english: false)])
            let mail = await h.converted(in: h.mail)
            #expect(mail.first == "笑う" && ["ワラウ堂", "smile", "(^_^)"].allSatisfy(mail.contains))
            let code = await h.converted(in: h.code)
            #expect(code.first == "笑う" && code.contains("嗤う") && !["ワラウ堂", "smile", "(^_^)"].contains(where: code.contains))
            // An application that is not registered has everything again.
            let other = await h.converted(in: h.other); #expect(other == mail)
            #expect(ApplicationProfile(application: "x").conversion == .all && ApplicationProfile(application: "x", candidateOrder: .learned).conversion == .all)
        }
    }
    @Test func theOrderOfAnApplicationNeverBringsBackWhatLearningLeavesOut() async throws {
        try await withTestStore { store, _ in
            let other = try CandidateKey(reading: "わらう", surface: "嗤う")
            for _ in 0..<3 { try await store.recordConfirmation(other, application: "mail", secure: false) }
            let h = Switching(Laughs(), store: store)
            h.profiles = ApplicationProfiles(keeping: [ApplicationProfile(application: "code", candidateOrder: .standard), ApplicationProfile(application: "other", candidateOrder: .learned)])
            #expect(await h.converted(in: h.mail).first == "嗤う")
            #expect(await h.converted(in: h.code).first == "笑う")
            #expect(await h.converted(in: h.other).first == "嗤う")
            // Learned order in the profile cannot use what the learning settings do not let be used.
            try await store.setLearning(enabled: true, applications: [], everywhere: true, useSaved: false)
            #expect(await h.converted(in: h.other).first == "笑う")
            // What is confirmed with the dictionary's order is still learned, as the learning settings say.
            try await store.setLearning(enabled: true, applications: [], everywhere: true, useSaved: true)
            await h.type("warau", in: h.code); await h.press(49, in: h.code); await h.press(36, in: h.code)
            #expect(h.code.inserted.last == "笑う")
            let learned = try await store.snapshot().statistics[try CandidateKey(reading: "わらう", surface: "笑う")]?.positiveCount
            #expect(learned == 1)
        }
    }
    @Test func nothingFoundForOneApplicationIsShownInAnother() async throws {
        let engine = BarrierEngine(), store = SessionStore(), h = Switching(engine, store: store)
        h.suggests = true; h.profiles = ApplicationProfiles(keeping: [ApplicationProfile(application: "code", dictionary: false)])
        for key in "so" { _ = h.session.handle(InputKey(0, text: String(key)), client: h.mail) }
        await engine.waitForCall(1)
        // The caret moves in another application before the answer comes.
        _ = h.session.handle(InputKey(123), client: h.code)
        #expect(h.mail.inserted == ["そ"] && h.code.inserted.isEmpty)
        await engine.finish(1, with: try sessionCandidates(10, reading: "そ")); await h.session.waitForIdle()
        #expect(!h.presenter.visible && h.code.marked.isEmpty && h.code.inserted.isEmpty && h.mail.inserted == ["そ"])
        // What is typed there next is its own.
        _ = h.session.handle(InputKey(0, text: "a"), client: h.code); await engine.waitForCall(2)
        await engine.finish(2, with: try sessionCandidates(10, reading: "あ", prefix: "亜")); await h.session.waitForIdle()
        #expect(h.presenter.visible && h.presenter.candidates.allSatisfy { $0.key.reading == "あ" } && h.code.marked.last?.text == "あ" && h.mail.inserted == ["そ"])
    }
}
