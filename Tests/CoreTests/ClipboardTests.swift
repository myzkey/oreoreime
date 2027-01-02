import Foundation
import Testing
@testable import Domain
import Application
import Infrastructure
@testable import SettingsFeature
@testable import Session

@MainActor private final class Source: ClipboardSource {
    var changeCount = 0, readsFreely = true, reads = 0
    var now: ClipboardContent = .empty
    var gate: CheckedContinuation<Void, Never>?, holds = false
    func copy(_ content: ClipboardContent) { now = content; changeCount += 1 }
    func content() async -> ClipboardContent {
        reads += 1
        if holds { await withCheckedContinuation { gate = $0 } }
        return now
    }
}
private let quote = Snippet(name: "レビュー", command: "review", text: "確認：\n{{clipboard}}\n以上")
private let pick = Snippet(name: "選ぶ", command: "pick", text: "[{{clipboard:select}}]")
private let plain = Snippet(name: "署名", command: "sig", text: "よろしく")

@MainActor private final class Fixture {
    let client = TestClient(), presenter = TestPresenter(), store = SessionStore(), source = Source(), preferences: UserDefaults, name = "clipboard-\(UUID().uuidString)"
    var time = Date(), privacy = PrivateInput(), elsewhere = false
    private(set) var model: ClipboardModel!, session: InputSession!
    init(_ snippets: [Snippet] = [quote, pick, plain], suggestions: Bool = true, collects: Bool = false) {
        preferences = UserDefaults(suiteName: name)!
        model = ClipboardModel(source: source, preferences: preferences, now: { [unowned self] in time }, isPrivate: { [unowned self] in elsewhere })
        if collects { model.setCollects(true) }
        let library = SnippetLibrary(keeping: snippets)
        session = InputSession(composer: RomanComposer(), engine: ScriptedEngine(), store: store, presenter: presenter, automaticSuggestionsEnabled: { suggestions },
                               liveDelay: .milliseconds(1), snippets: { library }, privacy: { [unowned self] in privacy }, clipboard: model)
        session.activate(client)
    }
    func close() { model.setCollects(false); preferences.removePersistentDomain(forName: name) }
    func copy(_ text: String) async { source.copy(.text(text)); await model.look(); time += 60 }
    @discardableResult func press(_ code: UInt16, text: String? = nil, _ modifiers: KeyModifiers = [], waits: Bool = true) async -> Bool {
        let handled = session.handle(InputKey(code, text: text, modifiers: modifiers), client: client); if waits { await session.waitForIdle() }; return handled
    }
    func type(_ keys: String) async { for key in keys { await press(0, text: String(key)) } }
    var names: [String] { presenter.candidates.map(\.key.surface) }
    var texts: [String] { model.history.items.map(\.text) }
}

