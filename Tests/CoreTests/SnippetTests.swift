import Foundation
import Testing
@testable import Domain
import Application
import Infrastructure
@testable import SettingsFeature
@testable import Session

private let review = Snippet(name: "レビュー依頼", command: "review", text: "以下のコードをレビューしてください。\n\n\t- 観点：安全性\n")
private let fix = Snippet(name: "修正のお願い", command: "fix", text: "直してください。")
private let sign = Snippet(name: "署名", text: "よろしくお願いします。")

@MainActor private final class Fixture {
    let client = TestClient(), presenter = TestPresenter(), store = SessionStore(), session: InputSession
    init(_ snippets: [Snippet] = [review, fix, sign], suggestions: Bool = true, table: RomanTable = .standard) {
        let library = SnippetLibrary(keeping: snippets), compiled = CompiledRomanTable(table)
        session = InputSession(composer: RomanComposer(table: { compiled }), engine: ScriptedEngine(), store: store, presenter: presenter,
                               automaticSuggestionsEnabled: { suggestions }, liveDelay: .milliseconds(1), snippets: { library })
        session.activate(client)
    }
    @discardableResult func press(_ code: UInt16, text: String? = nil, _ modifiers: KeyModifiers = []) async -> Bool {
        let handled = session.handle(InputKey(code, text: text, modifiers: modifiers), client: client); await session.waitForIdle(); return handled
    }
    func type(_ keys: String) async { for key in keys { await press(0, text: String(key)) } }
    var names: [String] { presenter.candidates.map(\.key.surface) }
    var marked: String? { client.marked.last?.text }
}

