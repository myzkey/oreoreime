import Foundation
import Testing
@testable import Domain
import Application
import Infrastructure
@testable import Session

/// The closing bracket for the one opened last comes first (#277). See docs/closing-brackets.md.
@Suite("対応する閉じかっこ") struct ClosingBracketTests {
    @Test func theInnermostOpenBracketIsTheOneToClose() {
        #expect(ClosingBrackets.expected(after: "『確認事項(案)") == "』")
        #expect(ClosingBrackets.expected(after: "『確認事項（案") == "）")
        #expect(ClosingBrackets.expected(after: "「a(b[c") == "]")
        #expect(ClosingBrackets.expected(after: "【注】（詳細は〔別紙") == "〕")
        #expect(ClosingBrackets.expected(after: "“引用") == "”")
        #expect(ClosingBrackets.expected(after: "すべて閉じた「」（）") == nil)
        #expect(ClosingBrackets.expected(after: "") == nil)
    }
    @Test func whatCannotBeToldLeavesNothingExpected() {
        // Closed out of order, or a quote that opens and closes alike left open.
        #expect(ClosingBrackets.expected(after: "「a』「b") == nil)
        #expect(ClosingBrackets.expected(after: "「彼は\"はい") == nil)
        #expect(ClosingBrackets.expected(after: "「it's") == nil)
        #expect(ClosingBrackets.expected(after: "「彼は\"はい\"と") == "」")
        // Signs are not brackets.
        #expect(ClosingBrackets.expected(after: "a < b") == nil)
    }
    @Test func onlyOneClosingBracketIsAReadingToReorder() {
        #expect(ClosingBrackets.isClosing("」") && ClosingBrackets.isClosing("）") && ClosingBrackets.isClosing(")"))
        #expect(!ClosingBrackets.isClosing("「") && !ClosingBrackets.isClosing("」」") && !ClosingBrackets.isClosing("\"") && !ClosingBrackets.isClosing("あ"))
    }
    @Test func theExpectedCandidateMovesFirstAndNothingIsAdded() throws {
        let list = try ["」", "』", "】", "）"].enumerated().map { try testCandidate($1, reading: "」", rank: $0, count: 1) }
        #expect(ClosingBrackets.preferring(list, reading: "」", after: "『確認事項（案）").map(\.key.surface) == ["』", "」", "】", "）"])
        #expect(ClosingBrackets.preferring(list, reading: "」", after: "「確認").map(\.key.surface) == ["」", "』", "】", "）"])
        // Not among them, nothing open, or not a closing bracket: as it was.
        #expect(ClosingBrackets.preferring(list, reading: "」", after: "｛x") == list)
        #expect(ClosingBrackets.preferring(list, reading: "」", after: "本文") == list)
        #expect(ClosingBrackets.preferring(list, reading: "かっこ", after: "『確認") == list)
    }
    @Test func onlyTheEndOfWhatWasWrittenIsKept() {
        let long = String(repeating: "あ", count: 300) + "『確認"
        let kept = ClosingBrackets.recent(long)
        #expect(kept.utf16.count == ClosingBrackets.contextLimitUTF16 && kept.hasSuffix("『確認"))
        // Never between the halves of a character.
        #expect(ClosingBrackets.recent(String(repeating: "😀", count: 150)).utf16.count == ClosingBrackets.contextLimitUTF16)
    }
}

