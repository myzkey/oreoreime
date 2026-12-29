import Foundation
import Testing
import Domain
import Application
@testable import Session

@Suite("学習した語だけのライブ変換", .timeLimit(.minutes(1))) @MainActor struct LearnedLiveConversionTests {
    private func fixture(chosen: [(String, Int)], suggestions: Bool = false, engine: (any ConversionEngine)? = nil,
                         delay: Duration = .milliseconds(1)) async throws -> SessionFixture {
        let h = try SessionFixture(engine: engine, automaticSuggestionsEnabled: { suggestions }, learnedLive: true, liveDelay: delay)
        await h.store.learn(try chosen.map { CandidateStatistics(key: try testKey($0.0), positiveCount: $0.1) })
        return h
    }

    @Test(arguments: [false, true]) func settledWordAppearsAndReturnConfirmsIt(suggestions: Bool) async throws {
        let h = try await fixture(chosen: [("候補1", 2)], suggestions: suggestions)
        h.type("soshiki"); await h.session.waitForIdle()
        #expect(h.client.marked.last?.text == "候補1")
        h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補1"])
        #expect(await h.store.confirmations.map(\.key.surface) == ["候補1"])
    }

    @Test(arguments: [[("候補1", 1)], [("候補1", 5), ("候補2", 1)], [], [("候補9", 2)]])
    func uncertainReadingsStayKana(chosen: [(String, Int)]) async throws {
        // The last case is learned but another candidate still leads the list.
        let h = try await fixture(chosen: chosen)
        h.type("soshiki"); await h.session.waitForIdle()
        #expect(h.client.marked.last?.text == "そしき")
        h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["そしき"])
        #expect(await h.store.confirmations.isEmpty)
    }

    @Test func otherReadingsNeverReachTheEngineWithoutSuggestions() async throws {
        let engine = BarrierEngine(), h = try await fixture(chosen: [], engine: engine)
        h.type("soshiki"); await h.session.waitForIdle()
        #expect(await engine.calls.isEmpty)
    }

    @Test func typingOnReturnsToKanaAtOnce() async throws {
        let h = try await fixture(chosen: [("候補1", 2)])
        h.type("soshiki"); await h.session.waitForIdle()
        h.type("n"); #expect(h.client.marked.last?.text == "そしきn")
        h.type("i"); await h.session.waitForIdle()
        #expect(h.client.marked.last?.text == "そしきに")
    }

    @Test func returnBeforeThePauseConfirmsWhatIsShown() async throws {
        let h = try await fixture(chosen: [("候補1", 2)], delay: .milliseconds(80))
        h.type("soshiki"); h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["そしき"] && h.client.marked.allSatisfy { $0.text != "候補1" })
        // Kana confirmed in a hurry says nothing about the learned word.
        #expect(await h.store.confirmations.isEmpty)
    }

    @Test(arguments: [false, true]) func decliningIsRememberedOnlyWhenTheKanaIsConfirmed(suggestions: Bool) async throws {
        let h = try await fixture(chosen: [("候補1", 2)], suggestions: suggestions)
        h.type("soshiki"); await h.session.waitForIdle()
        h.press(53); await h.session.waitForIdle()
        #expect(h.client.marked.last?.text == "そしき")
        h.press(53); await h.session.waitForIdle()
        #expect(await h.store.confirmations.isEmpty && h.client.inserted.isEmpty)
        h.type("soshiki"); await h.session.waitForIdle()
        h.press(53); h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["そしき"])
        #expect(await h.store.confirmations.map(\.key.surface) == ["そしき"])
    }

    @Test func settledChoiceExcludesShortReadingsEmojiBlocksAndDisabledLearning() throws {
        func choice(_ surface: String, _ reading: String = "そしき", rules: [RuleKind] = [], use: Bool = true) throws -> CandidateKey? {
            let key = try testKey(surface, reading: reading)
            let rules = Dictionary(uniqueKeysWithValues: try rules.map { (key, try CandidateRule(key: key, kind: $0)) })
            return PolicySnapshot(rules: rules, statistics: [key: CandidateStatistics(key: key, positiveCount: 9)], useLearning: use)
                .settledChoice(for: reading)
        }
        #expect(try choice("組織") != nil)
        #expect(try choice("回", "かい") == nil && choice("😀", "えもじ") == nil)
        #expect(try choice("組織", rules: [.block]) == nil && choice("組織", use: false) == nil)
    }

    @Test func preferenceKeepsAnEarlierChoiceAndOtherwiseLearns() throws {
        let name = "test.live.\(UUID().uuidString)", preferences = try #require(UserDefaults(suiteName: name))
        defer { preferences.removePersistentDomain(forName: name) }
        #expect(LiveConversionMode(preferences: preferences) == .learned)
        preferences.set(false, forKey: LiveConversionMode.earlierKey); #expect(LiveConversionMode(preferences: preferences) == .off)
        preferences.set(true, forKey: LiveConversionMode.earlierKey); #expect(LiveConversionMode(preferences: preferences) == .always)
        preferences.set("learned", forKey: LiveConversionMode.key); #expect(LiveConversionMode(preferences: preferences) == .learned)
        preferences.set("unknown", forKey: LiveConversionMode.key); #expect(LiveConversionMode(preferences: preferences) == .always)
    }
}
