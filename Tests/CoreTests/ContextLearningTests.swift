import Foundation
import Testing
@testable import Domain
import Application
import Infrastructure
@testable import Session

private func key(_ reading: String, _ surface: String) throws -> CandidateKey { try CandidateKey(reading: reading, surface: surface) }
private func pair(_ previous: String, _ reading: String, _ surface: String) throws -> PhrasePair { PhrasePair(previous: previous, key: try key(reading, surface)) }

/// Always the same order, as an engine without any history has.
private struct FixedEngine: ConversionEngine {
    static let words = ["しつもんに": ["質問に", "詰問に"], "れいとうしょくひんを": ["冷凍食品を"], "かいとう": ["解答", "回答", "解凍", "怪盗"], "おわり。": ["終わり。"]]
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) throws -> [Candidate] {
        try (Self.words[reading] ?? [reading]).enumerated().map { Candidate(key: try key(reading, $1), span: TextSpan(count: reading.count), engineRank: $0) }
    }
}
@MainActor private final class Fixture {
    let client = TestClient(), presenter = TestPresenter(), store: SQLiteStore, session: InputSession
    init(_ store: SQLiteStore, live: LiveConversionMode = .off) {
        self.store = store
        session = InputSession(composer: RomanComposer(), engine: FixedEngine(), store: store, presenter: presenter,
                               automaticSuggestionsEnabled: { false }, liveConversion: { live }, liveDelay: .milliseconds(1))
        session.activate(client)
    }
    @discardableResult func press(_ code: UInt16, text: String? = nil, _ modifiers: KeyModifiers = []) async -> Bool {
        let handled = session.handle(InputKey(code, text: text, modifiers: modifiers), client: client); await session.waitForIdle(); return handled
    }
    func convert(_ letters: String) async -> [String] {
        for letter in letters { _ = session.handle(InputKey(0, text: String(letter)), client: client) }
        await press(49); return presenter.candidates.map(\.key.surface)
    }
    func confirm(_ letters: String, _ surface: String) async throws {
        let index = try #require(await convert(letters).firstIndex(of: surface))
        while session.selected != index { await press(49) }
        await press(36); #expect(client.inserted.last == surface)
    }
    func teach(_ previous: (String, String), _ word: (String, String), times: Int = 2) async throws {
        for _ in 0..<times { try await confirm(previous.0, previous.1); try await confirm(word.0, word.1) }
    }
    var contexts: PhraseContexts { get async { await store.snapshot().contexts } }
}
private let question = ("shitsumonni", "質問に"), frozen = ("reitoushokuhinwo", "冷凍食品を")

private func counted(_ store: SQLiteStore, _ pair: PhrasePair) async -> Int { await store.snapshot().contexts[pair] }
private func total(_ store: SQLiteStore) async -> Int { await store.snapshot().contexts.count }

