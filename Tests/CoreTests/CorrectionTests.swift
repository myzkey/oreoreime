import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import Session

/// Knows a few words; every other reading costs as much as nonsense does.
private actor WordEngine: ConversionEngine {
    let words: [String: String]
    private(set) var compared: [[String]] = []
    init(_ words: [String: String]) { self.words = words }
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) async throws -> [Candidate] {
        try ([words[reading] ?? reading] + (0..<12).map { "語\($0)" }).enumerated().map { try testCandidate($1, reading: reading, rank: $0, count: reading.count) }
    }
    func compare(_ readings: [String], privacy: RequestPrivacy) async throws -> [ReadingCost] {
        compared.append(readings)
        return readings.map { reading in words[reading].map { ReadingCost(surface: $0, cost: 20) } ?? ReadingCost(surface: reading, cost: 80) }
    }
}
private struct Policy: PolicySnapshotReading { let value: PolicySnapshot; func snapshot() async throws -> PolicySnapshot { value } }

@Suite("打ち間違いの補正候補") struct CorrectionTests {
    private func readings(_ reading: String) -> [String] { Misreading.corrections(of: reading).map(\.reading) }
    private func spelled(_ keys: String) -> String { RomanInput().spelled(keys) }

    @Test("Mistakes in kana", arguments: [("ふいんき", "ふんいき"), ("うるおぼえ", "うろおぼえ"), ("がっこお", "がっこう"), ("がこう", "がっこう"), ("しゅみれーしょんを", "しみゅれーしょんを"), ("とうり", "とおり"), ("こんにちわ", "こんにちは"),
                                         ("きよう", "きょう"), ("かつて", "かって"), ("つずく", "つづく"), ("たいいいく", "たいいく"), ("てがみみ", "てがみ"), ("しゅみれーしょん", "しみゅれーしょん")])
    func kana(_ typed: String, _ meant: String) { #expect(readings(typed).contains(meant)) }
    @Test("Slips of the fingers", arguments: [("arigatpu", "ありがとう"), ("konnnichihq", "こんにちは"), ("sihta", "した"), ("nihogno", "にほんご"), ("wtashi", "わたし"), ("densjha", "でんしゃ")])
    func keys(_ keys: String, _ meant: String) {
        let reading = spelled(keys)
        #expect(Misreading.corrections(of: reading, typed: keys, spelled: spelled).contains { $0.reading == meant }, "\(reading)")
    }
    @Test func theSearchIsLimited() {
        for text in ["あ", "かう", String(repeating: "か", count: 17), "学校", "1+1=", ""] { #expect(readings(text).isEmpty) }
        for count in 3...16 {
            let text = String(String(repeating: "かっばしょうゆ", count: 3).prefix(count)), found = Misreading.corrections(of: text)
            #expect(!found.isEmpty && found.count <= Misreading.most && Set(found.map(\.reading)).count == found.count)
            #expect(found.allSatisfy { $0.reading != text && $0.reading.count <= 17 } && zip(found, found.dropFirst()).allSatisfy { $0.cost <= $1.cost })
        }
        #expect(Misreading.corrections(of: "kkkkkkkk", typed: String(repeating: "k", count: 8), spelled: spelled).count <= Misreading.most)
    }
    @Test func aWidespreadMistakeComesFirst() { for (wrong, right, surface) in Misreading.known { #expect(Misreading.corrections(of: wrong).first == .init(reading: right, cost: 0, surface: surface)) } }

    private func offered(_ reading: String, _ words: [String: String], policy: PolicySnapshot = PolicySnapshot()) async throws -> [Candidate] {
        try await ConversionService(engine: WordEngine(words), store: Policy(value: policy)).corrections(of: reading, among: Misreading.corrections(of: reading))
    }
    @Test func onlyWhatMakesMuchMoreSenseIsOffered() async throws {
        let found = try await offered("うるおぼえ", ["うろおぼえ": "うろ覚え"])
        #expect(try found.map(\.key) == [testKey("うろ覚え", reading: "うるおぼえ")])
        #expect(try found.map(\.corrected) == [testKey("うろ覚え", reading: "うろおぼえ")])
        // A reading that is fine as it is, even with a similar word next to it.
        #expect(try await offered("てんき", ["てんき": "天気", "でんき": "電気"]).isEmpty)
        #expect(try await offered("ぬめらぞぴ", [:]).isEmpty)
        #expect(try await offered("がっこお", ["がっこう": "学校", "がっこ": "学校", "かっこう": "格好"]).map(\.key.surface) == ["学校"])
    }
    @Test func theUsersOwnWordsAreNotMistakes() async throws {
        let words = ["うろおぼえ": "うろ覚え"], own = try testKey("ウル覚え", reading: "うるおぼえ"), meant = try testKey("うろ覚え", reading: "うろおぼえ")
        #expect(try await offered("うるおぼえ", words, policy: PolicySnapshot(dictionary: [DictionaryEntry(key: own)])).isEmpty)
        let chosen = [own: CandidateStatistics(key: own, positiveCount: 1)]
        #expect(try await offered("うるおぼえ", words, policy: PolicySnapshot(statistics: chosen)).isEmpty)
        #expect(try await offered("うるおぼえ", words, policy: PolicySnapshot(statistics: chosen, useLearning: false)).count == 1)
        #expect(try await offered("うるおぼえ", words, policy: PolicySnapshot(rules: [meant: CandidateRule(key: meant, kind: .block)])).isEmpty)
    }
    @Test func thirdUnlessARuleSaysOtherwise() throws {
        let list = try (0..<10).map { try testCandidate("語\($0)", reading: "うるおぼえ", rank: $0) }, key = try testKey("うろ覚え", reading: "うるおぼえ")
        let extra = Candidate(key: key, span: TextSpan(count: 5), engineRank: 100, corrected: try testKey("うろ覚え", reading: "うろおぼえ"))
        func place(_ kind: RuleKind? = nil, after selected: Int = 0, in list: [Candidate]) throws -> Int? {
            let rules = try kind.map { [key: try CandidateRule(key: key, kind: $0, weight: $0 == .boost || $0 == .demote ? 1 : 0)] } ?? [:]
            return ConversionService.adding([extra], to: list, after: selected, snapshot: PolicySnapshot(rules: rules)).firstIndex { $0.key == key }
        }
        #expect(try [place(in: list), place(in: []), place(after: 5, in: list)] == [2, 0, 6])
        #expect(try [place(.boost, in: list), place(.demote, in: list), place(.pin, in: list), place(.block, in: list)] == [1, 10, 0, nil])
        // Already there: raised once, or left alone when it is near the top.
        let known = try testCandidate("うろ覚え", reading: "うるおぼえ", rank: 0)
        #expect(ConversionService.adding([extra], to: list + [known], snapshot: PolicySnapshot()).map(\.key).filter { $0 == key }.count == 1)
        #expect(try place(in: [known] + list) == 0)
    }

    @MainActor private func session(_ engine: WordEngine, enabled: Bool = true, suggestions: Bool = false) -> (InputSession, TestClient, TestPresenter, SessionStore) {
        let client = TestClient(), presenter = TestPresenter(), store = SessionStore()
        let session = InputSession(composer: RomanComposer(), engine: engine, store: store, presenter: presenter, automaticSuggestionsEnabled: { suggestions }, liveDelay: .milliseconds(1), correctsMistakes: { enabled })
        session.activate(client); return (session, client, presenter, store)
    }
    @MainActor private func type(_ text: String, _ session: InputSession, _ client: TestClient) { for c in text { _ = session.handle(InputKey(0, text: String(c)), client: client) } }

    @MainActor @Test(arguments: [false, true]) func choosingOneTeachesTheRightReading(suggestions: Bool) async throws {
        let (session, client, presenter, store) = session(WordEngine(["うろおぼえ": "うろ覚え"]), suggestions: suggestions)
        type("uruoboe", session, client)
        if suggestions { await session.waitForIdle(); #expect(presenter.candidates[2].key.surface == "うろ覚え" && client.marked.last?.text == "うるおぼえ") }
        _ = session.handle(InputKey(49), client: client); await session.waitForIdle()
        #expect(presenter.candidates.map(\.key.surface).prefix(4) == ["うるおぼえ", "語0", "うろ覚え", "語1"] && presenter.selected == 0)
        for code in [125, 125, 36] as [UInt16] { _ = session.handle(InputKey(code), client: client) }
        await session.waitForIdle()
        #expect(client.inserted == ["うろ覚え"])
        #expect(await store.confirmations.map(\.key) == [try testKey("うろ覚え", reading: "うろおぼえ")])
        #expect(await store.passedOver == [[]])
    }
    @MainActor @Test func choosingBelowOneDoesNotBlameIt() async throws {
        let (session, client, _, store) = session(WordEngine(["うろおぼえ": "うろ覚え"]))
        type("uruoboe", session, client); _ = session.handle(InputKey(49), client: client); await session.waitForIdle()
        for code in [125, 125, 125, 36] as [UInt16] { _ = session.handle(InputKey(code), client: client) }
        await session.waitForIdle()
        #expect(client.inserted == ["語1"])
        #expect(await store.passedOver.first?.map(\.surface) == ["うるおぼえ", "語0"])
    }
    @MainActor @Test func switchedOffNothingIsComparedOrAdded() async throws {
        let engine = WordEngine(["うろおぼえ": "うろ覚え"]), (session, client, presenter, _) = session(engine, enabled: false)
        type("uruoboe", session, client); _ = session.handle(InputKey(49), client: client); await session.waitForIdle()
        #expect(!presenter.candidates.contains { $0.key.surface == "うろ覚え" || $0.corrected != nil })
        #expect(await engine.compared.isEmpty)
    }
    @MainActor @Test func passwordsAreNeverCompared() async throws {
        let engine = WordEngine(["うろおぼえ": "うろ覚え"]), (session, client, _, _) = session(engine)
        client.secureInput = true
        type("uruoboe", session, client); _ = session.handle(InputKey(49), client: client); await session.waitForIdle()
        #expect(await engine.compared.isEmpty)
    }
    /// What was found is kept for the same word again, but not for a private one.
    @MainActor @Test(arguments: [false, true]) func nothingIsKeptOfAPrivateWord(hidden: Bool) async throws {
        let engine = WordEngine(["うろおぼえ": "うろ覚え"]), client = TestClient(), presenter = TestPresenter()
        let session = InputSession(composer: RomanComposer(), engine: engine, store: SessionStore(), presenter: presenter, automaticSuggestionsEnabled: { false },
                                   liveDelay: .milliseconds(1), correctsMistakes: { true }, privacy: { PrivateInput(enabled: hidden) })
        session.activate(client)
        for _ in 0..<2 {
            type("uruoboe", session, client); _ = session.handle(InputKey(49), client: client); await session.waitForIdle()
            #expect(presenter.candidates[2].key.surface == "うろ覚え")
            _ = session.handle(InputKey(36), client: client); await session.waitForIdle()
        }
        #expect(await engine.compared.count == (hidden ? 2 : 1))
    }
    @MainActor @Test func aRuleTakesEffectAtOnce() async throws {
        let engine = WordEngine(["うろおぼえ": "うろ覚え"]), (session, client, presenter, _) = session(engine)
        type("uruoboe", session, client); _ = session.handle(InputKey(49), client: client); await session.waitForIdle()
        for _ in 0..<2 { _ = session.handle(InputKey(125), client: client) }
        presenter.onRule?(presenter.candidates[2].id, .block); await session.waitForIdle()
        #expect(!presenter.candidates.contains { $0.key.surface == "うろ覚え" })
        #expect(await engine.compared.count == 1)
    }
}
