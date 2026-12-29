import Foundation
import Application

/// A bundled file searched in place: a key, then its values, separated by tabs,
/// with the lines sorted by the bytes of their keys.
struct SortedTable: Sendable {
    private let data: Data
    init?(url: URL) {
        guard let data = try? Data(contentsOf: url, options: .alwaysMapped), !data.isEmpty else { return nil }
        self.data = data
    }
    func values(for key: String) -> [String] {
        let wanted = Array(key.utf8)
        return data.withUnsafeBytes { bytes in
            let newline = UInt8(ascii: "\n"), tab = UInt8(ascii: "\t")
            var low = 0, high = bytes.count
            while low < high {
                var start = low + (high - low) / 2
                while start > low, bytes[start - 1] != newline { start -= 1 }
                let end = bytes[start..<high].firstIndex(of: newline) ?? high
                let separator = bytes[start..<end].firstIndex(of: tab) ?? end
                let found = bytes[start..<separator]
                if found.elementsEqual(wanted) {
                    return bytes[separator..<end].split(separator: tab).map { String(decoding: $0, as: UTF8.self) }
                }
                if found.lexicographicallyPrecedes(wanted) { low = end + 1 } else { high = start }
            }
            return []
        }
    }
}

/// Data/postal-codes.tsv
public struct PostalCodeTable: AddressLookup {
    private let table: SortedTable
    public init?(url: URL) { guard let table = SortedTable(url: url) else { return nil }; self.table = table }
    public func addresses(postalCode: String) -> [String] { table.values(for: postalCode) }
}

/// Data/loanwords.tsv
public struct LoanwordTable: LoanwordLookup {
    private let table: SortedTable
    public init?(url: URL) { guard let table = SortedTable(url: url) else { return nil }; self.table = table }
    public func spellings(reading: String) -> [String] { table.values(for: reading) }
}
