import Foundation
import Testing
@testable import Domain
import Application
@testable import Infrastructure
@testable import SettingsFeature
@testable import Session

/// 「目印」 stands for a secret. It is followed through everything that is kept, as
/// one test for all of it: a new feature that keeps something is found here even if
/// nobody thought of a test of its own. See docs/security.md.
private let mark = "目印XQZ", reading = "めじるし", keys = "mejirushi"
/// The same for a word of the field, and keys that complete it (docs/field-words.md).
private let fieldMark = "zqxMarkSecretValue", fieldKeys = "zqms"
/// What was reported as failing, which is what reaches the log.
private final class Reports: @unchecked Sendable {
    private let lock = NSLock(); private var items: [String] = []
    func add(_ item: String) { lock.withLock { items.append(item) } }
    var all: [String] { lock.withLock { items } }
}
/// The marks that came with each kind of request.
private actor Marks {
    private(set) var candidates: [RequestPrivacy] = [], readings: [RequestPrivacy] = [], comparisons: [RequestPrivacy] = []
    func candidates(_ mark: RequestPrivacy) { candidates.append(mark) }
    func readings(_ mark: RequestPrivacy) { readings.append(mark) }
    func comparisons(_ mark: RequestPrivacy) { comparisons.append(mark) }
}
private struct Engine: ConversionEngine {
    let marks = Marks()
    func readings(of text: String, limit: Int, privacy: RequestPrivacy) async -> [String] { await marks.readings(privacy); return [reading] }
    func compare(_ readings: [String], privacy: RequestPrivacy) async -> [ReadingCost] { await marks.comparisons(privacy); return [] }
    func candidates(reading asked: String, limit: Int, privacy: RequestPrivacy) async throws -> [Candidate] {
        await marks.candidates(privacy)
        return try (asked == reading ? [mark, "別の" + mark] : [asked]).enumerated().map { Candidate(key: try CandidateKey(reading: asked, surface: $1), span: TextSpan(count: asked.count), engineRank: $0) }
    }
}
@MainActor private final class Copied: ClipboardSource {
    var changeCount = 0, readsFreely = true, text = ""
    func content() async -> ClipboardContent { .text(text) }
}
enum Shelter: CaseIterable, Sendable { case none, protected, privately, privateApplication }

