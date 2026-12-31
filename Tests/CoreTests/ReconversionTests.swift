import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import Session

private actor ReadingEngine: ConversionEngine {
    private(set) var asked: [String] = []
    private let known: [String: [String]]
    init(_ known: [String: [String]]) { self.known = known }
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) throws -> [Candidate] {
        let words = ["機会": "きかい", "機械": "きかい", "器械": "きかい", "型": "かた", "方": "かた", "肩": "かた", "法": "ほう"].filter { $0.value == reading }.keys.sorted()
        return try (words + (0..<9).map { "\(reading)\($0)" }).enumerated().map { try testCandidate($1, reading: reading, rank: $0, count: reading.count) }
    }
    func readings(of text: String, limit: Int, privacy: RequestPrivacy) -> [String] { asked.append(text); return known[text] ?? [] }
}

@MainActor @Suite("選んだ文字の再変換") struct ReconversionTests {
    @MainActor private final class Fixture {
        let client = DocumentClient(), presenter = TestPresenter(), store = SessionStore(), session: InputSession, engine: ReadingEngine
        init(_ text: String = "この機会を使う", select: NSRange = NSRange(location: 2, length: 2), live: LiveConversionMode = .off) throws {
            engine = ReadingEngine(["機会": ["きかい", "はたかい"], "方": ["かた", "ほう"], "python": ["python"]])
            session = InputSession(composer: RomanComposer(), engine: engine, store: store, presenter: presenter,
                                   automaticSuggestionsEnabled: { false }, liveConversion: { live }, liveDelay: .milliseconds(1))
            client.document = NSMutableString(string: text); client.selection = select
            session.activate(client)
        }
        @discardableResult func press(_ code: UInt16, _ modifiers: KeyModifiers = [], text: String? = nil) -> Bool {
            session.handle(InputKey(code, text: text, modifiers: modifiers), client: client)
        }
        @discardableResult func reconvert() async -> Bool { let handled = press(15, [.control, .shift], text: "\u{12}"); await session.waitForIdle(); return handled }
        var surfaces: [String] { presenter.candidates.map(\.key.surface) }
    }
    @Test func aWrongWordIsExchangedAndTheRestStays() async throws {
        let h = try Fixture(); #expect(await h.reconvert())
        #expect(h.client.plain == "この機会を使う" && h.client.marked == NSRange(location: 2, length: 2))
        #expect(h.session.selecting && h.session.reading == "きかい" && h.session.selected == 0 && h.surfaces.prefix(3) == ["機会", "器械", "機械"])
        h.press(49); h.press(49); h.press(36); await h.session.waitForIdle()
        #expect(h.client.plain == "この機械を使う" && h.client.marked == nil && h.session.reading.isEmpty)
        #expect(await h.store.confirmations.map(\.key.surface) == ["機械"])
    }
    @Test func escapeBringsTheTextBack() async throws {
        let h = try Fixture(); await h.reconvert(); h.press(49); #expect(h.client.plain == "この器械を使う")
        h.press(53); #expect(h.client.plain == "この機会を使う" && h.client.marked == nil && h.session.reading.isEmpty && !h.session.selecting)
        #expect(await h.store.confirmations.isEmpty)
        // Also after the reading was edited.
        let e = try Fixture(); await e.reconvert(); e.press(123); e.press(51)
        #expect(e.client.plain == "このきいを使う"); e.press(53); #expect(e.client.plain == "この機会を使う" && e.client.marked == nil)
    }
    @Test func leavingTheFieldBringsTheTextBack() async throws {
        let leave: [@MainActor (Fixture) -> Void] = [{ $0.session.deactivate() }, { $0.session.commitComposition() }, { $0.session.activate($0.client) },
                                                     { $0.session.selectInputMode(.direct) }, { $0.press(102) }]
        for action in leave {
            let h = try Fixture(); await h.reconvert(); h.press(49); action(h); await h.session.waitForIdle()
            #expect(h.client.plain == "この機会を使う" && h.client.marked == nil && h.session.reading.isEmpty)
            #expect(await h.store.confirmations.isEmpty)
        }
    }
    @Test func confirmingTheSameTextTeachesNothing() async throws {
        let h = try Fixture(); await h.reconvert(); h.press(36); await h.session.waitForIdle()
        #expect(h.client.plain == "この機会を使う"); #expect(await h.store.confirmations.isEmpty)
    }
    @Test func pressingAgainGoesThroughTheReadings() async throws {
        let h = try Fixture("使い方だ", select: NSRange(location: 2, length: 1)); await h.reconvert()
        #expect(h.session.reading == "かた" && h.surfaces.first == "方" && h.surfaces.filter { $0 == "方" }.count == 1)
        await h.reconvert(); #expect(h.session.reading == "ほう" && h.surfaces.prefix(2) == ["方", "法"] && h.client.plain == "使い方だ")
        await h.reconvert(); #expect(h.session.reading == "かた")
        await h.reconvert(); h.press(49); h.press(36); await h.session.waitForIdle(); #expect(h.client.plain == "使い法だ")
    }
    @Test func aReadingTheUserKnowsComesFirst() async throws {
        let h = try Fixture("使い方だ", select: NSRange(location: 2, length: 1))
        await h.store.learn([CandidateStatistics(key: try testKey("方", reading: "ほう"), positiveCount: 2)])
        await h.reconvert(); #expect(h.session.reading == "ほう")
    }
    @Test func unusableSelectionsAreLeftToTheApplication() async throws {
        let changes: [@MainActor (Fixture) -> Void] = [
            { $0.client.selection.length = 0 }, { $0.client.secureInput = true }, { $0.client.tellsSelection = false },
            { $0.client.selection = NSRange(location: 5, length: 9) }, { $0.client.document.insert("\n", at: 3) },
            { $0.client.document.setString(String(repeating: "漢", count: 150)); $0.client.selection = NSRange(location: 0, length: 101) },
            { $0.session.selectInputMode(.direct) }
        ]
        for change in changes {
            let h = try Fixture(); change(h); let text = h.client.plain
            #expect(await !h.reconvert()); #expect(h.client.plain == text && h.client.marked == nil)
            #expect(await h.engine.asked.isEmpty)
        }
    }
    @Test func unreadableTextStays() async throws {
        let h = try Fixture("この鬱を使う", select: NSRange(location: 2, length: 1))
        #expect(await h.reconvert()); #expect(h.client.plain == "この鬱を使う" && h.client.marked == nil && !h.session.selecting && !h.presenter.visible)
    }
    @Test func aSelectionThatChangesMeanwhileIsLeftAlone() async throws {
        let changes: [@MainActor (Fixture) -> Void] = [{ $0.client.selection.length = 1 }, { $0.client.document.replaceCharacters(in: NSRange(location: 2, length: 1), with: "別") },
                                                       { $0.client.applicationIdentifier = "other" }, { $0.client.secureInput = true }, { $0.session.deactivate() }]
        for change in changes {
            let h = try Fixture(); h.press(15, [.control, .shift]); change(h); let text = h.client.plain
            await h.session.waitForIdle(); #expect(h.client.plain == text && h.client.marked == nil && h.session.reading.isEmpty)
        }
    }
    @Test func keysPressedMeanwhileWait() async throws {
        let h = try Fixture(); h.press(15, [.control, .shift]); h.press(49); h.press(36); await h.session.waitForIdle()
        #expect(h.client.marked == nil && ["この機会を使う", "この器械を使う"].contains(h.client.plain))
    }
    @Test func lettersAreNotRomaji() async throws {
        let h = try Fixture("これはpythonだ", select: NSRange(location: 3, length: 6)); await h.reconvert()
        #expect(h.session.reading == "python" && h.surfaces.first == "python" && h.client.plain == "これはpythonだ")
    }
    @Test(arguments: [LiveConversionMode.always, .learned]) func liveConversionDoesNotInterfere(live: LiveConversionMode) async throws {
        let h = try Fixture(live: live); await h.reconvert(); h.press(53); #expect(h.client.plain == "この機会を使う")
        for c in "kikai" { h.press(0, text: String(c)) }; await h.session.waitForIdle(); h.press(53); h.press(53)
        #expect(h.client.plain == "この機会を使う" && h.client.marked == nil)
    }
    @Test func deletingEverythingForgetsTheText() async throws {
        let h = try Fixture(); await h.reconvert(); h.press(124); for _ in 0..<3 { h.press(51) }
        #expect(h.client.plain == "このを使う" && h.session.reading.isEmpty); h.session.deactivate(); #expect(h.client.plain == "このを使う")
    }
    @Test func confirmingCanStillBeUndone() async throws {
        let h = try Fixture(); await h.reconvert(); h.press(49); h.press(36); await h.session.waitForIdle()
        #expect(h.client.plain == "この器械を使う"); h.press(51, .control); await h.session.waitForIdle()
        #expect(h.session.selecting && h.client.marked == NSRange(location: 2, length: 2))
    }
    @Test func theShortcutIsReserved() {
        #expect(CandidateShortcut(code: 15, modifiers: [.control, .shift]).validationError == .reserved)
    }
}
