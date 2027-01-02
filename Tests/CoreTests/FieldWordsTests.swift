import Foundation
import Testing
@testable import Domain
import Application
import Infrastructure
@testable import Session

/// Words of the field offered with Tab, with synthetic text only. See docs/field-words.md.
@Suite("入力欄の語の補完", .timeLimit(.minutes(1))) struct FieldWordsTests {
    private func found(_ keys: String, _ before: String, _ after: String = "", cut: Bool = false) -> [String] {
        FieldWords.matches(keys, in: SurroundingText(before: before, after: after, beforeIsCut: cut, afterIsCut: cut))
    }
    @Test func wordsAreDividedAtTheirBoundaries() {
        func parts(_ word: String) -> [String] { FieldWords.parts(of: word).map { String(decoding: $0, as: UTF8.self) } }
        #expect(parts("loadInvoiceDetails") == ["load", "invoice", "details"])
        #expect(parts("HTTPServer2Go") == ["http", "server", "2", "go"])
        #expect(parts("snake_case__name") == ["snake", "case", "name"])
        #expect(parts("_private") == ["private"])
    }
    @Test func theExampleCompletesFromItsBeginningAndItsInitials() {
        let text = "請求書は loadInvoiceDetails(id) で読む。"
        #expect(found("loadinv", text) == ["loadInvoiceDetails"])
        #expect(found("lid", text) == ["loadInvoiceDetails"])
        #expect(found("LoInDe", text) == ["loadInvoiceDetails"])
        // A part is never skipped, and letters have to follow each other.
        #expect(found("ld", text).isEmpty && found("lidx", text).isEmpty && found("oad", text).isEmpty)
    }
    @Test func prefixesComeFirstThenWhatIsNearest() {
        let before = "loadItems(); labelIndex = 0; loadInvoice(a); ", after = " loadInvoiceDetails(b)"
        // The word after the composition is one letter away, loadInvoice four.
        #expect(found("load", before, after) == ["loadInvoiceDetails", "loadInvoice", "loadItems"])
        #expect(found("loadi", before, after) == ["loadInvoiceDetails", "loadInvoice", "loadItems"])
        #expect(found("labeli", before, after) == ["labelIndex"])
        // All of these are only initials of li, so the nearest comes first.
        #expect(found("li", before, after) == ["loadInvoiceDetails", "loadInvoice", "labelIndex", "loadItems"])
        #expect(found("lab", before + "labelIndexOf ", after) == ["labelIndexOf", "labelIndex"])
        #expect(found("labi", "labelIndex labiaWord ") == ["labiaWord", "labelIndex"])
    }
    @Test func onlyWholeWordsThatAddSomethingAreOffered() {
        #expect(found("load", "load loa x_load 9loader") == [])
        #expect(found("abc", "ab abc abcd", "") == ["abcd"])
        // A word at an edge of what was read may be cut, so it is left out there.
        #expect(found("inv", "invoiceTotal x", " invoiceId", cut: true).isEmpty)
        #expect(found("inv", "a invoiceTotal x", " invoiceId b", cut: true) == ["invoiceId", "invoiceTotal"])
        #expect(found("ver", "バージョンversionInfoと") == ["versionInfo"])
        #expect(found("lo", "Load load") == ["load", "Load"])
    }
    @Test func keysHaveToLookLikeTheBeginningOfAWord() {
        #expect(!FieldWords.isQuery("l") && FieldWords.isQuery("li") && !FieldWords.isQuery("12") && !FieldWords.isQuery("ぃd") && !FieldWords.isQuery("a-b"))
        #expect(FieldWords.isQuery(String(repeating: "a", count: 64)) && !FieldWords.isQuery(String(repeating: "a", count: 65)))
    }
    @Test func theListAndWhatIsLookedAtAreLimited() {
        let many = (0..<600).map { "item\($0)Value" }
        #expect(found("item", many.joined(separator: " ")).count == FieldWords.maximumCandidates)
        // The nearest words come first, the far ones are not looked at.
        let far = "itemFar " + many.joined(separator: " ")
        #expect(!found("itemf", far).contains("itemFar") && found("itemf", "itemFar x").contains("itemFar"))
        #expect(found("long", "long" + String(repeating: "x", count: 61) + " ok").isEmpty)
    }
    /// Adoption condition 5: the whole window, all of it words, in well under 5 ms in a
    /// release build. The test allows 50 ms so that a busy machine does not fail it.
    @Test func theWholeWindowIsQuick() {
        var text = "", index = 0
        while text.utf16.count < FieldWords.readLimitUTF16 - 24 { text += "aaBbCcDd\(index)Ee "; index += 1 }
        let around = SurroundingText(before: text, after: text), clock = ContinuousClock()
        var times: [Duration] = []
        for _ in 0..<21 { times.append(clock.measure { _ = FieldWords.matches("abcde", in: around) }) }
        let median = times.sorted()[10]
        #expect(median < .milliseconds(50), "\(median)")
    }
}