@Suite("コピーした内容", .timeLimit(.minutes(1))) @MainActor struct ClipboardTests {
    @Test func theCurrentCopyGoesInAsItIs() async {
        let h = Fixture([]); defer { h.close() }
        h.source.copy(.text("let a = 1\n\tlet b = 2\n")); await h.type(";c"); #expect(h.source.reads == 0 && !h.presenter.visible)
        await h.type("p"); #expect(h.names == ["let a = 1 let b = 2"] && h.presenter.candidates[0].detail == "今のコピー" && h.source.reads == 1)
        await h.press(49); await h.press(36); #expect(h.client.inserted == ["let a = 1\n\tlet b = 2\n"] && h.session.reading.isEmpty)
        #expect(h.texts.isEmpty); #expect(await h.store.confirmations.isEmpty)
    }
    @Test func nothingIsReadUnlessItIsAskedFor() async {
        let h = Fixture(suggestions: false); defer { h.close() }
        h.source.copy(.text("秘密")); await h.model.look(); await h.type(";sig"); await h.press(49); await h.press(36); await h.type("ka"); await h.press(36)
        await h.type(";cp"); #expect(h.source.reads == 0 && !h.presenter.visible); await h.press(36); #expect(h.client.inserted.last == ";cp" && h.source.reads == 0)
        await h.type(";cp"); await h.press(49); #expect(h.source.reads == 1 && h.names == ["秘密"] && h.session.isSelectingCandidates); await h.press(36); #expect(h.client.inserted.last == "秘密")
    }
    @Test func whatCannotBeOfferedIsExplained() async {
        for content in [ClipboardContent.empty, .secret, .tooLong, .denied] {
            let h = Fixture(); defer { h.close() }; h.source.copy(content); await h.type(";cp"); #expect(h.names.isEmpty && h.presenter.message == content.explanation && !content.explanation.isEmpty)
            await h.press(49); await h.press(36); #expect(h.client.inserted == [";cp"])
            await h.type(";review"); await h.press(49); await h.press(36); #expect(h.presenter.message == content.explanation && h.client.inserted.count == 1)
        }
    }
    @Test func aSnippetShowsTheCopyBeforeItGoesIn() async {
        let h = Fixture(); defer { h.close() }
        h.source.copy(.text("{{clipboard}} $&")); await h.type(";review"); #expect(h.source.reads == 0); await h.press(49); await h.press(36)
        #expect(h.client.inserted.isEmpty && h.names == ["{{clipboard}} $&"] && h.presenter.message?.contains("レビュー") == true)
        // Escape goes back to the list, and marks inside a copy are only text.
        await h.press(53); #expect(h.names == ["レビュー"]); await h.press(49); await h.press(36); await h.press(36); #expect(h.client.inserted == ["確認：\n{{clipboard}} $&\n以上"])
    }
    @Test func anOlderCopyIsNeverUsedInItsPlace() async {
        let h = Fixture(collects: true); defer { h.close() }; await h.copy("古い"); h.source.copy(.secret); await h.model.look()
        await h.type(";review"); await h.press(49); await h.press(36); #expect(h.names.isEmpty && h.presenter.message == ClipboardContent.secret.explanation)
        await h.press(53); await h.press(53); await h.press(53); h.session.deactivate(); h.session.activate(h.client); h.client.inserted = []
        await h.type(";pick"); await h.press(49); await h.press(36); #expect(h.names == ["古い"]); await h.press(36); #expect(h.client.inserted == ["[古い]"])
    }
    @Test func historyIsSearchedAndChosen() async {
        let h = Fixture(collects: true); defer { h.close() }
        for text in ["https://example.com", "さくらの資料", "Hello World"] { await h.copy(text) }
        await h.type(";cp"); #expect(h.names == ["Hello World", "さくらの資料", "https://example.com"])
        await h.type("sakura"); #expect(h.names == ["さくらの資料"]); for _ in 0..<6 { await h.press(51) }
        await h.type("hello"); #expect(h.names == ["Hello World"]); await h.type("zz"); #expect(h.names.isEmpty && h.presenter.message == "一致するコピーがありません")
        for _ in 0..<7 { await h.press(51) }; await h.press(49); await h.press(20, text: "3"); #expect(h.client.inserted == ["https://example.com"])
    }
    @Test func protectedAndPrivateInputNeverReadsIt() async {
        for secure in [true, false] {
            let h = Fixture(); defer { h.close() }; h.source.copy(.text("秘密")); if secure { h.client.secureInput = true } else { h.privacy.enabled = true }
            await h.type(";cp"); await h.press(49); #expect(h.source.reads == 0 && !h.names.contains("秘密"))
            let late = Fixture(); defer { late.close() }; late.source.copy(.text("秘密")); await late.type(";cp"); await late.press(49)
            if secure { late.client.secureInput = true } else { late.privacy.enabled = true }
            await late.press(36); #expect(!late.client.inserted.contains("秘密"))
        }
        let h = Fixture(); defer { h.close() }; h.source.copy(.text("秘密")); h.privacy.enabled = true; await h.type(";review"); await h.press(49); await h.press(36)
        #expect(h.source.reads == 0 && h.client.inserted.isEmpty && h.presenter.message == "今はコピーした内容を使えません")
    }
    @Test func aLateAnswerIsDroppedAndEarlyReturnPutsNothingIn() async {
        let h = Fixture(); defer { h.close() }; h.source.copy(.text("遅い")); h.source.holds = true
        for key in [";", "c", "p"] { await h.press(0, text: key, waits: false) }; while h.source.gate == nil { await Task.yield() }
        await h.press(49, waits: false); #expect(await h.press(36, waits: false)); #expect(h.client.inserted.isEmpty)
        h.source.gate?.resume(); await h.session.waitForIdle(); #expect(h.names == ["遅い"] && h.session.isSelectingCandidates && h.client.inserted.isEmpty); await h.press(36); #expect(h.client.inserted == ["遅い"])
        h.source.gate = nil; for key in [";", "c", "p"] { await h.press(0, text: key, waits: false) }; while h.source.gate == nil { await Task.yield() }
        h.session.deactivate(); let count = h.presenter.shows; h.source.gate?.resume(); await h.session.waitForIdle(); #expect(h.presenter.shows == count && !h.presenter.visible)
    }
    @Test func previewsCanBeHidden() async {
        let h = Fixture(); defer { h.close() }; h.preferences.set(true, forKey: ClipboardHistory.hidesPreviewKey); h.source.copy(.text("見せない")); await h.type(";cp")
        #expect(h.names == ["コピーした内容（4文字）"]); await h.press(49); await h.press(36); #expect(h.client.inserted == ["見せない"])
    }

    @Test func onlyWhatWasCopiedWhileItWasOnIsKept() async {
        let h = Fixture(); defer { h.close() }; await h.copy("前"); #expect(h.texts.isEmpty); h.model.setCollects(true); await h.model.look(); #expect(h.texts.isEmpty)
        await h.copy("一"); await h.copy("二"); await h.copy("一"); #expect(h.texts == ["一", "二"])
        h.elsewhere = true; await h.copy("内緒"); h.elsewhere = false; await h.model.look(); #expect(h.texts == ["一", "二"])
        h.source.readsFreely = false; let reads = h.source.reads; await h.copy("許可なし"); #expect(h.source.reads == reads); h.source.readsFreely = true; await h.model.look(); #expect(h.texts == ["一", "二"])
        h.source.copy(.secret); await h.model.look(); #expect(h.texts == ["一", "二"])
        h.time += ClipboardHistory.lifetime; await h.model.look(); #expect(h.texts.isEmpty)
        await h.copy("三"); h.model.setCollects(false); #expect(h.texts.isEmpty && !h.preferences.bool(forKey: ClipboardHistory.collectsKey))
    }
    @Test func theHistoryStaysWithinItsLimits() {
        var history = ClipboardHistory(); let now = Date()
        for index in 0..<150 { history.add("\(index)", at: now) }; #expect(history.items.count == 100 && history.items[0].text == "149")
        history.add(" \n ", at: now); history.add(String(repeating: "a", count: ClipboardHistory.maximumText + 1), at: now); #expect(history.items[0].text == "149")
        for index in 0..<30 { history.add("\(index)" + String(repeating: "字", count: 90_000), at: now) }
        #expect(history.items.map(\.text.unicodeScalars.count).reduce(0, +) <= ClipboardHistory.maximumTotal && history.items[0].text.hasPrefix("29"))
        history.prune(at: now.addingTimeInterval(-10)); #expect(history.items.isEmpty)
    }
    @Test func theSettingsSearchTheSameWayAsTyping() async {
        #expect(ClipboardHistory.matches("Hello World", query: "HELLO") && ClipboardHistory.matches("Hello World", query: "") && !ClipboardHistory.matches("Hello World", query: "bye"))
        #expect(ClipboardHistory.matches("さくらの資料", query: "sakura", kana: "さくら") && !ClipboardHistory.matches("さくらの資料", query: "sakura") && !ClipboardHistory.matches("さくらの資料", query: "sakura", kana: ""))
        let h = Fixture(collects: true); defer { h.close() }
        for text in ["https://example.com", "さくらの資料", "Hello World", "hello again"] { await h.copy(text) }
        #expect(h.model.shownItems.map(\.text) == ["hello again", "Hello World", "さくらの資料", "https://example.com"] && !h.model.isSearching)
        h.model.search = "  HELLO "; #expect(h.model.isSearching && h.model.shownItems.map(\.text) == ["hello again", "Hello World"])
        h.model.search = "さくら"; #expect(h.model.shownItems.map(\.text) == ["さくらの資料"])
        // The hidden previews are still looked through.
        h.preferences.set(true, forKey: ClipboardHistory.hidesPreviewKey); #expect(h.model.hidesPreview && h.model.shownItems.count == 1)
        h.model.search = "zz"; #expect(h.model.shownItems.isEmpty)
        h.model.search = "hello"; h.model.remove(h.model.shownItems[0].id); #expect(h.model.history.items.map(\.text) == ["Hello World", "さくらの資料", "https://example.com"])
        // Everything goes, not only what is found, and the search with it.
        h.model.clear(); #expect(h.model.history.items.isEmpty && h.model.search.isEmpty)
        await h.copy("もう一度"); h.model.search = "もう"; h.model.setCollects(false); #expect(h.model.search.isEmpty && h.model.history.items.isEmpty)
    }
}
