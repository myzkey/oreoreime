import Foundation
import Testing
import Domain
import Application

@Suite("ユーザ辞書の言葉の印") struct RegisteredCandidateTests {
    private func convert(_ reading: String, engine: [Candidate], dictionary: [DictionaryEntry], personal: PersonalData = .all) async throws -> [Candidate] {
        let store = MemoryPolicyStore(PolicySnapshot(dictionary: dictionary))
        return try await ConversionService(engine: ScriptedEngine([engine]), store: store, personal: personal).convert(reading).candidates
    }

    @Test func onlyRegisteredWordsAreMarked() async throws {
        let entry = DictionaryEntry(key: try testKey("祖式"), annotation: "社内の用語")
        let shown = try await convert("そしき", engine: [try testCandidate("組織"), try testCandidate("素敷", rank: 1)], dictionary: [entry])
        #expect(shown.first { $0.key == entry.key }?.registration == "社内の用語")
        #expect(shown.filter { $0.key != entry.key }.allSatisfy { !$0.isRegistered })
    }

    /// The engine's own candidate wins the merge, but the word is still the user's.
    @Test func aWordTheEngineAlsoKnowsIsMarked() async throws {
        let entry = DictionaryEntry(key: try testKey("組織"))
        let shown = try await convert("そしき", engine: [try testCandidate("組織"), try testCandidate("素敷", rank: 1)], dictionary: [entry])
        let word = try #require(shown.first { $0.key == entry.key })
        #expect(!word.isDictionary && word.registration == "")
        #expect(shown.count(where: \.isRegistered) == 1)
    }

    @Test func theSameSurfaceUnderAnotherReadingIsNotMarked() async throws {
        let entry = DictionaryEntry(key: try testKey("組織", reading: "くみおり"))
        let shown = try await convert("そしき", engine: [try testCandidate("組織")], dictionary: [entry])
        #expect(shown.map(\.key.surface) == ["組織"] && !shown[0].isRegistered)
    }

    @Test func nothingIsMarkedWhereTheDictionaryIsNotUsed() async throws {
        let entry = DictionaryEntry(key: try testKey("組織"))
        for personal in [PersonalData.none, .withoutHistory(dictionary: false)] {
            let shown = try await convert("そしき", engine: [try testCandidate("組織")], dictionary: [entry], personal: personal)
            #expect(shown.map(\.key.surface) == ["組織"] && !shown[0].isRegistered)
        }
        let allowed = try await convert("そしき", engine: [try testCandidate("組織")], dictionary: [entry], personal: .withoutHistory(dictionary: true))
        #expect(allowed.first?.isRegistered == true)
    }

    @Test func suggestionsKeepTheMark() async throws {
        let entry = DictionaryEntry(key: try testKey("祖式"))
        let snapshot = PolicySnapshot(dictionary: [entry])
        let shown = try await convert("そしき", engine: [try testCandidate("組織")], dictionary: [entry])
        #expect(ConversionService.suggestions(shown, snapshot: snapshot).filter(\.isRegistered).map(\.key) == [entry.key])
    }

    @Test func markingKeepsEverythingElse() throws {
        let candidate = Candidate(key: try testKey("組織"), span: TextSpan(start: 1, count: 3), engineRank: 4, isDictionary: true,
                                  phrases: [try testKey("組織")], detail: "説明", doubted: true)
        let marked = candidate.registered("注釈")
        #expect(marked.id == candidate.id && marked.engineRank == 4 && marked.isDictionary && marked.phrases == candidate.phrases
                && marked.detail == "説明" && marked.doubted && marked.registration == "注釈")
        #expect(marked != candidate && !candidate.isRegistered)
    }

    @Test func theMarkCanBeTurnedOffAndIsBackedUp() {
        let preferences = UserDefaults(suiteName: "registered-\(UUID())")!
        #expect(CandidateAppearance(preferences: preferences).marksRegistered)
        preferences.set(false, forKey: CandidateAppearance.marksRegisteredKey)
        #expect(!CandidateAppearance(preferences: preferences).marksRegistered)
        #expect(Preferences.all.contains { $0.key == Preferences.panelMarksRegistered.key && $0.isBackedUp })
    }
}
