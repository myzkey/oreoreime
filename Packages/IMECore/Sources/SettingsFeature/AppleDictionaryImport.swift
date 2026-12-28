import Foundation
import Domain

public enum AppleDictionaryImportError: Error, LocalizedError {
    case tooLarge, tooManyEntries, invalidFormat
    public var errorDescription: String? {
        switch self {
        case .tooLarge: "ファイルは8MB以下にしてください。Appleのユーザ辞書から必要な単語を書き出し直してください。"
        case .tooManyEntries: "一度に取り込めるのは20,000件までです。分けて書き出してください。"
        case .invalidFormat: "Appleのユーザ辞書から書き出した.plistファイルを選んでください。"
        }
    }
}

public struct AppleDictionaryImportIssue: Identifiable, Sendable {
    public let id: Int
    public let reason: String
}

public struct AppleDictionaryImportPreview: Identifiable, Sendable {
    public let id = UUID()
    public let fileName: String
    public let totalCount: Int
    public let entries: [DictionaryEntry]
    public let duplicateCount: Int
    public let issues: [AppleDictionaryImportIssue]
}

/// Apple's exported array of {shortcut, phrase} records; no system dictionary access.
public enum AppleDictionaryImporter {
    public static let maximumBytes = 8 * 1024 * 1024
    public static let maximumEntries = 20_000

    public static func read(_ url: URL) throws -> AppleDictionaryImportPreview {
        let access = url.startAccessingSecurityScopedResource()
        defer { if access { url.stopAccessingSecurityScopedResource() } }
        let file = try FileHandle(forReadingFrom: url)
        defer { try? file.close() }
        let data = try file.read(upToCount: maximumBytes + 1) ?? Data()
        return try parse(data, fileName: url.lastPathComponent)
    }

    public static func parse(_ data: Data, fileName: String) throws -> AppleDictionaryImportPreview {
        guard data.count <= maximumBytes else { throw AppleDictionaryImportError.tooLarge }
        var format = PropertyListSerialization.PropertyListFormat.xml
        guard let value = try? PropertyListSerialization.propertyList(from: data, options: [], format: &format),
              format == .xml || format == .binary, let rows = value as? [Any] else {
            throw AppleDictionaryImportError.invalidFormat
        }
        guard rows.count <= maximumEntries else { throw AppleDictionaryImportError.tooManyEntries }
        var entries: [DictionaryEntry] = [], issues: [AppleDictionaryImportIssue] = []
        var seen: Set<CandidateKey> = [], duplicates = 0
        for (index, value) in rows.enumerated() {
            func skip(_ reason: String) { issues.append(.init(id: index + 1, reason: reason)) }
            guard let row = value as? [String: Any], let phrase = row["phrase"] as? String,
                  let shortcut = row["shortcut"] as? String else {
                skip("読み・表記の形式が正しくありません"); continue
            }
            let reading = shortcut.trimmingCharacters(in: .whitespacesAndNewlines)
                .folding(options: .widthInsensitive, locale: Locale(identifier: "ja_JP"))
            guard !reading.isEmpty else { skip("読みがありません"); continue }
            guard !phrase.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { skip("表記がありません"); continue }
            guard reading.count <= 256 else { skip("読みが256文字を超えています"); continue }
            guard !reading.unicodeScalars.contains(where: { CharacterSet.controlCharacters.contains($0) }),
                  !phrase.contains("\0") else { skip("使用できない制御文字が含まれています"); continue }
            let key = try CandidateKey(reading: reading, surface: phrase)
            guard seen.insert(key).inserted else { duplicates += 1; continue }
            entries.append(DictionaryEntry(key: key))
        }
        return AppleDictionaryImportPreview(fileName: fileName, totalCount: rows.count,
            entries: entries, duplicateCount: duplicates, issues: issues)
    }
}