@Suite("直前の語による学習", .timeLimit(.minutes(1))) @MainActor struct ContextLearningTests {
    @Test func theSameReadingFollowsWhatCameBefore() async throws {
        try await withTestStore { store, _ in
            let h = Fixture(store)
            #expect(await h.convert("kaitou").first == "解答"); h.session.deactivate(); h.session.activate(h.client)
            for _ in 0..<2 { try await h.teach(question, ("kaitou", "回答"), times: 1); try await h.teach(frozen, ("kaitou", "解凍"), times: 1) }
            try await h.confirm(question.0, question.1); #expect(await h.convert("kaitou").first == "回答"); await h.press(36)
            try await h.confirm(frozen.0, frozen.1); #expect(await h.convert("kaitou").first == "解凍"); await h.press(36)
            #expect(await counted(store, try pair("質問に", "かいとう", "回答")) == 3); #expect(await counted(store, try pair("冷凍食品を", "かいとう", "解凍")) == 3)
            // Neither place says anything about another one.
            let elsewhere = try await ConversionService(engine: FixedEngine(), store: store).convert("かいとう", after: "史料の").candidates
            let nowhere = try await ConversionService(engine: FixedEngine(), store: store).convert("かいとう").candidates
            #expect(elsewhere == nowhere)
        }
    }
    @Test func oneChoiceChangesNothingAndANewHabitWins() throws {
        let candidates = try ["解答", "回答", "解凍"].enumerated().map { Candidate(key: try key("かいとう", $1), span: TextSpan(count: 4), engineRank: $0) }
        var policy = PolicySnapshot()
        func first() -> String? { RankingPolicy.rank(candidates, snapshot: policy, after: "質問に").first?.key.surface }
        _ = policy.contexts.add(try pair("質問に", "かいとう", "回答")); #expect(first() == "解答")
        for _ in 0..<50 { _ = policy.contexts.add(try pair("質問に", "かいとう", "回答")) }
        let habit = try pair("質問に", "かいとう", "回答"); #expect(first() == "回答" && policy.contexts[habit] == PhraseContexts.limit)
        #expect(RankingPolicy.rank(candidates, snapshot: policy).first?.key.surface == "解答")
        var changes = 0
        while first() != "解凍" { _ = policy.contexts.add(try pair("質問に", "かいとう", "解凍")); changes += 1; try #require(changes < 10) }
        #expect((2...4).contains(changes))
    }
    @Test func rulesAndTheSwitchStandAboveIt() throws {
        let candidates = try ["解答", "回答", "解凍"].enumerated().map { Candidate(key: try key("かいとう", $1), span: TextSpan(count: 4), engineRank: $0) }
        var policy = PolicySnapshot(); for _ in 0..<20 { _ = policy.contexts.add(try pair("質問に", "かいとう", "回答")) }
        func order() -> [String] { RankingPolicy.rank(candidates, snapshot: policy, after: "質問に").map(\.key.surface) }
        #expect(order().first == "回答")
        let right = try key("かいとう", "回答"), pinned = try key("かいとう", "解凍")
        policy.rules = [pinned: try CandidateRule(key: pinned, kind: .pin)]; #expect(order().first == "解凍")
        policy.rules = [right: try CandidateRule(key: right, kind: .block)]; #expect(!order().contains("回答"))
        policy.rules = [right: try CandidateRule(key: right, kind: .demote, weight: 3)]; #expect(order().last == "回答")
        policy.rules = [:]; policy.useLearning = false; #expect(order().first == "解答")
        policy.useLearning = true; #expect(RankingPolicy.rank(candidates, snapshot: policy.impersonal, after: "質問に").first?.key.surface == "解答")
    }
    @Test func phrasesInsideASentenceCount() throws {
        func sentence(_ words: [(String, String)], _ rank: Int) throws -> Candidate {
            Candidate(key: try key(words.map(\.0).joined(), words.map(\.1).joined()), span: TextSpan(count: 9), engineRank: rank, phrases: try words.map(key))
        }
        let candidates = [try sentence([("しつもんに", "質問に"), ("かいとう", "解答")], 0), try sentence([("しつもんに", "質問に"), ("かいとう", "回答")], 3)]
        var policy = PolicySnapshot(); for _ in 0..<3 { _ = policy.contexts.add(try pair("質問に", "かいとう", "回答")) }
        #expect(RankingPolicy.rank(candidates, snapshot: policy).first == candidates[1])
        #expect(PhraseContexts().bonus(candidates[1], after: nil) == 0 && policy.contexts.bonus(candidates[1], after: "質問に") <= PhraseContexts.ceiling)
    }
    @Test func somethingElseInBetweenForgetsTheContext() async throws {
        try await withTestStore { store, _ in
            let h = Fixture(store); try await h.teach(question, ("kaitou", "回答"), times: 4)
            // So that the history of the word alone does not decide.
            try await store.resetStatistics(key: key("しつもんに", "詰問に"))
            let answer = try pair("質問に", "かいとう", "回答"), before = await counted(store, answer); #expect(before == 4)
            let interruptions: [@MainActor () async throws -> Void] = [
                { #expect(await !h.press(123)) }, { #expect(await !h.press(51)) }, { #expect(await !h.press(36)) }, { #expect(await !h.press(9, text: "v", .command)) },
                { h.session.commitComposition() }, { h.session.deactivate(); h.session.activate(h.client) }, { h.session.selectInputMode(.direct); h.session.selectInputMode(.hiragana) },
                { try await h.confirm("owari.", "終わり。") }, { h.client.applicationIdentifier = "another"; h.session.activate(h.client) },
                { let other = TestClient(); other.applicationIdentifier = "elsewhere"; _ = h.session.handle(InputKey(.max), client: other) },
                { h.client.secureInput = true; h.session.protectionChanged(); h.client.secureInput = false }
            ]
            for interrupt in interruptions {
                try await h.confirm(question.0, question.1); try await interrupt(); try await h.confirm("kaitou", "回答")
                #expect(await counted(store, answer) == before)
            }
            try await h.teach(question, ("kaitou", "回答"), times: 1); #expect(await counted(store, answer) == before + 1)
        }
    }
    @Test func aClickElsewhereForgetsTheContext() async throws {
        try await withTestStore { store, _ in
            let client = DocumentClient(), session = InputSession(composer: RomanComposer(), engine: FixedEngine(), store: store, presenter: TestPresenter(), automaticSuggestionsEnabled: { false }, liveDelay: .milliseconds(1))
            session.activate(client)
            @MainActor func confirm(_ letters: String) async {
                for key in letters.map({ InputKey(0, text: String($0)) }) + [InputKey(49)] { _ = session.handle(key, client: client) }
                await session.waitForIdle(); _ = session.handle(InputKey(36), client: client); await session.waitForIdle()
            }
            await confirm(question.0); client.selection = NSRange(location: 0, length: 0); await confirm("kaitou")
            let answer = try pair("質問に", "かいとう", "解答"); #expect(await total(store) == 0)
            await confirm(question.0); await confirm("kaitou"); #expect(await counted(store, answer) == 1)
        }
    }
    @Test func protectedAndExcludedInputIsNeitherKeptNorUsed() async throws {
        try await withTestStore { store, url in
            let h = Fixture(store); h.client.secureInput = true; try await h.teach(question, ("kaitou", "回答"), times: 3); #expect(await total(store) == 0)
            // Typed there, confirmed after the protection ended.
            for letter in question.0 { _ = h.session.handle(InputKey(0, text: String(letter)), client: h.client) }
            h.client.secureInput = false; await h.press(49); await h.press(36); try await h.confirm("kaitou", "回答"); #expect(await total(store) == 0)
            try await h.teach(question, ("kaitou", "回答"), times: 3)
            try await store.setLearning(enabled: true, applications: ["other"], everywhere: false, useSaved: true)
            let answer = try pair("質問に", "かいとう", "回答"), known = await counted(store, answer); #expect(known == 3)
            try await h.teach(question, ("kaitou", "回答"), times: 1); #expect(await counted(store, answer) == known)
            let allowed = [await store.learns(from: "test.allowed"), await store.learns(from: "other"), await store.learns(from: nil)]; #expect(allowed == [false, true, false])
            // Only the counted words are in the file, never the sentence.
            let files = try FileManager.default.contentsOfDirectory(at: url.deletingLastPathComponent(), includingPropertiesForKeys: nil).map { try Data(contentsOf: $0) }
            #expect(files.allSatisfy { $0.range(of: Data("質問に回答".utf8)) == nil })
        }
    }
    @Test func undoingAndDeletingLeaveNothingBehind() async throws {
        try await withTestStore { store, url in
            let answer = try pair("質問に", "かいとう", "回答"), thaw = try pair("質問に", "かいとう", "解凍")
            try await store.recordConfirmation(answer.key, passedOver: [], pairs: [answer], application: "a", secure: false)
            try await store.recordConfirmation(answer.key, passedOver: [], pairs: [answer], application: "a", secure: false)
            try await store.recordConfirmation(thaw.key, passedOver: [], pairs: [thaw], application: "a", secure: false)
            #expect(await counted(store, answer) == 1); #expect(await counted(store, thaw) == 1)
            try await store.withdrawConfirmations([thaw.key]); #expect(await counted(store, answer) == 2); #expect(await counted(store, thaw) == 0)
            let again = try SQLiteStore(url: url); #expect(await counted(again, answer) == 2); #expect(await total(again) == 1); await again.close()
            // As the word itself, and as what came before another.
            for forgotten in [answer.key, try key("しつもんに", "質問に"), try key("このしつもんにかいとう", "この質問に回答")] {
                try await store.recordConfirmation(answer.key, passedOver: [], pairs: [answer], application: "a", secure: false)
                try await store.resetStatistics(key: forgotten); #expect(await total(store) == 0)
            }
            try await store.recordConfirmation(answer.key, passedOver: [], pairs: [answer], application: "a", secure: false)
            try await store.resetStatistics(key: nil); #expect(await total(store) == 0)
            let reopened = try SQLiteStore(url: url); #expect(await total(reopened) == 0); await reopened.close()
        }
    }
    @Test func takingBackAConfirmationCountsOnce() async throws {
        try await withTestStore { store, _ in
            let client = DocumentClient(), session = InputSession(composer: RomanComposer(), engine: FixedEngine(), store: store, presenter: TestPresenter(), automaticSuggestionsEnabled: { false }, liveDelay: .milliseconds(1))
            session.activate(client)
            @MainActor func press(_ key: InputKey) async { _ = session.handle(key, client: client); await session.waitForIdle() }
            for word in [question.0, "kaitou"] { for letter in word { await press(InputKey(0, text: String(letter))) }; await press(InputKey(49)); await press(InputKey(36)) }
            let first = try pair("質問に", "かいとう", "解答"), second = try pair("質問に", "かいとう", "回答"); #expect(await counted(store, first) == 1)
            await press(InputKey(51, modifiers: .control)); await press(InputKey(49)); await press(InputKey(36))
            let contexts = await store.snapshot().contexts
            #expect(contexts[first] == 0 && contexts[second] == 1 && contexts.count == 1)
        }
    }
    @Test func oldAndSurplusPairsGiveWay() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString), url = directory.appendingPathComponent("test.sqlite3")
        defer { try? FileManager.default.removeItem(at: directory) }
        let start = Date(timeIntervalSince1970: 1_800_000_000), word = try key("かいとう", "回答")
        func open(_ days: Double) throws -> SQLiteStore { try SQLiteStore(url: url, contextLimit: 50, now: { start.addingTimeInterval(days * 86_400) }) }
        let store = try open(0)
        for index in 0..<50 { try await store.recordConfirmation(word, passedOver: [], pairs: [PhrasePair(previous: "前の\(index)番", key: word)], application: "a", secure: false) }
        #expect(await total(store) == 50); await store.close()
        let later = try open(100); let newest = PhrasePair(previous: "新しい語", key: word)
        try await later.recordConfirmation(word, passedOver: [], pairs: [newest], application: "a", secure: false)
        let kept = await later.snapshot(); #expect(kept.contexts.count == 45 && kept.contexts[newest] == 1 && kept.statistics[word]?.positiveCount == 51); await later.close()
        let last = try open(Double(SQLiteStore.contextDays) + 10); #expect(await total(last) == 1); await last.close()
    }
    @Test func aFullHistoryCostsLittleTime() async throws {
        var policy = PolicySnapshot()
        for index in 0..<20_000 { _ = policy.contexts.add(try pair("前の\(index % 5_000)番", "よみ\(index)", "語")) }
        let words = try (0..<8).map { try key("よみ\($0)", "語") }
        let candidates = try (0..<100).map { Candidate(key: try key("ながいよみ", "候補\($0)"), span: TextSpan(count: 5), engineRank: $0, phrases: words) }
        func fastest(_ previous: String?, _ policy: PolicySnapshot) -> Duration {
            (0..<30).map { _ in let start = ContinuousClock.now; _ = RankingPolicy.rank(candidates, snapshot: policy, after: previous); return ContinuousClock.now - start }.min()!
        }
        let extra = fastest("前の1番", policy) - fastest(nil, PolicySnapshot())
        print("context ranking adds", extra); #expect(extra < .milliseconds(2))
    }
    @Test func confirmingWithAFullHistoryStaysQuick() async throws {
        try await withTestStore { store, _ in
            let word = try key("かいとう", "回答"), clock = ContinuousClock()
            let many = try (0..<19_900).map { PhrasePair(previous: "前の\($0)番", key: try key("よみ\($0)", "語")) }
            // Compared with writing all of it on the same machine, as how fast a
            // busy one is says nothing about the work.
            let everything = try await clock.measure { try await store.recordConfirmation(word, passedOver: [], pairs: many, application: "a", secure: false) }
            var times: [Duration] = []
            for index in 0..<50 {
                times.append(try await clock.measure { try await store.recordConfirmation(word, passedOver: [], pairs: [PhrasePair(previous: "次の\(index)番", key: word)], application: "a", secure: false) })
            }
            let one = times.min()!
            print("context saving takes", one, "and everything", everything); #expect(one * 10 < everything); #expect(await total(store) == 19_950)
        }
    }
}
