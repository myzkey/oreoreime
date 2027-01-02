import Foundation
import Testing
import Domain
import Application
@testable import Session

private struct Addresses: AddressLookup {
    func addresses(postalCode: String) -> [String] { postalCode == "1000001" ? ["東京都千代田区千代田"] : [] }
}

@Suite("数字の桁区切りと漢数字") struct NumberFormatTests {
    @Test(arguments: [
        ("1234567", ["1,234,567", "123万4567", "百二十三万四千五百六十七"]),
        ("1000", ["1,000", "千"]), ("9999", ["9,999", "九千九百九十九"]), ("10000", ["10,000", "1万", "一万"]),
        ("1000001", ["1,000,001", "100万1", "百万一"]), ("1100", ["1,100", "千百"]), ("2020", ["2,020", "二千二十"]),
        ("123456789", ["123,456,789", "1億2345万6789", "一億二千三百四十五万六千七百八十九"]),
        ("100000000", ["100,000,000", "1億", "一億"]), ("1000000000000", ["1,000,000,000,000", "1兆", "一兆"]),
        ("9999999999999999", ["9,999,999,999,999,999", "9999兆9999億9999万9999", "九千九百九十九兆九千九百九十九億九千九百九十九万九千九百九十九"]),
        ("10000000000000000", ["10,000,000,000,000,000"]),
        ("1234。5", ["1,234.5"]), ("1234.56", ["1,234.56"]), ("1234．5", ["1,234.5"]),
        ("ー5000", ["-5,000"]), ("-1234567", ["-1,234,567"]), ("ー1234。5", ["-1,234.5"]),
        ("１２３４５", ["１２，３４５", "１万２３４５", "一万二千三百四十五"]), ("－１２３４．５", ["－１，２３４．５"])
    ]) func formsOfANumber(reading: String, forms: [String]) {
        #expect(NumberFormat.candidates(for: reading) == forms)
    }
    @Test(arguments: [
        "", "1", "12", "123", "999", "ー123", "123。4", "0123", "01234567", "0000", "0600000", "090ー1234ー5678", "03ー1234ー5678",
        "100ー0001", "1234。", "。5", "1234。5。6", "12、345", "1,234", "1234あ", "あ1234", "1234５", "１２３4", "一二三四",
        "ーー1234", "+1234", "1234ー", "①②③④", "٠١٢٣٤", String(repeating: "9", count: 31), "1234." + String(repeating: "5", count: 16)
    ]) func othersHaveNoForms(reading: String) {
        #expect(NumberFormat.candidates(for: reading).isEmpty)
    }
    @Test func resultsOfACalculationAreGrouped() {
        #expect(NumberFormat.grouped("1408") == "1,408" && NumberFormat.grouped("-1500") == "-1,500" && NumberFormat.grouped("1234.5") == "1,234.5")
        for value in ["15", "999", "0.3", "-2", "3.3333333333"] { #expect(NumberFormat.grouped(value) == nil) }
    }

    private func convert(_ reading: String, addresses: (any AddressLookup)? = nil) async throws -> [String] {
        let engine = ScriptedEngine([try [reading, "候補"].enumerated().map { try testCandidate($1, reading: reading, rank: $0, count: reading.count) }])
        return try await ConversionService(engine: engine, store: MemoryPolicyStore(), addresses: addresses).convert(reading).candidates.map(\.key.surface)
    }
    @Test func theFormsFollowTheFiguresAsTyped() async throws {
        #expect(try await convert("1234567") == ["1234567", "1,234,567", "123万4567", "百二十三万四千五百六十七", "候補"])
        #expect(try await convert("1234。5") == ["1234。5", "1,234.5", "候補"])
        #expect(try await convert("0123") == ["0123", "候補"])
        #expect(try await convert("123") == ["123", "候補"])
    }
    @Test func addressesStayRightAfterAPostalCode() async throws {
        #expect(try await convert("1000001", addresses: Addresses()) == ["1000001", "東京都千代田区千代田", "1,000,001", "100万1", "百万一", "候補"])
        #expect(try await convert("100ー0001", addresses: Addresses()) == ["100ー0001", "東京都千代田区千代田", "候補"])
        #expect(try await convert("0600000", addresses: Addresses()) == ["0600000", "候補"])
    }
    @Test func aCalculationOffersItsResultWithCommas() async throws {
        #expect(try await convert("1280*1.1=") == ["1280*1.1=", "1408", "1,408", "候補"])
        #expect(try await convert("12+3=") == ["12+3=", "15", "候補"])
    }
    @Test func theFormsAreNotLearned() throws {
        for (reading, surface) in [("1234567", "1,234,567"), ("1234567", "123万4567"), ("1234567", "百二十三万四千五百六十七"), ("1234。5", "1,234.5"), ("1280*1.1=", "1,408")] {
            #expect(try testKey(surface, reading: reading).isMomentary, "\(surface)")
        }
        for (reading, surface) in [("1234567", "1234567"), ("0123", "0123"), ("せん", "千"), ("1234567", "1,234,568")] {
            #expect(try !testKey(surface, reading: reading).isMomentary, "\(surface)")
        }
    }
    @MainActor @Test func aFormIsInsertedOnlyWhenChosenAndNeverLearned() async throws {
        let h = try SessionFixture(engine: ScriptedEngine([[try testCandidate("1234567", reading: "1234567", count: 7)]]))
        await h.convert("1234567")
        #expect(h.presenter.candidates.map(\.key.surface) == ["1234567", "1,234,567", "123万4567", "百二十三万四千五百六十七"])
        h.press(49); h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["1,234,567"])
        #expect(await h.store.confirmations.isEmpty)
    }
}
