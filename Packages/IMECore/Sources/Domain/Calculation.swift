import Foundation

/// Results of short arithmetic such as 「1280*1.1=」. Only numbers, parentheses
/// and the four operations are understood; nothing is ever executed.
public enum Calculation {
    private static let maximumLength = 64, maximumDigits = 15, fractionDigits = 10
    private static let limit = Decimal(sign: .plus, exponent: 18, significand: 1)

    /// The value of an expression that ends in 「=」, or nil when there is none to offer.
    public static func result(of reading: String) -> String? {
        guard reading.count <= maximumLength, let last = reading.last, last == "=" || last == "＝" else { return nil }
        var symbols: [Character] = []
        for character in reading.dropLast() {
            guard let symbol = symbol(character) else { return nil }
            symbols.append(symbol)
        }
        var parser = Parser(symbols: symbols)
        guard let value = parser.expression(), parser.finished, parser.calculated else { return nil }
        var exact = value, rounded = Decimal()
        NSDecimalRound(&rounded, &exact, fractionDigits, .plain)
        // A tiny value must not be offered as zero.
        guard rounded.isFinite, rounded != 0 || value == 0 else { return nil }
        return "\(rounded)"
    }

    /// Roman input turns "-", "." and "," into 「ー」「。」「、」.
    private static func symbol(_ character: Character) -> Character? {
        switch character {
        case "0"..."9", "+", "-", "*", "/", ".", ",", "(", ")": character
        case "０"..."９": character.wholeNumberValue.flatMap { "\($0)".first }
        case "＋": "+"
        case "ー", "－", "−", "ｰ", "‐", "–": "-"
        case "＊", "×": "*"
        case "／", "÷": "/"
        case "．", "。", "｡": "."
        case "，", "、", "､": ","
        case "（": "("
        case "）": ")"
        default: nil
        }
    }

    /// Recursive descent; the length limit also bounds the nesting.
    private struct Parser {
        let symbols: [Character]
        var position = 0
        /// A lone number is not a calculation.
        var calculated = false
        var finished: Bool { position == symbols.count }
        private var next: Character? { finished ? nil : symbols[position] }

        init(symbols: [Character]) { self.symbols = symbols }

        private mutating func take(_ choices: Character...) -> Character? {
            guard let next, choices.contains(next) else { return nil }
            position += 1; return next
        }
        private func bounded(_ value: Decimal) -> Decimal? {
            value.isFinite && value.magnitude < Calculation.limit ? value : nil
        }
        mutating func expression() -> Decimal? {
            guard var value = term() else { return nil }
            while let operation = take("+", "-") {
                // 「1+-2」 is more likely a slip than a sign.
                guard next != "-", let right = term(), let sum = bounded(operation == "+" ? value + right : value - right) else { return nil }
                value = sum; calculated = true
            }
            return value
        }
        private mutating func term() -> Decimal? {
            guard var value = factor() else { return nil }
            while let operation = take("*", "/") {
                guard let right = factor(), operation == "*" || right != 0,
                      let product = bounded(operation == "*" ? value * right : value / right) else { return nil }
                value = product; calculated = true
            }
            return value
        }
        private mutating func factor() -> Decimal? {
            let negative = take("-") != nil
            let value: Decimal?
            if take("(") != nil {
                value = expression()
                guard take(")") != nil else { return nil }
            } else { value = number() }
            return value.map { negative ? -$0 : $0 }
        }
        private mutating func number() -> Decimal? {
            let start = position
            while let next, next.isNumber || next == "." || next == "," { position += 1 }
            let parts = String(symbols[start..<position]).split(separator: ".", omittingEmptySubsequences: false)
            guard parts.count <= 2, let whole = parts.first, !whole.isEmpty, parts.count == 1 || !parts[1].isEmpty && !parts[1].contains(",") else { return nil }
            let groups = whole.split(separator: ",", omittingEmptySubsequences: false)
            guard groups.count == 1 || (1...3).contains(groups[0].count) && groups.dropFirst().allSatisfy({ $0.count == 3 }) else { return nil }
            let text = groups.joined() + (parts.count == 2 ? "." + parts[1] : "")
            guard text.filter(\.isNumber).count <= Calculation.maximumDigits else { return nil }
            return Decimal(string: text, locale: Locale(identifier: "en_US_POSIX"))
        }
    }
}

public extension CandidateKey {
    /// A calculated value says nothing about how the user writes.
    var isCalculation: Bool { Calculation.result(of: reading) == surface }
}
