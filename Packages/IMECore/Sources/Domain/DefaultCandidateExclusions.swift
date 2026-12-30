import Foundation

public struct DefaultCandidateExclusion: Sendable {
    public enum Match: Equatable, Sendable { case exact, contains }
    /// Wrong wherever it shows, or right when asked for but not worth offering
    /// while the user types.
    public enum Scope: String, Equatable, Sendable { case everywhere, suggestions }
    public let id: String
    public let key: CandidateKey
    public let match: Match
    public let reason: String
    public let source: String
    public let scope: Scope
}

/// Reviewed reading/surface pairs shared by every conversion backend. These
/// are separate from personal rules and never seed or overwrite the user's DB.
public enum DefaultCandidateExclusions {
    /// As in Data/default-candidate-exclusions.tsv, which the generator checked.
    public static let entries: [DefaultCandidateExclusion] = table.split(separator: "\n").map { line in
        let fields = line.split(separator: "\t").map(String.init)
        return DefaultCandidateExclusion(id: fields[0], key: try! CandidateKey(reading: fields[1], surface: fields[2]), match: fields[3] == "exact" ? .exact : .contains, reason: fields[4], source: fields[5], scope: DefaultCandidateExclusion.Scope(rawValue: fields[6])!)
    }
    private static let everywhere = entries.filter { $0.scope == .everywhere }
    private static let exactKeys = Set(everywhere.filter { $0.match == .exact }.map(\.key))
    public static let typingOnly = Set(entries.filter { $0.scope == .suggestions }.map(\.key))
    private static let fragments = everywhere.filter { $0.match == .contains }.map {
        (key: $0.key, literalReading: try! CandidateKey(reading: $0.key.surface, surface: $0.key.surface).reading)
    }

    /// Only those for suggestions; always matched as a whole.
    public static func hidesWhileTyping(_ key: CandidateKey) -> Bool { typingOnly.contains(key) }

    public static func contains(_ key: CandidateKey, allowing: (CandidateKey) -> Bool = { _ in false }) -> Bool {
        (exactKeys.contains(key) && !allowing(key)) || fragments.contains {
            // A reading may explicitly contain the reported spelling, e.g.
            // 「データ」が「デー他」と表示された. Preserve such quoted/literal
            // text instead of matching unrelated positions in the sentence.
            let explicitLiteral = $0.literalReading != $0.key.reading && key.reading.contains($0.literalReading)
            return !explicitLiteral && key.reading.contains($0.key.reading) && key.surface.contains($0.key.surface) && !allowing($0.key)
        }
    }
}