@MainActor private final class Desk {
    let store: SQLiteStore, directory: URL, preferences: UserDefaults, name = "security-\(UUID().uuidString)"
    let client = TestClient(), presenter = TestPresenter(), copied = Copied(), engine = Engine(), snippet = Snippet(name: "普通", command: "sig", text: "普通の文")
    let reports = Reports()
    private(set) var clipboard: ClipboardModel!, session: InputSession!
    init(_ store: SQLiteStore, _ directory: URL, _ shelter: Shelter, fieldWords: Bool = false, codePlaces: Bool = false) {
        self.store = store; self.directory = directory; preferences = UserDefaults(suiteName: name)!
        client.applicationIdentifier = "bank"; client.secureInput = shelter == .protected
        preferences.set(shelter == .privately, forKey: PrivateInput.enabledKey)
        if shelter == .privateApplication { preferences.set("bank", forKey: PrivateInput.applicationsKey) }
        clipboard = ClipboardModel(source: copied, preferences: preferences, isPrivate: { [unowned self] in client.secureInput || PrivateInput(preferences: preferences).applies(to: client.applicationIdentifier) })
        clipboard.setCollects(true)
        session = InputSession(composer: RomanComposer(), engine: engine, store: store, presenter: presenter, liveConversion: { .always }, liveDelay: .milliseconds(1), correctsMistakes: { true },
                               snippets: { [snippet] in SnippetLibrary(keeping: [snippet]) }, privacy: { [unowned self] in PrivateInput(preferences: preferences) }, clipboard: clipboard,
                               snippetUses: SnippetUsePreference(preferences: preferences), fieldWords: { fieldWords }, codePlaces: { codePlaces }, report: { [reports] stage, error in reports.add("\(stage) \(error)") })
        session.activate(client)
    }
    func press(_ code: UInt16, text: String? = nil, _ modifiers: KeyModifiers = []) async { _ = session.handle(InputKey(code, text: text, modifiers: modifiers), client: client); await session.waitForIdle() }
    func type(_ text: String) async { for key in text { await press(0, text: String(key)) } }
    /// Everything that a user may do with a word.
    func work() async {
        await type(keys); await press(49); await press(36)
        await type(keys); await press(36)
        await type(keys); await press(49); await press(125); await press(36); await press(51, .control); await press(36)
        for rule in [InputKey(35, modifiers: [.control, .option]), InputKey(CandidateShortcuts.defaults.block.code, modifiers: CandidateShortcuts.defaults.block.modifiers)] {
            await type(keys); await press(49); await press(rule.code, rule.modifiers); await press(53); await press(53); await press(53)
        }
        await type(";sig"); await press(49); await press(36)
        copied.text = mark; copied.changeCount += 1; await clipboard.look()
        await type(keys); session.deactivate(); session.activate(client)
    }
    /// The files as they are on the disk, the preferences, a backup and the clipboard history.
    func kept() async throws -> [String] {
        var found: [String] = []
        for file in try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil) {
            let data = try Data(contentsOf: file)
            if data.range(of: Data(mark.utf8)) != nil || data.range(of: Data(reading.utf8)) != nil { found.append("file " + file.pathExtension) }
        }
        let settings = await store.settingsSnapshot(), backup = try Backup.encode(settings, preferences: preferences, includingLearning: true)
        if [mark, reading].contains(where: String(decoding: backup, as: UTF8.self).contains) { found.append("backup") }
        if [mark, reading].contains(where: "\(preferences.persistentDomain(forName: name) ?? [:])".contains) { found.append("preferences") }
        if preferences.object(forKey: SnippetUses.preferenceKey) != nil { found.append("snippet uses") }
        if !clipboard.history.items.isEmpty { found.append("clipboard history") }
        if settings.policy.contexts.count > 0 { found.append("contexts") }
        return found
    }
    /// Where a text is found among the files, a backup and the preferences.
    func holding(_ text: String) async throws -> [String] {
        var found: [String] = []
        for file in try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil) where try Data(contentsOf: file).range(of: Data(text.utf8)) != nil { found.append("file " + file.pathExtension) }
        let settings = await store.settingsSnapshot(), backup = try Backup.encode(settings, preferences: preferences, includingLearning: true)
        if String(decoding: backup, as: UTF8.self).contains(text) { found.append("backup") }
        if "\(preferences.persistentDomain(forName: name) ?? [:])".contains(text) { found.append("preferences") }
        if reports.all.contains(where: { $0.contains(text) }) { found.append("reports") }
        return found
    }
    func close() { clipboard.setCollects(false); preferences.removePersistentDomain(forName: name) }
}

