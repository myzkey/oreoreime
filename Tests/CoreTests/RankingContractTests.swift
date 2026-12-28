import Testing
import Domain

@Suite("候補ルール・順位の契約") struct RankingContractTests {
    @Test(arguments: [RuleKind.boost, .demote], [1, 2, 3])
    func manualLevelsHaveDistinctStrength(kind: RuleKind, weight: Int) throws {
        let first = try testCandidate("基準"), rank6 = try testCandidate("順位6", rank: 6), rank12 = try testCandidate("順位12", rank: 12)
        for (other, threshold) in [(rank6, 2), (rank12, 3)] {
            let key = kind == .boost ? other.key : first.key
            let rule = try CandidateRule(key: key, kind: kind, weight: weight)
            let ranked = RankingPolicy.rank([first, other], snapshot: PolicySnapshot(rules: [key: rule]))
            #expect(ranked.first == (weight >= threshold ? other : first))
        }
    }
    @Test(arguments: [RuleKind.boost, .demote]) func disabledManualRuleHasNoEffect(kind: RuleKind) throws {
        let first = try testCandidate("基準"), other = try testCandidate("次点", rank: 1)
        let key = kind == .boost ? other.key : first.key
        let rule = try CandidateRule(key: key, kind: kind, weight: 3, enabled: false)
        #expect(RankingPolicy.rank([other, first], snapshot: PolicySnapshot(rules: [key: rule])) == [first, other])
    }
    @Test func learningSaturationAndSmallCountsCrossExpectedBoundaries() throws {
        let first = try testCandidate("基準"), rank5 = try testCandidate("順位5", rank: 5), rank6 = try testCandidate("順位6", rank: 6)
        for (other, positiveWins, negativeWins) in [(rank5, true, true), (rank6, true, false)] {
            let positive = CandidateStatistics(key: other.key, positiveCount: 1_000_000)
            let negative = CandidateStatistics(key: first.key, negativeCount: 1_000_000)
            #expect(RankingPolicy.rank([first, other], snapshot: PolicySnapshot(statistics: [other.key: positive])).first == (positiveWins ? other : first))
            #expect(RankingPolicy.rank([first, other], snapshot: PolicySnapshot(statistics: [first.key: negative])).first == (negativeWins ? other : first))
        }
        let near = try testCandidate("次点", rank: 1)
        for (count, wins) in [(0, false), (1, false), (4, true)] {
            let stat = CandidateStatistics(key: near.key, positiveCount: count)
            #expect(RankingPolicy.rank([first, near], snapshot: PolicySnapshot(statistics: [near.key: stat])).first == (wins ? near : first))
        }
        let negative = CandidateStatistics(key: first.key, negativeCount: 1)
        #expect(RankingPolicy.rank([first, near], snapshot: PolicySnapshot(statistics: [first.key: negative])).first == near)
    }
    @Test(arguments: RuleKind.allCases, [-1, 0, 1, 2, 3, 4])
    func validatesRuleWeight(kind: RuleKind, weight: Int) throws {
        let key = try testKey("組織")
        let valid = (kind == .block || kind == .pin) ? weight == 0 : (1...3).contains(weight)
        if valid { #expect(try CandidateRule(key: key, kind: kind, weight: weight).weight == weight) }
        else { #expect(throws: ValidationError.self) { try CandidateRule(key: key, kind: kind, weight: weight) } }
    }

    @Test func blockIsExactInBothReadingAndSurfaceAndCanBeDisabled() throws {
        let blocked = try testCandidate("姐式"), otherReading = try testCandidate("姐式", reading: "べつ")
        let longer = try testCandidate("姐式の構成")
        var rule = try CandidateRule(key: blocked.key, kind: .block)
        #expect(RankingPolicy.rank([blocked, otherReading, longer], snapshot: PolicySnapshot(rules: [rule.key: rule])).count == 2)
        rule.enabled = false
        #expect(RankingPolicy.rank([blocked], snapshot: PolicySnapshot(rules: [rule.key: rule])) == [blocked])
    }

    @Test(arguments: [1, 2, 3]) func manualWeightsChangeOrder(weight: Int) throws {
        let first = try testCandidate("基準"), low = try testCandidate("調整", rank: 1)
        let boost = try CandidateRule(key: low.key, kind: .boost, weight: weight)
        #expect(RankingPolicy.rank([first, low], snapshot: PolicySnapshot(rules: [low.key: boost])).first == low)
        let demote = try CandidateRule(key: first.key, kind: .demote, weight: weight)
        #expect(RankingPolicy.rank([first, low], snapshot: PolicySnapshot(rules: [first.key: demote])).first == low)
    }

    @Test func pinTierDominatesLearningAndDisabledPinHasNoEffect() throws {
        let first = try testCandidate("通常"), pinned = try testCandidate("固定", rank: 99)
        var rule = try CandidateRule(key: pinned.key, kind: .pin)
        let stats = [first.key: CandidateStatistics(key: first.key, positiveCount: 1_000_000)]
        #expect(RankingPolicy.rank([first, pinned], snapshot: PolicySnapshot(rules: [rule.key: rule], statistics: stats)).first == pinned)
        rule.enabled = false
        #expect(RankingPolicy.rank([first, pinned], snapshot: PolicySnapshot(rules: [rule.key: rule], statistics: stats)).first == first)
    }

    @Test func learningCanBeIgnoredAndCannotGrowWithoutBound() throws {
        let first = try testCandidate("通常"), near = try testCandidate("学習", rank: 1), far = try testCandidate("遠方", rank: 99)
        let stats = Dictionary(uniqueKeysWithValues: [near, far].map { ($0.key, CandidateStatistics(key: $0.key, positiveCount: 1_000_000)) })
        #expect(RankingPolicy.rank([first, near], snapshot: PolicySnapshot(statistics: stats)).first == near)
        #expect(RankingPolicy.rank([first, near], snapshot: PolicySnapshot(statistics: stats, useLearning: false)).first == first)
        #expect(RankingPolicy.rank([first, far], snapshot: PolicySnapshot(statistics: stats)).first == far)
        let demote = try CandidateRule(key: far.key, kind: .demote, weight: 3)
        #expect(RankingPolicy.rank([first, far], snapshot: PolicySnapshot(rules: [far.key: demote], statistics: stats)).first == first)
        let negative = [first.key: CandidateStatistics(key: first.key, negativeCount: 1_000_000)]
        #expect(RankingPolicy.rank([first, near], snapshot: PolicySnapshot(statistics: negative)).first == near)
        #expect(RankingPolicy.rank([first, far], snapshot: PolicySnapshot(statistics: negative)).first == first)
    }

    @Test func engineDuplicateWinsDictionaryRegardlessOfInputOrder() throws {
        let engine = try testCandidate("組織", rank: 2)
        let dictionary = try testCandidate("組織", rank: 100, dictionary: true)
        #expect(RankingPolicy.rank([engine, dictionary], snapshot: PolicySnapshot()) == [engine])
        #expect(RankingPolicy.rank([dictionary, engine], snapshot: PolicySnapshot()) == [engine])
    }

    @Test func dictionaryBaseAndStableTiesRespectDifferentSpans() throws {
        let first = try testCandidate("通常"), second = try testCandidate("次点", rank: 1)
        let dictionary = try testCandidate("辞書", rank: 100, dictionary: true)
        #expect(RankingPolicy.rank([second, dictionary, first], snapshot: PolicySnapshot()) == [first, dictionary, second])
        let pool = try [testCandidate("組織", start: 1), testCandidate("組織", count: 2), testCandidate("組織"), testCandidate("阻止機")]
        let expected = RankingPolicy.rank(pool, snapshot: PolicySnapshot())
        for shift in pool.indices {
            let rotated = Array(pool[shift...]) + Array(pool[..<shift])
            #expect(RankingPolicy.rank(rotated.reversed(), snapshot: PolicySnapshot()) == expected)
        }
        #expect(expected.count == pool.count)
        #expect(expected.filter { $0.key.surface == "組織" }.map(\.span) == [TextSpan(count: 2), TextSpan(count: 3), TextSpan(start: 1, count: 3)])
        #expect(RankingPolicy.rank([], snapshot: PolicySnapshot()).isEmpty)
    }
}