@Suite("入力欄の語を選ぶ", .timeLimit(.minutes(1))) @MainActor struct FieldWordSessionTests {
    @MainActor final class Fixture {
        let client = DocumentClient(), presenter = TestPresenter(), store = SessionStore(), engine: ScriptedEngine
        var enabled = true, privately = false, profiles = ApplicationProfiles()
        private(set) var session: InputSession!
        init(_ text: String = "請求は loadInvoiceDetails(id); ほかに loadItems() ", after: String = "") throws {
            engine = ScriptedEngine([try sessionCandidates(3)])
            client.document = NSMutableString(string: text + after); client.selection = NSRange(location: (text as NSString).length, length: 0)
            session = InputSession(composer: RomanComposer(), engine: engine, store: store, presenter: presenter, automaticSuggestionsEnabled: { false },
                                   privacy: { [unowned self] in PrivateInput(enabled: privately) }, profiles: { [unowned self] in profiles },
                                   fieldWords: { [unowned self] in enabled })
            session.activate(client)
        }
        @discardableResult func press(_ code: UInt16, _ modifiers: KeyModifiers = [], text: String? = nil) async -> Bool {
            let handled = session.handle(InputKey(code, text: text, modifiers: modifiers), client: client); await session.waitForIdle(); return handled
        }
        func type(_ text: String) async { for c in text { await press(0, text: String(c)) } }
        var words: [String] { presenter.visible ? presenter.candidates.map(\.key.surface) : [] }
        var shown: String { presenter.visible && presenter.candidates.indices.contains(presenter.selected) ? presenter.candidates[presenter.selected].key.surface : "" }
    }

    @Test func theExampleIsChosenWithTab() async throws {
        for keys in ["loadinv", "lid"] {
            let h = try Fixture(); await h.type(keys)
            #expect(await h.press(48)); #expect(h.words == ["loadInvoiceDetails"] && h.presenter.candidates.allSatisfy { $0.detail == "入力欄の語" })
            #expect(h.presenter.message?.contains("保存しません") == true)
            // The word stands in the field while it is chosen, as a candidate does.
            #expect(h.client.plain.hasSuffix("loadItems() loadInvoiceDetails"))
            await h.press(36)
            #expect(h.client.plain.hasSuffix("loadItems() loadInvoiceDetails") && h.client.marked == nil && !h.presenter.visible)
            #expect(await h.store.confirmations.isEmpty); #expect(await h.engine.calls.isEmpty)
        }
    }
    @Test func notChoosingLeavesJapaneseConversionAsItIs() async throws {
        let h = try Fixture(); await h.type("lid"); let kana = h.session.markedText
        await h.press(48); await h.press(53)
        #expect(!h.presenter.visible && h.session.markedText == kana && h.client.plain.hasSuffix(kana))
        await h.press(49); #expect(h.session.isSelectingCandidates && h.shown == "候補1")
        await h.press(36); #expect(h.client.plain.hasSuffix("候補1")); #expect(await h.store.confirmations.count == 1)
        // Space in the list closes it and converts, Return without it confirms the kana.
        await h.type("lid"); await h.press(48); await h.press(49); #expect(h.shown == "候補1")
        await h.press(53); await h.press(36); #expect(h.client.plain.hasSuffix("候補1" + kana))
    }
    @Test func severalWordsAreMovedThroughAndPicked() async throws {
        let h = try Fixture("loadItems(); loadInvoice(); ", after: " loadInvoiceDetails()"); await h.type("load")
        await h.press(48); #expect(h.words == ["loadInvoiceDetails", "loadInvoice", "loadItems"] && h.shown == "loadInvoiceDetails")
        await h.press(48); #expect(h.shown == "loadInvoice")
        await h.press(48, .shift); #expect(h.shown == "loadInvoiceDetails")
        await h.press(126); #expect(h.shown == "loadItems")
        await h.press(125); #expect(h.shown == "loadInvoiceDetails")
        await h.press(0, text: "3"); #expect(h.client.plain == "loadItems(); loadInvoice(); loadItems loadInvoiceDetails()")
        #expect(await h.store.confirmations.isEmpty)
    }
    @Test func anotherKeyClosesTheListAndDoesWhatItAlwaysDoes() async throws {
        let h = try Fixture(); await h.type("lid"); await h.press(48); await h.type("a")
        #expect(!h.presenter.visible && h.session.markedText.hasPrefix("ぃ") && h.client.marked != nil)
    }
    @Test func whereNothingMatchesOrNothingCanBeReadTabConvertsAsBefore() async throws {
        let none = try Fixture("何もない"); await none.type("lid"); await none.press(48)
        #expect(none.shown == "候補1" && none.client.surroundingAsks == 1)
        let unreadable = try Fixture(); unreadable.client.tellsText = false; await unreadable.type("lid"); await unreadable.press(48)
        #expect(unreadable.shown == "候補1")
        let untold = try Fixture(); untold.client.tellsSurrounding = false; await untold.type("lid"); await untold.press(48)
        #expect(untold.shown == "候補1")
    }
    @Test func nothingIsReadWhereItIsNotAllowed() async throws {
        let off = try Fixture(); off.enabled = false
        let protected = try Fixture(); protected.client.secureInput = true
        let privately = try Fixture(); privately.privately = true
        let application = try Fixture(); application.profiles = ApplicationProfiles(keeping: [ApplicationProfile(application: "test.document", fieldWords: false)])
        for h in [off, protected, privately, application] {
            await h.type("lid"); await h.press(48)
            #expect(h.client.surroundingAsks == 0 && h.client.reads.isEmpty && !h.words.contains("loadInvoiceDetails"))
            #expect(!h.client.plain.contains("loadInvoiceDetailsloadInvoiceDetails"))
        }
        // An application can only take it away.
        let on = try Fixture(); on.enabled = false; on.profiles = ApplicationProfiles(keeping: [ApplicationProfile(application: "test.document", fieldWords: true)])
        await on.type("lid"); await on.press(48); #expect(on.client.surroundingAsks == 0)
    }
    @Test func whatIsReadIsLimitedToBothSidesOfTheComposition() async throws {
        let long = String(repeating: "あ", count: 3_000)
        let h = try Fixture(long + " loadInvoiceDetails ", after: "x" + long); await h.type("lid"); await h.press(48)
        #expect(h.words == ["loadInvoiceDetails"] && h.client.reads.allSatisfy { $0.length <= FieldWords.readLimitUTF16 } && h.client.reads.count == 2)
    }
    @Test func theListIsGoneWhenTheFieldChanges() async throws {
        // Protected while it is shown.
        let protected = try Fixture(); await protected.type("lid"); await protected.press(48)
        protected.client.secureInput = true; protected.session.protectionChanged()
        #expect(!protected.presenter.visible && !protected.client.plain.contains("loadInvoiceDetails)"))
        await protected.press(36); #expect(!protected.client.plain.hasSuffix("loadItems() loadInvoiceDetails"))
        // The system commits when the user goes elsewhere: the kana, never the word.
        let left = try Fixture(); await left.type("lid"); let kana = left.session.markedText; await left.press(48); left.session.commitComposition()
        #expect(left.client.plain.hasSuffix(kana) && !left.presenter.visible)
        let other = DocumentClient(); other.applicationIdentifier = "other"
        let moved = try Fixture(); await moved.type("lid"); await moved.press(48)
        _ = moved.session.handle(InputKey(36), client: other); await moved.session.waitForIdle()
        #expect(!moved.client.plain.hasSuffix("loadItems() loadInvoiceDetails") && other.plain == "前文後文")
        // The composition moved in the document.
        let shifted = try Fixture(); await shifted.type("lid"); await shifted.press(48); shifted.client.document.insert("x", at: 0); shifted.client.marked?.location += 1; shifted.client.selection.location += 1
        await shifted.press(36); #expect(!shifted.client.plain.hasSuffix("loadItems() loadInvoiceDetails"))
        let hidden = try Fixture(); await hidden.type("lid"); await hidden.press(48); hidden.session.hidePalettes()
        await hidden.press(36); #expect(!hidden.client.plain.hasSuffix("loadItems() loadInvoiceDetails"))
    }
    @Test func tabInEnglishStillCommitsItAndGoesToTheApplication() async throws {
        let h = try Fixture(); await h.press(37, .shift, text: "L"); await h.type("id")
        #expect(await h.press(48) == false); #expect(h.client.plain.hasSuffix("Lid") && h.client.surroundingAsks == 0)
    }
}
