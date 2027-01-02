import Foundation

/// Other ways of writing a number that was typed in figures: 「1234567」 as
/// 1,234,567, 123万4567 and 百二十三万四千五百六十七. Only a whole reading counts.
///
/// From four figures before the point, where a comma first separates anything.
/// Figures that begin with 0 are codes, such as 0123 or a phone number, and are
/// left as they are. 万 and kanji numerals are for whole numbers that are not
/// negative: 万 from 10000 on, where it first appears, and both only up to
/// 9999兆, past which 京 is hardly ever written. A number with a point or a sign
/// is only given its commas.
public enum NumberFormat {
    static let minimumDigits = 4, maximumDigits = 30, maximumFraction = 15
    /// Through 9999兆.
    static let maximumUnitDigits = 16
    private static let units = ["", "万", "億", "兆"]
    private static let numerals = Array("〇一二三四五六七八九")

    private struct Number {
        var negative: Bool, whole: [Int], fraction: [Int]?, wide: Bool
    }

    /// The forms that the reading may be written in, commas first; none when it
    /// is not a number of at least four figures.
    public static func candidates(for reading: String) -> [String] {
        guard let number = parse(reading) else { return [] }
        var result = [commas(number)]
        if !number.negative, number.fraction == nil, number.whole.count <= maximumUnitDigits {
            if number.whole.count > 4 { result.append(tenThousands(number)) }
            result.append(kanji(number.whole))
        }
        return result
    }
    /// 1408 as 1,408, for the result of a calculation; nil when no comma is needed.
    public static func grouped(_ value: String) -> String? {
        guard let number = parse(value), !number.wide else { return nil }
        return commas(number)
    }
    /// Whether a spelling is one of these forms of the reading.
    static func made(_ surface: String, for reading: String) -> Bool {
        candidates(for: reading).contains(surface)
    }

    /// Figures all of one width, with a sign and a point that roman input may
    /// have made 「ー」 and 「。」.
    private static func parse(_ reading: String) -> Number? {
        var characters = Array(reading)
        guard characters.count <= 1 + maximumDigits + 1 + maximumFraction else { return nil }
        let negative = characters.first.map { "-ー－−".contains($0) } ?? false
        if negative { characters.removeFirst() }
        guard let first = characters.first else { return nil }
        let wide = ("０"..."９").contains(first)
        func digit(_ character: Character) -> Int? {
            wide ? (("０"..."９").contains(character) ? character.wholeNumberValue : nil)
                 : (("0"..."9").contains(character) ? character.wholeNumberValue : nil)
        }
        var whole: [Int] = [], fraction: [Int]?
        for character in characters {
            if let value = digit(character) {
                if fraction == nil { whole.append(value) } else { fraction?.append(value) }
            } else if fraction == nil, !whole.isEmpty, ".。．".contains(character) {
                fraction = []
            } else { return nil }
        }
        guard (minimumDigits...maximumDigits).contains(whole.count), whole[0] != 0 else { return nil }
        if let fraction { guard (1...maximumFraction).contains(fraction.count) else { return nil } }
        return Number(negative: negative, whole: whole, fraction: fraction, wide: wide)
    }
    private static func figures(_ digits: some Sequence<Int>, wide: Bool) -> String {
        String(digits.map { wide ? Character(UnicodeScalar(0xFF10 + UInt32($0))!) : Character("\($0)") })
    }
    private static func commas(_ number: Number) -> String {
        var text = ""
        for (index, digit) in number.whole.enumerated() {
            if index > 0, (number.whole.count - index) % 3 == 0 { text += number.wide ? "，" : "," }
            text += figures([digit], wide: number.wide)
        }
        let sign = number.negative ? (number.wide ? "－" : "-") : ""
        let fraction = number.fraction.map { (number.wide ? "．" : ".") + figures($0, wide: number.wide) } ?? ""
        return sign + text + fraction
    }
    /// Groups of four from the right, the largest first; those that are 0 are left out.
    private static func groups(_ whole: [Int]) -> [(digits: [Int], unit: String)] {
        var result: [(digits: [Int], unit: String)] = [], end = whole.count, unit = 0
        while end > 0 {
            let start = max(0, end - 4), digits = Array(whole[start..<end].drop { $0 == 0 })
            if !digits.isEmpty { result.insert((digits, units[unit]), at: 0) }
            end = start; unit += 1
        }
        return result
    }
    private static func tenThousands(_ number: Number) -> String {
        groups(number.whole).map { figures($0.digits, wide: number.wide) + $0.unit }.joined()
    }
    /// 千, 百 and 十 without 一 before them, as they are written; 一万 with it.
    private static func kanji(_ whole: [Int]) -> String {
        groups(whole).map { group in
            let places = ["千", "百", "十", ""], padded = Array(repeating: 0, count: 4 - group.digits.count) + group.digits
            let text = zip(padded, places).map { digit, place in
                digit == 0 ? "" : (digit == 1 && !place.isEmpty ? "" : String(numerals[digit])) + place
            }.joined()
            return text + group.unit
        }.joined()
    }
}