@Suite("対応する閉じかっこを選ぶ", .timeLimit(.minutes(1))) @MainActor struct ClosingBracketSessionTests {
    /// Answers by reading; a reading it does not know comes back as it is.
    actor Engine: ConversionEngine {
        let answers: [String: [String]]
        init(_ answers: [String: [String]]) { self.answers = answers }
        func candidates(reading: String, limit: Int, privacy: RequestPrivacy) throws -> [Candidate] {
            try (answers[reading] ?? [reading]).enumerated().map { try testCandidate($1, reading: reading, rank: $0, count: reading.count) }
        }
    }
    @MainActor final class Fixture {
        var client = DocumentClient(), presenter = TestPresenter(), store = SessionStore()
        var enabled = true, privately = false
        private(set) var session: InputSession!
        init() {
            client.document = NSMutableString(string: ""); client.selection = NSRange(location: 0, length: 0)
            let engine = Engine(["「": ["「", "『", "（"], "かくにんじこう": ["確認事項"], "あん": ["案"], "」": ["」", "』", "】", "）", "］", ")"]])
            session = InputSession(composer: RomanComposer(), engine: engine, store: store, presenter: presenter, automaticSuggestionsEnabled: { false },
                                   privacy: { [unowned self] in PrivateInput(enabled: privately) }, closingBrackets: { [unowned self] in enabled })
            session.activate(client)
        }
        @discardableResult func press(_ code: UInt16, text: String? = nil) async -> Bool {
            let handled = session.handle(InputKey(code, text: text), client: client); await session.waitForIdle(); return handled
        }
        func type(_ text: String) async { for c in text { await press(0, text: String(c)) } }
        /// Convert what was typed, pick the candidate at `index` and confirm it.
        func write(_ keys: String, picking index: Int = 0) async {
            await type(keys); await press(49)
            if index > 0 { presenter.click(index); await session.waitForIdle() }
            await press(36)
        }
        /// 『確認事項(案), written with this input method: half-width parentheses come as typed.
        func writeTheExample() async {
            await write("[", picking: 1); await write("kakuninnjikou"); await type("("); await press(36); await write("ann"); await type(")"); await press(36)
        }
        var shown: [String] { presenter.visible ? presenter.candidates.map(\.key.surface) : [] }
    }

    @Test func theExampleClosesWithTheDoubleBracket() async throws {
        let h = Fixture(); await h.writeTheExample()
        #expect(h.client.plain == "『確認事項(案)")
        await h.type("]"); await h.press(49)
        #expect(h.shown.first == "』" && Set(h.shown) == ["」", "』", "】", "）", "］", ")"])
        await h.press(36); #expect(h.client.plain == "『確認事項(案)』")
        // Everything is closed now: the order is the engine's again.
        await h.type("]"); await h.press(49); #expect(h.shown.first == "」")
    }
    @Test func theInnerBracketIsClosedFirst() async throws {
        let h = Fixture(); await h.write("[", picking: 1); await h.write("kakuninnjikou"); await h.type("("); await h.press(36); await h.write("ann"); await h.type("]"); await h.press(49)
        #expect(h.shown.first == ")")
    }
    @Test func offTheOrderIsTheEnginesAsBefore() async throws {
        let h = Fixture(); h.enabled = false; await h.writeTheExample()
        await h.type("]"); await h.press(49); #expect(h.shown.first == "」")
    }
    @Test func afterTheCaretMovesNoBracketIsPreferred() async throws {
        // A key that goes to the application, such as an arrow.
        let arrow = Fixture(); await arrow.writeTheExample()
        #expect(await arrow.press(123) == false)
        await arrow.type("]"); await arrow.press(49); #expect(arrow.shown.first == "」")
        // A click: no key, but the document no longer has the text before the composition.
        let click = Fixture(); await click.writeTheExample(); click.client.selection = NSRange(location: 1, length: 0)
        await click.type("]"); await click.press(49); #expect(click.shown.first == "」")
        // Text put in by something else.
        let edited = Fixture(); await edited.writeTheExample(); edited.client.document.append("x"); edited.client.selection.location += 1
        await edited.type("]"); await edited.press(49); #expect(edited.shown.first == "」")
        // Another application.
        let other = Fixture(); await other.writeTheExample(); let moved = DocumentClient(); moved.applicationIdentifier = "other"; moved.document = other.client.document; moved.selection = other.client.selection; other.client = moved
        await other.type("]"); await other.press(49); #expect(other.shown.first == "」")
    }
    @Test func protectedAndPrivateInputKeepTheOrder() async throws {
        let protected = Fixture(); await protected.writeTheExample(); protected.client.secureInput = true
        await protected.type("]"); await protected.press(49); #expect(!protected.shown.starts(with: ["』"]))
        let privately = Fixture(); privately.privately = true; await privately.writeTheExample()
        await privately.type("]"); await privately.press(49); #expect(privately.shown.first == "」")
        // What was written in private input is not kept for afterwards either.
        await privately.press(53); await privately.press(53); privately.privately = false
        await privately.type("]"); await privately.press(49); #expect(privately.shown.first == "」")
    }
}
