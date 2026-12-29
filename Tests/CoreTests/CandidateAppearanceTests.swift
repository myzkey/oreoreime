import Foundation
import Testing
import Domain

@Suite("候補パネルの見た目") struct CandidateAppearanceTests {
    @Test func missingAndInvalidPreferencesFallBackSafely() throws {
        let name = "oreoreime-appearance-test-\(UUID())"
        let preferences = try #require(UserDefaults(suiteName: name))
        defer { preferences.removePersistentDomain(forName: name) }
        #expect(CandidateAppearance(preferences: preferences) == CandidateAppearance(transparency: 1, animates: true))
        preferences.set(0.4, forKey: CandidateAppearance.transparencyKey)
        preferences.set(false, forKey: CandidateAppearance.animationKey)
        #expect(CandidateAppearance(preferences: preferences) == CandidateAppearance(transparency: 0.4, animates: false))
        #expect(!CandidateAppearance(preferences: preferences).horizontal)
        preferences.set(true, forKey: CandidateAppearance.horizontalKey)
        #expect(CandidateAppearance(preferences: preferences).horizontal)
        preferences.set("invalid", forKey: CandidateAppearance.transparencyKey)
        #expect(CandidateAppearance(preferences: preferences).transparency == 1)
    }
    @Test(arguments: [(-1, 0), (2, 1), (.nan, 1), (.infinity, 1), (0.5, 0.5)] as [(Double, Double)])
    func transparencyStaysInRange(value: Double, expected: Double) {
        #expect(CandidateAppearance(transparency: value).transparency == expected)
    }
}
