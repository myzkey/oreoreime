import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import Session

private struct Addresses: AddressLookup {
    let table: [String: [String]]
    func addresses(postalCode: String) -> [String] { table[postalCode] ?? [] }
}
private let dataFile = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
    .deletingLastPathComponent().appendingPathComponent("Data/postal-codes.tsv")

@Suite("郵便番号から住所への変換") struct PostalCodeTests {
    @Test(arguments: [("1000001", "1000001"), ("100-0001", "1000001"), ("100ー0001", "1000001"), ("１００－０００１", "1000001"), ("0600000", "0600000")])
    func acceptedForms(reading: String, digits: String) { #expect(PostalCode.digits(of: reading) == digits) }
    @Test(arguments: ["", "100", "100-", "100-000", "10000012", "1000-001", "100-00011", "100/0001", "100000あ", "一〇〇〇〇〇一", "①②③④⑤⑥⑦", "٠١٢٣٤٥٦"])
    func otherReadingsAreNotPostalCodes(reading: String) { #expect(PostalCode.digits(of: reading) == nil) }

    @Test func realCodesFindTheirAddresses() throws {
        let table = try #require(PostalCodeTable(url: dataFile))
        for (code, expected) in [("1000001", ["東京都千代田区千代田"]), ("0600000", ["北海道札幌市中央区"]), ("1000301", ["東京都利島村"]),
                                 ("5220317", ["滋賀県犬上郡多賀町一円"]), ("9806101", ["宮城県仙台市青葉区中央アエル1階"]),
                                 ("4411324", ["愛知県新城市井道", "愛知県新城市奥井道", "愛知県新城市内井道"]), ("4980000", ["愛知県弥富市", "三重県桑名郡木曽岬町"])] {
            #expect(table.addresses(postalCode: code) == expected, "\(code)")
        }
        for code in ["0000000", "9999999", "1000000000", "", "100000"] { #expect(table.addresses(postalCode: code).isEmpty) }
    }
    @Test func theTableIsSortedAndHoldsOnlyAddresses() throws {
        let lines = try String(contentsOf: dataFile, encoding: .utf8).split(separator: "\n").map { $0.split(separator: "\t", omittingEmptySubsequences: false) }
        let codes = lines.map { String($0[0]) }, table = try #require(PostalCodeTable(url: dataFile))
        #expect(codes.count > 100_000 && zip(codes, codes.dropFirst()).allSatisfy(<))
        #expect(lines.allSatisfy { line in line.count > 1 && line.dropFirst().allSatisfy { address in
            address.prefix(4).contains { "都道府県".contains($0) } && !address.contains("場合") && !address.contains { "（）〜、「」".contains($0) }
        } })
        for index in [0, 1, codes.count / 3, codes.count - 2, codes.count - 1] {
            #expect(table.addresses(postalCode: codes[index]) == lines[index].dropFirst().map(String.init))
        }
    }
    @Test func aMissingOrDamagedFileOffersNothing() throws {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("oreoreime-postal-\(UUID()).tsv")
        #expect(PostalCodeTable(url: file) == nil)
        defer { try? FileManager.default.removeItem(at: file) }
        for text in ["\n", "\n\n\n", "123", "1000001", "abc\tdef\n1\t2"] {
            try Data(text.utf8).write(to: file)
            #expect(try #require(PostalCodeTable(url: file)).addresses(postalCode: "1000001").isEmpty)
        }
    }
    @Test func addressesFollowTheNumberItself() async throws {
        let lookup = Addresses(table: ["1000001": ["東京都千代田区千代田"], "4980000": ["愛知県弥富市", "三重県桑名郡木曽岬町"]])
        func convert(_ reading: String, _ policy: PolicySnapshot = PolicySnapshot()) async throws -> [String] {
            let engine = ScriptedEngine([try [reading, "候補"].enumerated().map { try testCandidate($1, reading: reading, rank: $0) }])
            return try await ConversionService(engine: engine, store: MemoryPolicyStore(policy), addresses: lookup).convert(reading).candidates.map(\.key.surface)
        }
        #expect(try await convert("1000001") == ["1000001", "東京都千代田区千代田", "1,000,001", "100万1", "百万一", "候補"])
        #expect(try await convert("498ー0000") == ["498ー0000", "愛知県弥富市", "三重県桑名郡木曽岬町", "候補"])
        #expect(try await convert("1000002") == ["1000002", "1,000,002", "100万2", "百万二", "候補"])
        let key = try testKey("愛知県弥富市", reading: "4980000")
        #expect(try await convert("4980000", PolicySnapshot(rules: [key: CandidateRule(key: key, kind: .block)])) == ["4980000", "三重県桑名郡木曽岬町", "4,980,000", "498万", "四百九十八万", "候補"])
    }
    @Test func addressesAreNotLearned() throws {
        #expect(try testKey("東京都千代田区千代田", reading: "100ー0001").isMomentary)
        for (reading, surface) in [("1000001", "1000001"), ("とうきょうと", "東京都")] { #expect(try !testKey(surface, reading: reading).isMomentary) }
    }
    @MainActor @Test func typedDigitsBecomeAnAddress() async throws {
        let engine = ScriptedEngine([[try testCandidate("100-0001", reading: "100ー0001")]]), store = SessionStore(), client = TestClient()
        let session = InputSession(composer: RomanComposer(), engine: engine, store: store, presenter: TestPresenter(),
                                   addresses: Addresses(table: ["1000001": ["東京都千代田区千代田"]]))
        func press(_ code: UInt16, _ text: String? = nil) { _ = session.handle(InputKey(code, text: text), client: client) }
        for character in "100-0001" { press(0, String(character)) }
        press(49); await session.waitForIdle(); press(125)
        #expect(client.marked.last?.text == "東京都千代田区千代田")
        press(36); await session.waitForIdle()
        #expect(client.inserted == ["東京都千代田区千代田"]); #expect(await store.confirmations.isEmpty)
    }
}
