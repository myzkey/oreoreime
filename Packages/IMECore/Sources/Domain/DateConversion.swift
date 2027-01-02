import Foundation

/// The time candidates are made for. Injected so that tests can stop the clock.
public struct LocalClock: Sendable {
    public let now: @Sendable () -> Date
    public let timeZone: @Sendable () -> TimeZone
    public init(now: @escaping @Sendable () -> Date = { Date() }, timeZone: @escaping @Sendable () -> TimeZone = { .autoupdatingCurrent }) {
        self.now = now; self.timeZone = timeZone
    }
    public static let system = LocalClock()
}

/// Dates and times for words such as 「きょう」. Only a whole reading counts.
public enum DateConversion {
    private enum Word { case day(Int), month(Int), year(Int), time, weekday }
    private static let words: [String: Word] = [
        "きょう": .day(0), "ほんじつ": .day(0), "ひづけ": .day(0),
        "あした": .day(1), "あす": .day(1), "みょうにち": .day(1), "あさって": .day(2), "みょうごにち": .day(2),
        "きのう": .day(-1), "さくじつ": .day(-1), "おととい": .day(-2), "いっさくじつ": .day(-2),
        "こんげつ": .month(0), "らいげつ": .month(1), "さらいげつ": .month(2), "せんげつ": .month(-1), "せんせんげつ": .month(-2),
        "ことし": .year(0), "ほんねん": .year(0), "らいねん": .year(1), "みょうねん": .year(1), "さらいねん": .year(2),
        "きょねん": .year(-1), "さくねん": .year(-1), "おととし": .year(-2), "いっさくねん": .year(-2),
        "いま": .time, "げんざい": .time, "じこく": .time, "ようび": .weekday
    ]
    private static let eras: [(name: String, year: Int, month: Int, day: Int)] = [
        ("令和", 2019, 5, 1), ("平成", 1989, 1, 8), ("昭和", 1926, 12, 25), ("大正", 1912, 7, 30), ("明治", 1873, 1, 1)
    ]

    public static func candidates(for reading: String, clock: LocalClock = .system) -> [String] {
        guard let word = words[reading] else { return [] }
        // The device may use another calendar, but these are written in Gregorian years.
        var calendar = Calendar(identifier: .gregorian); calendar.timeZone = clock.timeZone()
        let now = clock.now(), today = calendar.dateComponents([.year, .month, .day, .hour, .minute], from: now)
        guard let year = today.year, let month = today.month, let hour = today.hour, let minute = today.minute else { return [] }
        switch word {
        case .day(let offset):
            guard let date = calendar.date(byAdding: .day, value: offset, to: now) else { return [] }
            return days(calendar.dateComponents([.year, .month, .day, .weekday], from: date))
        case .month(let offset):
            // Count from the first: a month after the 31st is still one month.
            let index = year * 12 + month - 1 + offset, y = index / 12, m = index % 12 + 1
            return ["\(y)年\(m)月", "\(m)月", "\(y)/\(two(m))"] + eraYears(y, from: (m, 28), through: (m, 28)).map { "\($0)\(m)月" }
        case .year(let offset):
            let y = year + offset
            return ["\(y)年"] + eraYears(y, from: (1, 1), through: (12, 31)) + ["\(y)"]
        case .time:
            let half = hour < 12 ? "午前" : "午後"
            let clockTime = "\(two(hour)):\(two(minute))"
            return [clockTime, "\(hour)時\(minute)分", "\(half)\(hour % 12)時\(minute)分", "\(year)/\(two(month))/\(two(today.day ?? 1)) \(clockTime)"]
        case .weekday:
            guard let name = weekday(calendar.component(.weekday, from: now)) else { return [] }
            return ["\(name)曜日", "（\(name)）"]
        }
    }
    private static func days(_ date: DateComponents) -> [String] {
        guard let year = date.year, let month = date.month, let day = date.day, let number = date.weekday, let name = weekday(number) else { return [] }
        let long = "\(month)月\(day)日"
        return ["\(year)/\(two(month))/\(two(day))", "\(year)年\(long)", "\(long)（\(name)）"]
            + eraYears(year, from: (month, day), through: (month, day)).map { $0 + long }
            + ["\(name)曜日", "\(year)-\(two(month))-\(two(day))", long, "\(month)/\(day)"]
    }
    /// The Japanese years in use between two days of a year, newest first.
    private static func eraYears(_ year: Int, from first: (Int, Int), through last: (Int, Int)) -> [String] {
        var result: [String] = []
        for era in eras where (era.year, era.month, era.day) <= (year, last.0, last.1) {
            result.append(era.name + (year == era.year ? "元年" : "\(year - era.year + 1)年"))
            if (era.year, era.month, era.day) <= (year, first.0, first.1) { break }
        }
        return result
    }
    private static func two(_ value: Int) -> String { value < 10 ? "0\(value)" : "\(value)" }
    private static func weekday(_ number: Int) -> String? {
        let names = ["日", "月", "火", "水", "木", "金", "土"]
        return names.indices.contains(number - 1) ? names[number - 1] : nil
    }
    /// Whether a spelling was made from the time, whatever that was.
    static func made(_ surface: String, for reading: String) -> Bool {
        words[reading] != nil && (surface.contains { $0.isASCII && $0.isNumber } || surface.contains("元年")
            || surface.count == 3 && (surface.hasSuffix("曜日") || surface.hasPrefix("（") && surface.hasSuffix("）")))
    }
}

public extension CandidateKey {
    /// Results and dates are right only now: learning them would offer
    /// yesterday's date for 「きょう」 tomorrow. Addresses are looked up each time,
    /// and the forms of a number are made from it each time.
    var isMomentary: Bool {
        Calculation.result(of: reading).map { $0 == surface || NumberFormat.grouped($0) == surface } == true
            || NumberFormat.made(surface, for: reading) || DateConversion.made(surface, for: reading) || PostalCode.made(surface, for: reading)
    }
}
