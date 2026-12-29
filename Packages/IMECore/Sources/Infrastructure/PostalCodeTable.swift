import Foundation
import Application

/// Data/postal-codes.tsv, searched in place: lines sorted by a code of seven digits.
public struct PostalCodeTable: AddressLookup {
    private let data: Data
    public init?(url: URL) {
        guard let data = try? Data(contentsOf: url, options: .alwaysMapped), !data.isEmpty else { return nil }
        self.data = data
    }
    public func addresses(postalCode: String) -> [String] {
        let wanted = Array(postalCode.utf8)
        guard wanted.count == 7 else { return [] }
        return data.withUnsafeBytes { bytes in
            let newline = UInt8(ascii: "\n"), tab = UInt8(ascii: "\t")
            var low = 0, high = bytes.count
            while low < high {
                var start = low + (high - low) / 2
                while start > low, bytes[start - 1] != newline { start -= 1 }
                let end = bytes[start..<high].firstIndex(of: newline) ?? high
                let code = bytes[start..<min(start + 7, end)]
                if code.elementsEqual(wanted) {
                    return bytes[(start + 7)..<end].split(separator: tab).map { String(decoding: $0, as: UTF8.self) }
                }
                if code.lexicographicallyPrecedes(wanted) { low = end + 1 } else { high = start }
            }
            return []
        }
    }
}