@Suite("定型文", .timeLimit(.minutes(1))) @MainActor struct SnippetTests {
    @Test func theMarkListsThemAndChoosingOnePutsAllOfItIn() async {
        let h = Fixture()
        await h.type(";"); #expect(h.marked == h.session.reading && [";", "；"].contains(h.marked) && h.names == ["レビュー依頼", "修正のお願い", "署名"] && h.presenter.suggestionMode)
        await h.type("rev"); #expect(h.marked == ";rev" && h.names == ["レビュー依頼"])
        await h.press(49); #expect(h.session.isSelectingCandidates && h.marked == ";rev" && h.client.inserted.isEmpty)
        #expect(await h.press(36)); #expect(h.client.inserted == [review.text] && h.session.reading.isEmpty && !h.presenter.visible)
        // Return was used up; the next one belongs to the application.
        #expect(await !h.press(36))
    }
    @Test func theListIsSearchedByNameSoundAndCommand() async {
        for (keys, found) in [(";sn", ["レビュー依頼", "修正のお願い", "署名"]), (";snfix", ["修正のお願い"]), (";snrebyu", ["レビュー依頼"]), (";snrebyu-i", []), (";snrebyu-", ["レビュー依頼"]), (";snnoo", ["修正のお願い"]), (";snzzz", [])] {
            let h = Fixture(); await h.type(keys); #expect(h.names == found, "\(keys)"); #expect(h.marked == keys)
            #expect((h.presenter.message != nil) == found.isEmpty)
            await h.press(49); #expect(h.session.isSelectingCandidates == !found.isEmpty)
        }
    }
    @Test func ordinaryTextStaysOrdinary() async {
        let mark = RomanInput(); var plain = mark; plain.insert(";ka")
        let h = Fixture(); await h.type(";ka"); #expect(h.marked == plain.text)
        await h.press(53); await h.press(53)
        // Return confirms what is seen, and the mark alone looks as always.
        var semicolon = RomanInput(); semicolon.insert(";")
        await h.type(";"); await h.press(36); #expect(h.client.inserted == [semicolon.text])
        await h.type(";rev"); await h.press(36); #expect(h.client.inserted.last == ";rev")
        // Escape turns it into what the keys ordinarily give.
        var word = RomanInput(); word.insert(";re")
        await h.type(";re"); await h.press(53); #expect(h.marked == word.text && !h.presenter.visible); await h.press(36); #expect(h.client.inserted.last == word.committedText)
        // In the middle of a sentence it is only a mark.
        await h.type("a;"); #expect(h.marked == "あ" + semicolon.text && h.presenter.candidates.allSatisfy { $0.snippet == nil })
        #expect(await h.store.confirmations.isEmpty)
    }
    @Test func nothingChangesWithoutSnippetsInDirectModeOrWithAnotherMeaning() async throws {
        let none = Fixture([]); await none.type(";sn"); #expect(none.presenter.candidates.allSatisfy { $0.snippet == nil })
        let direct = Fixture(); direct.session.selectInputMode(.direct); #expect(await !direct.press(41, text: ";")); #expect(!direct.presenter.visible)
        let other = Fixture(table: try RomanTable.standard.setting([";": "っ"])); await other.type(";"); #expect(other.marked == "っ" && other.presenter.candidates.allSatisfy { $0.snippet == nil })
    }
    @Test func deletingAndReturningToTheList() async {
        let h = Fixture(); await h.type(";rx"); #expect(h.presenter.candidates.allSatisfy { $0.snippet == nil } || !h.presenter.visible); h.session.deactivate(); h.session.activate(h.client)
        await h.type(";re"); await h.press(51); #expect(h.marked == ";r"); await h.press(51); #expect(h.names.count == 3)
        await h.press(51); #expect(h.marked == "" && h.session.reading.isEmpty && !h.presenter.visible); #expect(await !h.press(51))
        await h.type(";"); await h.press(125); await h.press(125); #expect(h.session.selected == 1)
        await h.press(53); #expect(!h.session.isSelectingCandidates && h.names.count == 3)
        await h.press(49); await h.press(19, text: "2"); #expect(h.client.inserted.last == fix.text)
        // More letters look further and never put anything in.
        let count = h.client.inserted.count
        await h.type(";"); await h.press(49); await h.type("f"); #expect(h.names == ["修正のお願い"] && h.client.inserted.count == count)
    }
    @Test func itWorksWithSuggestionsOffOnRequest() async {
        let h = Fixture(suggestions: false); await h.type(";fix"); #expect(!h.presenter.visible)
        await h.press(49); #expect(h.presenter.visible && h.names == ["修正のお願い"]); await h.press(36); #expect(h.client.inserted == [fix.text])
    }
    @Test func protectedFieldsNeverShowOrTakeThem() async {
        let h = Fixture(); h.client.secureInput = true
        await h.type(";sn"); await h.press(49); #expect(h.presenter.candidates.allSatisfy { $0.snippet == nil })
        let open = Fixture(); await open.type(";fix"); await open.press(49); open.client.secureInput = true
        await open.press(36); #expect(!open.client.inserted.contains(fix.text))
        let noticed = Fixture(); await noticed.type(";"); noticed.client.secureInput = true; noticed.session.protectionChanged(); #expect(!noticed.presenter.visible)
    }
    @Test func rulesAndLearningStayOutOfIt() async throws {
        let h = Fixture(); await h.type(";fix"); await h.press(49)
        #expect(await h.press(h.presenter.shortcuts.block.code, h.presenter.shortcuts.block.modifiers)); #expect(await h.press(35, [.control, .option]))
        h.presenter.onRule?(h.presenter.candidates[0].id, .pin); await h.session.waitForIdle()
        #expect(try await h.store.snapshot().rules.isEmpty); await h.press(36)
        #expect(h.client.inserted == [fix.text]); #expect(await h.store.confirmations.isEmpty)
    }
    @Test func leavingTheFieldNeverPutsASnippetIn() async {
        let h = Fixture(); await h.type(";fix"); await h.press(49); h.session.deactivate(); #expect(h.client.inserted == [";fix"])
        h.session.activate(h.client); await h.type(";"); await h.press(49); h.presenter.onChoose?(1); #expect(h.session.selected == 1 && h.client.inserted.count == 1)
    }

    @Test func whatCanBeRegisteredIsChecked() throws {
        var library = SnippetLibrary(); library = try library.saving(Snippet(name: " 依頼 ", command: "Re-View_1", text: "a\r\nb\rc"))
        #expect(library.snippets[0].name == "依頼" && library.snippets[0].command == "re-view_1" && library.snippets[0].text == "a\nb\nc")
        func refused(_ name: String = "名", _ command: String = "", _ text: String = "文") -> SnippetError? {
            do { _ = try library.saving(Snippet(name: name, command: command, text: text)); return nil } catch { return error }
        }
        #expect(refused() == nil && refused("") == .name && refused("a\nb") == .name && refused(String(repeating: "あ", count: 51)) == .name)
        #expect(refused("名", "レビュー") == .command && refused("名", "a b") == .command && refused("名", "-a") == .command && refused("名", String(repeating: "a", count: 33)) == .command)
        #expect(refused("名", "SN") == .reserved("sn") && refused("名", "cp") == .reserved("cp") && refused("名", "re-view_1") == .taken("依頼"))
        #expect(refused("名", "", "") == .text && refused("名", "", "a\u{1B}[0m") == .text && refused("名", "", String(repeating: "あ", count: SnippetLibrary.maximumText + 1)) == .text)
        let full = SnippetLibrary(keeping: (0..<150).map { Snippet(name: "\($0)", text: "x") }); #expect(full.snippets.count == SnippetLibrary.maximumCount)
        let large = SnippetLibrary(keeping: (0..<30).map { Snippet(name: "\($0)", text: String(repeating: "字", count: SnippetLibrary.maximumText)) }); #expect(large.snippets.count == 20)
        #expect(SnippetLibrary.decode(library.encoded()) == library && SnippetLibrary.decode("{") == SnippetLibrary() && SnippetLibrary.decode(nil) == SnippetLibrary())
    }
    @Test func aBackupBringsThemBackWithoutTakingAnyAway() throws {
        let name = "snippets-\(UUID().uuidString)", preferences = try #require(UserDefaults(suiteName: name)); defer { preferences.removePersistentDomain(forName: name) }
        func stored() -> [Snippet] { SnippetLibrary.decode(preferences.string(forKey: SnippetLibrary.preferenceKey)).snippets }
        let snapshot = SettingsSnapshot(policy: PolicySnapshot(), learningEnabled: true, allowedApplications: [])
        let library = SnippetLibrary(keeping: [review, sign]); preferences.set(library.encoded(), forKey: SnippetLibrary.preferenceKey)
        let backup = try Backup(try Backup.encode(snapshot, preferences: preferences, includingLearning: false)); #expect(backup.settings.snippets == library.snippets && backup.invalidCount == 0)
        // The same twice changes nothing; what was written since stays, with its command.
        backup.settings.apply(to: preferences, replacing: false); #expect(stored() == library.snippets)
        let mine = Snippet(name: "自分の", command: "review", text: "別の内容"); preferences.set(SnippetLibrary(keeping: [mine]).encoded(), forKey: SnippetLibrary.preferenceKey)
        backup.settings.apply(to: preferences, replacing: false); #expect(stored().map(\.name) == ["自分の", "レビュー依頼", "署名"] && stored().map(\.command) == ["review", "", ""])
        backup.settings.apply(to: preferences, replacing: true); #expect(stored() == library.snippets)
        // A backup from before there were any keeps them, unless it replaces everything.
        let old = try Backup(Data(#"{"format":"OreoreIME backup","version":1,"dictionary":[],"rules":[],"settings":{}}"#.utf8))
        old.settings.apply(to: preferences, replacing: false); #expect(stored() == library.snippets)
        old.settings.apply(to: preferences, replacing: true); #expect(stored().isEmpty)
    }
}