@Suite("秘密が残らないこと", .timeLimit(.minutes(1))) @MainActor struct SecurityTests {
    @Test(arguments: Shelter.allCases) func aSecretIsKeptNowhere(shelter: Shelter) async throws {
        try await withTestStore { store, url in
            let desk = Desk(store, url.deletingLastPathComponent(), shelter); defer { desk.close() }
            await desk.work(); let found = try await desk.kept()
            // Without shelter it has to be found, or looking for it would prove nothing.
            if shelter == .none { for place in ["backup", "snippet uses", "clipboard history"] { #expect(found.contains(place)) }; #expect(found.contains { $0.hasPrefix("file") }) }
            else { #expect(found.isEmpty, "\(found)") }
            #expect(desk.client.inserted.contains { $0.contains(mark) })
        }
    }
    /// A word of the field is offered from memory only: it is kept nowhere, not even
    /// in the open, and in a protected or private field it is not even read.
    @Test(arguments: Shelter.allCases) func fieldWordsAreKeptNowhere(shelter: Shelter) async throws {
        try await withTestStore { store, url in
            let desk = Desk(store, url.deletingLastPathComponent(), shelter, fieldWords: true); defer { desk.close() }
            desk.client.surrounding = SurroundingText(before: "call \(fieldMark)(x); ", after: " \(fieldMark)Other()")
            await desk.type(fieldKeys); await desk.press(48); await desk.press(36)
            await desk.work()
            await desk.type(fieldKeys); await desk.press(48); await desk.press(125); desk.session.deactivate(); desk.session.activate(desk.client)
            let found = try await desk.holding(fieldMark)
            #expect(found.isEmpty, "\(found)")
            if shelter == .none { #expect(desk.client.inserted.first == fieldMark + "Other" && desk.client.surroundingAsks == 2) }
            else { #expect(desk.client.surroundingAsks == 0 && !desk.client.inserted.contains { $0.contains(fieldMark) }) }
            // Looking for it would prove nothing if it could not be found there.
            if shelter == .none { #expect(try await desk.holding(mark).contains("backup")) }
        }
    }
    /// The text before the caret is read to tell where code stands, and kept nowhere;
    /// in a protected or private field it is not even read (docs/code-places.md).
    @Test(arguments: Shelter.allCases) func codePlacesAreKeptNowhere(shelter: Shelter) async throws {
        try await withTestStore { store, url in
            let desk = Desk(store, url.deletingLastPathComponent(), shelter, codePlaces: true); defer { desk.close() }
            desk.client.surrounding = SurroundingText(before: "```ts\nconst \(fieldMark) = ", after: "")
            let letThrough = !desk.session.handle(InputKey(18, text: "1"), client: desk.client)
            await desk.session.waitForIdle(); await desk.press(53)
            desk.client.surrounding = SurroundingText(before: "本文 \(fieldMark) ", after: "")
            await desk.work()
            let found = try await desk.holding(fieldMark)
            #expect(found.isEmpty, "\(found)")
            if shelter == .none { #expect(letThrough && desk.client.surroundingAsks > 1) }
            else { #expect(!letThrough && desk.client.surroundingAsks == 0) }
            // Looking for it would prove nothing if it could not be found there.
            if shelter == .none { #expect(try await desk.holding(mark).contains("backup")) }
        }
    }
    /// The engine keeps nothing of a request with a mark, so every one has to have it.
    @Test(arguments: Shelter.allCases) func theEngineIsToldWhereItWasTyped(shelter: Shelter) async throws {
        let mark = RequestPrivacy(isProtected: shelter == .protected, isPrivate: shelter == .privately || shelter == .privateApplication)
        try await withTestStore { store, url in
            let desk = Desk(store, url.deletingLastPathComponent(), shelter); defer { desk.close() }
            await desk.work()
            let marks = desk.engine.marks, found = await marks.candidates, compared = await marks.comparisons
            #expect(!found.isEmpty && found.allSatisfy { $0 == mark })
            // In a protected field nothing is compared, and no text is read.
            #expect(compared.isEmpty == (shelter == .protected) && compared.allSatisfy { $0 == mark })
            let document = DocumentClient(); document.applicationIdentifier = "bank"; document.secureInput = shelter == .protected
            document.selection = NSRange(location: 0, length: 2); desk.session.activate(document)
            _ = desk.session.handle(InputKey(15, modifiers: [.control, .shift]), client: document); await desk.session.waitForIdle()
            #expect(await marks.readings == (shelter == .protected ? [] : [mark]))
        }
    }
    @Test func onlyMarkedRequestsSaySo() throws {
        for request in [try WorkerRequest.candidates(reading: "あ", limit: 9), try .readings(of: "亜", limit: 9), try .compare(["あ", "い"])] {
            func fields(_ request: WorkerRequest) throws -> NSDictionary { try #require(try JSONSerialization.jsonObject(with: JSONEncoder().encode(request)) as? NSDictionary) }
            let plain = try fields(request); #expect(plain["protected"] == nil && plain["private"] == nil)
            #expect(try fields(request.marked(.ordinary)) == plain)
            for (isProtected, isPrivate) in [(true, false), (false, true), (true, true)] {
                let expected = NSMutableDictionary(dictionary: plain)
                if isProtected { expected["protected"] = true }; if isPrivate { expected["private"] = true }
                #expect(try fields(request.marked(RequestPrivacy(isProtected: isProtected, isPrivate: isPrivate))) == expected)
            }
        }
    }
    @Test func nothingIsRememberedForLaterInTheOpen() async throws {
        for shelter in [Shelter.protected, .privately] {
            try await withTestStore { store, url in
                let desk = Desk(store, url.deletingLastPathComponent(), shelter); defer { desk.close() }
                await desk.work(); desk.session.deactivate(); desk.client.secureInput = false; desk.preferences.set(false, forKey: PrivateInput.enabledKey)
                desk.client.inserted = []; desk.client.marked = []; desk.session.activate(desk.client)
                // The keys that bring back what was there before.
                await desk.press(51, .control); #expect(desk.client.inserted.isEmpty && desk.client.marked.allSatisfy { $0.text.isEmpty })
                await desk.type(";cp"); #expect(desk.presenter.candidates.count <= 1); await desk.press(53); await desk.press(53)
                #expect(await store.snapshot().contexts.count == 0)
            }
        }
    }
    @Test func sessionsDoNotSeeEachOther() async throws {
        try await withTestStore { store, url in
            let hidden = Desk(store, url.deletingLastPathComponent(), .privately), open = Desk(store, url.deletingLastPathComponent(), .none); defer { hidden.close(); open.close() }
            await hidden.type(keys); await open.type("ka"); await hidden.press(49); await open.press(49); await hidden.press(36); await open.press(36)
            #expect(hidden.client.inserted == [mark] && open.client.inserted == ["か"])
            #expect(!open.presenter.candidates.contains { $0.key.surface.contains(mark) } && !open.client.marked.contains { $0.text.contains(mark) })
            #expect(await !store.snapshot().statistics.keys.contains { $0.reading == reading })
        }
    }

    @Test func anEngineCannotPutControlCharactersIn() throws {
        let request = try WorkerRequest.candidates(reading: "あ", limit: 10)
        func decode(_ surfaces: [String], costs: [Double]? = nil) throws -> WorkerResponse {
            try WorkerResponse.decoded(try JSONSerialization.data(withJSONObject: ["surfaces": surfaces, "costs": costs as Any? ?? NSNull()]), for: request)
        }
        let found = try decode(["亜", "\u{1B}[2J", "行\n行", "a\u{7F}", String(repeating: "あ", count: 2_001), "👨‍👩‍👧"]).candidates(reading: "あ")
        #expect(found.map(\.key.surface) == ["亜", "👨‍👩‍👧"] && found.map(\.engineRank) == [0, 5])
        #expect(throws: EngineError.invalidResponse) { try decode(["亜", "\r"], costs: [1, 2]).comparison(of: ["あ", "い"]) }
        for broken in ["", "[]", "{}", "null", #"{"surfaces":[1]}"#, #"{"surfaces":[""]}"#, #"{"surfaces":"あ"}"#] { #expect(throws: EngineError.invalidResponse) { try WorkerResponse.decoded(Data(broken.utf8), for: request) } }
    }
    /// It opens or is refused, but never crashes, and a refusal leaves the file alone.
    @Test func aDamagedDatabaseIsSurvived() async throws {
        try await withTestStore { store, url in
            for index in 0..<40 { try await store.recordConfirmation(CandidateKey(reading: "よみ\(index)", surface: "語\(index)"), application: "a", secure: false) }
            await store.close(); let whole = try Data(contentsOf: url), key = try CandidateKey(reading: "あ", surface: "亜")
            var random = SystemRandomNumberGenerator(), opened = 0, refused = 0
            for round in 0..<60 {
                var data = whole
                switch round % 3 {
                case 0: data = data.prefix(Int.random(in: 1..<whole.count, using: &random))
                case 1: for _ in 0..<20 { data[Int.random(in: 0..<data.count, using: &random)] = UInt8.random(in: 0...255, using: &random) }
                default: let start = Int.random(in: 0..<(data.count - 512), using: &random); data.replaceSubrange(start..<(start + 512), with: Data(count: 512))
                }
                let copy = url.deletingLastPathComponent().appendingPathComponent("damaged-\(round)/test.sqlite3")
                try FileManager.default.createDirectory(at: copy.deletingLastPathComponent(), withIntermediateDirectories: true); try data.write(to: copy)
                if let damaged = try? SQLiteStore(url: copy) { opened += 1; try? await damaged.recordConfirmation(key, application: "a", secure: false); _ = await damaged.snapshot(); await damaged.close() }
                else { refused += 1; #expect(FileManager.default.fileExists(atPath: copy.path)) }
            }
            #expect(opened + refused == 60 && refused > 0)
        }
    }
    @Test func absurdNumbersInTheDatabaseDoNoHarm() async throws {
        try await withTestStore { store, url in
            let key = try CandidateKey(reading: "あ", surface: "亜"); try await store.recordConfirmation(key, application: "a", secure: false); await store.close()
            let tool = Process(); tool.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3"); tool.arguments = [url.path, "UPDATE candidate_statistics SET positive_count=9223372036854775807"]
            try tool.run(); tool.waitUntilExit(); try #require(tool.terminationStatus == 0)
            let again = try SQLiteStore(url: url); #expect(await again.snapshot().statistics[key]?.positiveCount == 1_000_000)
            try? await again.recordConfirmation(key, application: "a", secure: false); _ = await again.snapshot(); await again.close()
        }
    }
}
