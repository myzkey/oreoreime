import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import Session

private func typed(_ keys: String, _ custom: [String: String]) -> String {
    var input = RomanInput(table: CompiledRomanTable(RomanTable(custom: custom))); input.insert(keys); return input.text
}

@Suite("ローマ字表の設定") struct RomanTableTests {
    @Test func theStandardTableIsValidAndRoundTrips() throws {
        #expect(RomanTable.standard.validationError == nil && RomanTable.decode(nil) == .standard)
        let table = try RomanTable.standard.setting([".": "．", "tso": "", "zq": "☆", "la": "ら"])
        #expect(RomanTable.decode(table.encoded()) == table)
        #expect(try RomanTable.standard.setting(["ka": "か", "qqq": ""]) == .standard)
        #expect(try table.resetting([".", "tso", "zq", "la"]) == .standard)
    }
    @Test(arguments: [
        ("konnnitiha.", [".": "．"], "こんにちは．"), ("a,b", [",": "，"], "あ，b"), ("[a]", ["[": "［", "]": "］"], "［あ］"),
        ("ra-", ["-": "－"], "ら－"), ("1/2", ["/": "・"], "1・2"), ("zqzw", ["zq": "☆", "zw": "★"], "☆★"), ("z.z/", ["z.": "⋯", "z/": "／"], "⋯／"),
        ("lala", ["la": "ら"], "らら"), ("tsotso", ["tso": ""], "tそtそ"), ("a;ka", [";": "っ"], "あっか"),
        ("kakittennna", ["zq": "☆"], typed("kakittennna", [:])), ("kya", ["kya": "きゃあ"], "きゃあ"), ("kan.", [".": "。。"], "かん。。")
    ]) func changesApplyWhileTyping(keys: String, custom: [String: String], expected: String) {
        #expect(RomanTable(custom: custom).validationError == nil)
        #expect(typed(keys, custom) == expected)
    }
    @Test func unusableChangesAreRefusedBeforeSaving() {
        func error(_ custom: [String: String]) -> RomanTableError? { RomanTable(custom: custom).validationError }
        for input in ["", "KA", "か", "a b", "\n", "abcdefg"] { #expect(error([input: "か"]) == .invalidInput(input)) }
        for output in ["ka", "か\n", "か き", String(repeating: "あ", count: 9)] { #expect(error(["zz": output]) == .invalidOutput("zz")) }
        #expect(error(["ka": "ka"]) == .invalidOutput("ka"))
        // Hidden by a shorter sequence, by っ, by ん and by a symbol that already converted.
        for input in ["kab", "tta", "nda", ".a"] { #expect(error([input: "ぬ"]) == .unreachable(input)) }
        for (input, hidden) in [("k", "ka"), ("ky", "kya"), ("a", ""), ("tt", "tta"), ("nk", "nka")] {
            let found = error([input: "ぬ"])
            if hidden.isEmpty { #expect(found == nil) }
            else if case .hides(let cause, let others) = found { #expect(cause == input && others.contains { $0.hasPrefix(hidden) }) }
            else { Issue.record("\(input) was accepted: \(String(describing: found))") }
        }
        #expect(error(Dictionary(uniqueKeysWithValues: (0...500).map { ("z\($0)", "あ") })) == .tooMany)
    }
    @Test func brokenPreferencesFallBack() {
        for raw in ["", "{", #"{"version":2,"custom":{}}"#, #"{"version":1,"custom":{"k":"ぬ"}}"#, #"{"version":1,"custom":{"ka":"ka"}}"#] {
            #expect(RomanTable.decode(raw) == .standard)
        }
        #expect(RomanTable(custom: ["k": "ぬ"]).encoded().isEmpty)
    }
    @Test func typedKeysSurviveCustomSequences() {
        let table = CompiledRomanTable(RomanTable(custom: [".": "．", "kwo": "くぉ", "zq": "☆"]))
        var composer = RomanComposer(table: { table })
        for key in "kwozqkitten." { composer.insert(String(key)) }
        #expect(composer.text == "くぉ☆きってん．" && composer.typedText == "kwozqkitten.")
        var part = RomanComposer(table: { table }); part.insert("kwo"); part.deleteBackward()
        #expect(part.text == "く" && part.typedText == "ku")
    }
    @Test func aCompositionKeepsItsTableUntilTheNext() {
        final class Preference { var raw: String? }
        let preference = Preference(), cache = RomanTablePreference(read: { preference.raw })
        var composer = RomanComposer(table: cache.current)
        composer.insert("a"); preference.raw = RomanTable(custom: [".": "．"]).encoded(); composer.insert(".")
        #expect(composer.text == "あ。")
        composer.clear(); composer.insert("a."); #expect(composer.text == "あ．")
        #expect(cache.current() === cache.current())
        preference.raw = nil; composer.clear(); composer.insert("a."); #expect(composer.text == "あ。")
    }
    @Test func editingStaysConsistentWithCustomTables() {
        let table = CompiledRomanTable(RomanTable(custom: [".": "…。", "zq": "☆", "la": "", "kya": "きゃあ"]))
        var generator = SystemRandomNumberGenerator()
        for _ in 0..<1_000 {
            var composer = RomanComposer(table: { table })
            for _ in 0..<24 {
                switch Int.random(in: 0..<8, using: &generator) {
                case 0: composer.deleteBackward()
                case 1: composer.move(-1)
                case 2: composer.move(1)
                default: composer.insert(String("aiuonkzqhyl.t".randomElement(using: &generator)!))
                }
            }
            #expect(composer.typedText.isEmpty == composer.text.isEmpty && composer.cursorUTF16 <= composer.text.utf16.count)
        }
    }
    /// The engine's typo generator (`v2/slips.rs`) has its own copy of these
    /// kana; both are checked against one file.
    @Test func theStandardKanaMatchTheSharedFile() throws {
        let file = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Fixtures/standard-roman-kana.tsv")
        var expected: [String: String] = [:]
        for line in try String(contentsOf: file, encoding: .utf8).split(separator: "\n") where !line.hasPrefix("#") {
            let fields = line.split(separator: "\t", omittingEmptySubsequences: false)
            #expect(fields.count == 2, "\(line)")
            if fields.count == 2 { expected[String(fields[0])] = String(fields[1]) }
        }
        let kana = RomanTable.standardOutputs.filter { entry in
            entry.value.unicodeScalars.allSatisfy { (0x3041...0x3096).contains($0.value) || $0.value == 0x30FC }
        }
        #expect(kana == expected)
    }
    @Test func validationIsQuick() {
        let table = RomanTable(custom: Dictionary(uniqueKeysWithValues: (0..<500).map { ("z\($0)", "あ") }))
        let start = ContinuousClock.now; _ = table.validationError
        #expect(start.duration(to: .now) < .seconds(1))
    }
    @MainActor @Test func shapesAndConversionUseTheCustomKeys() throws {
        let table = CompiledRomanTable(RomanTable(custom: ["zq": "☆", ".": "．"]))
        let client = TestClient(), session = InputSession(composer: RomanComposer(table: { table }), engine: ScriptedEngine(), store: SessionStore(), presenter: TestPresenter())
        session.activate(client)
        for key in "kazq." { _ = session.handle(InputKey(0, text: String(key)), client: client) }
        #expect(client.marked.last?.text == "か☆．")
        _ = session.handle(InputKey(109), client: client); #expect(client.marked.last?.text == "kazq.")
        _ = session.handle(InputKey(97), client: client); #expect(client.marked.last?.text == "か☆．")
    }
}
