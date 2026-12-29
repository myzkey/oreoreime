import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import Session

private let symbols = [("zh", "←"), ("zj", "↓"), ("zk", "↑"), ("zl", "→"), ("z.", "…"), ("z,", "‥"), ("z/", "・"), ("z-", "〜"), ("z[", "『"), ("z]", "』")]
private func typed(_ keys: String, _ custom: [String: String] = [:]) -> String {
    var input = RomanInput(table: CompiledRomanTable(RomanTable(custom: custom))); input.insert(keys); return input.text
}

@MainActor @Suite("Zキーで直接入力する記号") struct DirectSymbolTests {
    @Test(arguments: symbols) func eachIsTypedAnywhere(keys: String, symbol: String) {
        #expect(typed(keys) == symbol && typed("ka\(keys)ki") == "か\(symbol)き" && typed(keys + keys) == symbol + symbol && typed("kan\(keys)") == "かん\(symbol)")
        var input = RomanInput(); input.insert("kaki"); input.move(-1); input.insert(keys)
        #expect(input.text == "か\(symbol)き" && input.typedText == "ka\(keys)ki")
        input.deleteBackward(); #expect(input.text == "かき" && input.typedText == "kaki")
        input.insert("z"); input.deleteBackward(); input.insert(String(keys.last!)); #expect(!input.text.contains(symbol))
    }
    @Test(arguments: [("zazizuzezo", "ざじずぜぞ"), ("zyazyuzyo", "じゃじゅじょ"), ("zasshi", "ざっし"), ("kazze", "かっぜ"), (",.-[]", "、。ー「」"),
                      ("ka-", "かー"), ("lakajiha", "ぁかじは"), ("1/2", "1/2")])
    func ordinaryTypingIsUnchanged(keys: String, expected: String) { #expect(typed(keys) == expected) }
    @Test func theyCanBeChangedOrSwitchedOff() throws {
        #expect(typed("zhzj", ["zh": "⇐"]) == "⇐↓" && typed("z.", ["z.": ""]) == "z。")
        #expect(try RomanTable.standard.setting(["z-": "～"]).resetting(["z-"]) == .standard)
        #expect(typed("z.z[", [".": "．", "[": "［"]) == "…『")
    }
    @Test func aLongerSequenceAddedEarlierStillWorks() throws {
        let raw = #"{"version":1,"custom":{"zhe":"ぢぇ",".":"．"}}"#, table = RomanTable.decode(raw)
        #expect(table.custom == ["zhe": "ぢぇ", ".": "．"])
        #expect(typed("zhe.zj", table.custom) == "ぢぇ．↓" && typed("zh", table.custom) == "zh")
    }
    @Test func shapesConfirmationAndEscape() async throws {
        let h = try SessionFixture(); h.type("migizl"); #expect(h.client.marked.last?.text == "みぎ→")
        h.press(109); #expect(h.client.marked.last?.text == "migizl")
        h.press(101); #expect(h.client.marked.last?.text == "ｍｉｇｉｚｌ")
        h.press(97); #expect(h.client.marked.last?.text == "みぎ→")
        h.press(49); await h.session.waitForIdle(); h.press(53); #expect(h.client.marked.last?.text == "みぎ→")
        h.press(36); await h.session.waitForIdle(); #expect(h.client.inserted == ["みぎ→"])
    }
    @Test func latinInputIsLeftAlone() async throws {
        let h = try SessionFixture()
        h.press(0, text: "Z", modifiers: .shift); h.type("h"); #expect(h.client.marked.last?.text == "Zh")
    }
}
