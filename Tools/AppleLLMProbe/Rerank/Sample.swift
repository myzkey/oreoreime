import Foundation
import CryptoKit

/// The inputs of a measurement, drawn from a development set as docs/apple-llm.md
/// fixed before anything was measured: by the SHA-256 of a salt and the id, the
/// smallest first, so many of every category.
public enum Sample {
    public struct Row: Decodable, Sendable {
        public var id: String
        public var reading: String
        public var surface: String?
        public var category: String?
        public var family: String?
    }

    public static func hash(_ salt: String, _ id: String) -> String {
        SHA256.hash(data: Data((salt + id).utf8)).map { String(format: "%02x", $0) }.joined()
    }

    public static func sha256(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    /// The sentence before in the same document, when the set has it: `doc#12` has
    /// `doc#11`. Its spelling is the set's own, so no one's typing is read.
    public static func before(_ id: String, in rows: [String: Row]) -> String? {
        let parts = id.split(separator: "#", omittingEmptySubsequences: false)
        guard parts.count == 2, let number = Int(parts[1]), number > 0 else { return nil }
        return rows["\(parts[0])#\(number - 1)"]?.surface
    }

    public static func inputs(_ rows: [Row], salt: String, perCategory: Int?, ids: [String]? = nil, withContextOnly: Bool = false) -> [ProbeInput] {
        let byID = Dictionary(rows.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        var chosen: [Row]
        if let ids {
            chosen = ids.compactMap { byID[$0] }
        } else {
            let candidates = rows.filter { !withContextOnly || before($0.id, in: byID) != nil }
            let ordered = candidates.map { (hash(salt, $0.id), $0) }.sorted { $0.0 < $1.0 }.map(\.1)
            var counts: [String: Int] = [:]
            chosen = ordered.filter { row in
                let category = row.category ?? "-"
                guard counts[category, default: 0] < (perCategory ?? .max) else { return false }
                counts[category, default: 0] += 1; return true
            }
        }
        return chosen.map { row in
            let context = before(row.id, in: byID)
            return ProbeInput(id: row.id, reading: row.reading, context: context, contextSource: context == nil ? .none : .licensed,
                              category: row.category, family: row.family ?? row.id, answers: row.surface.map { [$0] } ?? [])
        }
    }
}
