import Foundation
import Testing
import Domain
import Application
@testable import Session

private func clock(_ text: String, zone: String = "Asia/Tokyo") -> LocalClock {
    let zone = TimeZone(identifier: zone)!, formatter = DateFormatter()
    formatter.locale = Locale(identifier: "en_US_POSIX"); formatter.calendar = Calendar(identifier: .gregorian)
    formatter.timeZone = zone; formatter.dateFormat = "yyyy-MM-dd HH:mm:ss"
    let date = formatter.date(from: text)!
    return LocalClock(now: { date }, timeZone: { zone })
}

@Suite("日付と時刻の変換") struct DateConversionTests {
    @Test func everyFormatOfADay() {
        #expect(DateConversion.candidates(for: "きょう", clock: clock("2026-12-30 09:05:00")) == [
            "2026/12/30", "2026年12月30日", "12月30日（水）", "令和8年12月30日", "水曜日", "2026-12-30", "12月30日", "12/30"])
        #expect(DateConversion.candidates(for: "あした", clock: clock("2027-01-01 09:05:00")).first == "2027/01/02")
    }
    @Test(arguments: [
        ("2026-12-30 23:59:59", "きょう", "2026/12/30"), ("2026-12-31 00:00:00", "きょう", "2026/12/31"),
        ("2026-12-31 23:59:59", "あした", "2027/01/01"), ("2027-01-01 00:00:00", "きのう", "2026/12/31"),
        ("2028-02-28 12:00:00", "あした", "2028/02/29"), ("2027-02-28 12:00:00", "あした", "2027/03/01"),
        ("2028-03-01 12:00:00", "きのう", "2028/02/29"), ("2026-04-30 12:00:00", "あさって", "2026/05/02"),
        ("2027-01-01 12:00:00", "おととい", "2026/12/30"),
        ("2027-01-31 12:00:00", "らいげつ", "2027年2月"), ("2026-12-31 12:00:00", "らいげつ", "2027年1月"),
        ("2027-01-01 12:00:00", "せんげつ", "2026年12月"), ("2027-01-15 12:00:00", "せんせんげつ", "2026年11月"),
        ("2028-02-29 12:00:00", "らいねん", "2029年"), ("2026-01-01 00:00:00", "きょねん", "2025年")
    ]) func boundaries(now: String, reading: String, first: String) {
        #expect(DateConversion.candidates(for: reading, clock: clock(now)).first == first)
    }
    @Test(arguments: [
        ("2019-04-30 23:59:59", "きょう", "平成31年4月30日"), ("2019-05-01 00:00:00", "きょう", "令和元年5月1日"),
        ("2019-04-30 12:00:00", "あした", "令和元年5月1日"), ("2020-01-01 00:00:00", "きょう", "令和2年1月1日"),
        ("1989-01-07 12:00:00", "きょう", "昭和64年1月7日"), ("1989-01-08 00:00:00", "きょう", "平成元年1月8日"),
        ("2019-06-01 00:00:00", "こんげつ", "令和元年6月"), ("2019-05-01 00:00:00", "せんげつ", "平成31年4月")
    ]) func eras(now: String, reading: String, expected: String) {
        let found = DateConversion.candidates(for: reading, clock: clock(now))
        #expect(found.filter { $0.contains("年") && !$0.hasPrefix("1") && !$0.hasPrefix("2") } == [expected])
    }
    @Test func aYearWithTwoErasOffersBoth() {
        #expect(DateConversion.candidates(for: "ことし", clock: clock("2019-02-01 00:00:00")) == ["2019年", "令和元年", "平成31年", "2019"])
        #expect(DateConversion.candidates(for: "ことし", clock: clock("2026-02-01 00:00:00")) == ["2026年", "令和8年", "2026"])
    }
    @Test(arguments: [("00:00", "00:00", "0時0分", "午前0時0分"), ("09:05", "09:05", "9時5分", "午前9時5分"),
                      ("12:00", "12:00", "12時0分", "午後0時0分"), ("23:59", "23:59", "23時59分", "午後11時59分")])
    func times(now: String, digits: String, plain: String, half: String) {
        #expect(DateConversion.candidates(for: "いま", clock: clock("2026-12-30 \(now):00")) == [digits, plain, half, "2026/12/30 \(digits)"])
    }
    @Test func theLocalTimeZoneDecidesTheDay() {
        let now = clock("2026-12-31 08:00:00").now
        let newYork = LocalClock(now: now, timeZone: { TimeZone(identifier: "America/New_York")! })
        #expect(DateConversion.candidates(for: "きょう", clock: newYork).first == "2026/12/30")
    }
    @Test func onlyWholeWordsAreRecognised() {
        for reading in ["きょうは", "きょうと", "", "いまい", "ことしの", "キョウ"] { #expect(DateConversion.candidates(for: reading).isEmpty) }
    }
    private func service(_ policy: MemoryPolicyStore = MemoryPolicyStore()) throws -> ConversionService {
        let engine = ScriptedEngine([try (0..<12).map { try testCandidate("候補\($0)", reading: "きょう", rank: $0) }])
        return ConversionService(engine: engine, store: policy, clock: clock("2026-12-30 09:05:00"))
    }
    @Test func ordinaryCandidatesKeepTheirPlaces() async throws {
        let found = try await service().convert("きょう").candidates.map(\.key.surface)
        #expect(Array(found.prefix(4)) == ["候補0", "候補1", "候補2", "2026/12/30"])
        #expect(found.filter { $0.hasPrefix("候補") } == (0..<12).map { "候補\($0)" } && Set(found).count == found.count)
    }
    @Test func rulesApplyToDates() async throws {
        let store = MemoryPolicyStore()
        await store.setRule(try CandidateRule(key: testKey("2026/12/30", reading: "きょう"), kind: .block, weight: 0))
        await store.setRule(try CandidateRule(key: testKey("水曜日", reading: "きょう"), kind: .pin, weight: 0))
        let found = try await service(store).convert("きょう").candidates.map(\.key.surface)
        #expect(found.first == "水曜日" && !found.contains("2026/12/30") && found.filter { $0 == "水曜日" }.count == 1)
    }
    @Test func everyMadeSpellingIsMomentaryAndOrdinaryWordsAreNot() throws {
        for reading in ["きょう", "こんげつ", "ことし", "いま", "ようび"] {
            for now in ["2026-12-30 09:05:00", "2019-05-01 00:00:00"] {
                for surface in DateConversion.candidates(for: reading, clock: clock(now)) { #expect(try testKey(surface, reading: reading).isMomentary) }
            }
        }
        for (reading, surface) in [("きょう", "今日"), ("ようび", "曜日"), ("ことし", "今年"), ("いま", "居間"), ("そしき", "3")] {
            #expect(try !testKey(surface, reading: reading).isMomentary)
        }
    }
    @MainActor @Test func chosenDatesAreInsertedButNotLearned() async throws {
        let h = try SessionFixture(engine: ScriptedEngine([[try testCandidate("今日", reading: "きょう")]])); await h.convert("kyou")
        #expect(h.client.marked.last?.text == "今日")
        h.press(125); let date = h.client.marked.last?.text; h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == [try #require(date)] && date?.contains("/") == true)
        #expect(await h.store.confirmations.isEmpty)
    }
}
