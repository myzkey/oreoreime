import Foundation
import Testing
import Domain

/// Packages/IMEQuality normalizes readings itself, and is tested with the same cases.
@Test func readingsAreNormalizedAsTheQualityToolExpects() throws {
    let file = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Fixtures/reading-normalization.json")
    let cases = try JSONDecoder().decode([[String]].self, from: Data(contentsOf: file))
    #expect(cases.count >= 30)
    for pair in cases {
        // Compared by scalars: Swift takes composed and decomposed text as equal.
        #expect(try Array(CandidateKey(reading: pair[0], surface: "x").reading.unicodeScalars) == Array(pair[1].unicodeScalars), "\(pair[0])")
    }
}
