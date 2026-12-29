import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import Session

private struct Words: LoanwordLookup {
    var table = ["よっと": ["yacht"], "きす": ["kiss"], "ないと": ["night", "knight"]]
    func spellings(reading: String) -> [String] { table[reading] ?? [] }
}
private let dataFile = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
    .deletingLastPathComponent().appendingPathComponent("Data/loanwords.tsv")

@Suite("読みから英単語への変換") struct LoanwordTests {
    private func convert(_ reading: String, _ words: [String], policy: PolicySnapshot = PolicySnapshot()) async throws -> [String] {
        let engine = ScriptedEngine([try words.enumerated().map { try testCandidate($1, reading: reading, rank: $0, count: reading.count) }])
        return try await ConversionService(engine: engine, store: FixedPolicy(value: policy), loanwords: Words()).convert(reading).candidates.map(\.key.surface)
    }
    private struct FixedPolicy: PolicySnapshotReading { let value: PolicySnapshot; func snapshot() async throws -> PolicySnapshot { value } }
    private let filler = (0..<12).map { "語\($0)" }

    @Test("Everyday words are in the table", arguments: [("よっと", "yacht"), ("あーきてくちゃ", "architecture"), ("すけじゅーる", "schedule"), ("れすとらん", "restaurant"), ("きーわーど", "keyword"),
                                                         ("ないと", "knight"), ("さんでー", "Sunday"), ("おんらいん", "online"), ("ぶーけ", "bouquet"), ("はいうぇー", "highway")])
    func table(_ reading: String, _ word: String) throws { #expect(try #require(LoanwordTable(url: dataFile)).spellings(reading: reading).contains(word)) }
    @Test func shortenedForeignAndProperWordsAreLeftOut() throws {
        let table = try #require(LoanwordTable(url: dataFile))
        for reading in ["ばすけ", "でぱーと", "こっぷ", "あるばいと", "あっぷる", "ぐーぐる", "すらっく", "", "よっ", "よっとと", "学校"] { #expect(table.spellings(reading: reading).isEmpty, "\(reading)") }
    }
    @Test func theTableIsSortedAndHoldsOnlyLetters() throws {
        let lines = try String(contentsOf: dataFile, encoding: .utf8).split(separator: "\n").map { $0.split(separator: "\t").map(String.init) }
        let table = try #require(LoanwordTable(url: dataFile))
        #expect(lines.count > 10_000 && zip(lines, lines.dropFirst()).allSatisfy { $0[0].utf8.lexicographicallyPrecedes($1[0].utf8) })
        #expect(lines.allSatisfy { (2...4).contains($0.count) && $0.dropFirst().allSatisfy { $0.allSatisfy { $0.isASCII && ($0.isLetter || " '-".contains($0)) } } })
        for index in [0, 1, lines.count / 3, lines.count - 2, lines.count - 1] { #expect(table.spellings(reading: lines[index][0]) == Array(lines[index].dropFirst())) }
    }
    @Test func afterTheKatakanaWhenThatComesFirst() async throws {
        #expect(try await convert("よっと", ["ヨット", "よっと"] + filler).prefix(4) == ["ヨット", "よっと", "yacht", "語0"])
        #expect(try await convert("ないと", ["ナイト"] + filler).prefix(5) == ["ナイト", "語0", "night", "knight", "語1"])
        #expect(try await convert("よっと", ["ヨット"]) == ["ヨット", "yacht"])
    }
    @Test func anOrdinaryWordKeepsItsFirstPage() async throws {
        let shown = try await convert("きす", ["鱚", "キス"] + filler)
        #expect(shown.prefix(8) == (["鱚", "キス"] + filler).prefix(8) && shown[8] == "kiss")
    }
    @Test func aKnownWordIsRaisedOnceUnlessARuleHoldsIt() async throws {
        let words = ["ヨット"] + filler + ["yacht"]
        let shown = try await convert("よっと", words)
        #expect(shown[2] == "yacht" && shown.filter { $0 == "yacht" }.count == 1)
        let key = try testKey("yacht", reading: "よっと")
        func rule(_ kind: RuleKind) throws -> PolicySnapshot { try PolicySnapshot(rules: [key: CandidateRule(key: key, kind: kind, weight: kind == .demote ? 3 : 0)]) }
        #expect(try await convert("よっと", words, policy: rule(.demote)).last == "yacht")
        #expect(try await !convert("よっと", words, policy: rule(.block)).contains("yacht"))
        #expect(try await convert("よっと", words, policy: rule(.pin)).first == "yacht")
    }
    @MainActor @Test func choosingTheSpellingDoesNotBlameTheKatakana() async throws {
        let engine = ScriptedEngine([try (["ヨット", "よっと"] + filler).enumerated().map { try testCandidate($1, reading: "よっと", rank: $0) }])
        let client = TestClient(), presenter = TestPresenter(), store = SessionStore()
        let session = InputSession(composer: RomanComposer(), engine: engine, store: store, presenter: presenter, automaticSuggestionsEnabled: { false }, liveDelay: .milliseconds(1), loanwords: Words())
        session.activate(client)
        for c in "yotto" { _ = session.handle(InputKey(0, text: String(c)), client: client) }
        _ = session.handle(InputKey(49), client: client); await session.waitForIdle()
        #expect(presenter.candidates.map(\.key.surface)[2] == "yacht" && presenter.candidates.map(\.key.surface)[7] == "yotto")
        for code in [125, 125, 36] as [UInt16] { _ = session.handle(InputKey(code), client: client) }
        await session.waitForIdle()
        #expect(client.inserted == ["yacht"])
        #expect(await store.passedOver == [[]])
    }
}
