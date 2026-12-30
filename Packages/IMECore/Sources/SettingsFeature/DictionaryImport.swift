import Foundation
import Domain

public enum DictionaryImportError: Error, LocalizedError {
    case tooLarge, tooManyEntries, invalidFormat, notUTF8, unclosedQuote(line: Int), tooFewColumns, tooManyColumns, notAFile
    public var errorDescription: String? {
        switch self {
        case .tooLarge: "ファイルは8MB以下にしてください。必要な単語だけを書き出し直してください。"
        case .tooManyEntries: "一度に取り込めるのは20,000件までです。分けて書き出してください。"
        case .invalidFormat: "Appleのユーザ辞書から書き出した.plistファイルを選んでください。"
        case .notUTF8: "文字コードを読み取れません。UTF-8で保存し直したCSV・TSVファイルか、UTF-8かEUC-JPのSKK辞書を選んでください。"
        case .unclosedQuote(let line): "\(line)行目から始まる引用符（\"）が閉じられていません。ファイルを直してから選び直してください。"
        case .tooManyColumns: "列が多すぎるか、1つの項目が長すぎます。読みと表記の列だけを書き出し直してください。"
        case .notAFile: "通常のファイルを選んでください。"
        case .tooFewColumns: "読みと表記の列が見つかりません。カンマかタブで区切ったファイルを選んでください。"
        }
    }
}

public struct DictionaryImportIssue: Identifiable, Sendable {
    /// The position in the file: a record of a plist, a line of a text file.
    public let id: Int
    public let reason: String
}

public enum DictionaryFormat: String, Sendable {
    case skk = "SKK", tsv = "TSV", csv = "CSV", plist
    /// Positions are lines of the file, not records.
    public var countsLines: Bool { self != .plist }
}

public struct DictionaryImportPreview: Identifiable, Sendable {
    public let id: UUID
    public let fileName: String
    public let totalCount: Int
    public let entries: [DictionaryEntry]
    public let duplicateCount: Int
    public let issues: [DictionaryImportIssue]
    /// Words that will be added but do more than can be seen.
    public let cautions: [DictionaryImportIssue]
    /// The rows of a text file, whose columns can be assigned again.
    public let table: DictionaryTable?
    public var format: DictionaryFormat = .plist
    /// What the file says about itself.
    public var source = DictionarySourceDraft()
    public var sha256 = ""
    /// Reasons, the most frequent first, with how many records each left out.
    public var issueSummary: [(reason: String, count: Int)] {
        var counts: [String: Int] = [:], order: [String] = []
        for issue in issues { if counts[issue.reason] == nil { order.append(issue.reason) }; counts[issue.reason, default: 0] += 1 }
        return order.map { ($0, counts[$0]!) }.sorted { $0.count > $1.count }
    }
}

public enum DictionaryImporter {
    public static let maximumBytes = 8 * 1024 * 1024
    public static let maximumEntries = 20_000

    public static func read(_ url: URL) throws -> DictionaryImportPreview {
        let data = try SelectedFile.read(url, limit: maximumBytes)
        return try read(data, fileName: url.lastPathComponent)
    }
    /// The kind of file is told from its name and its first lines, never run.
    public static func read(_ data: Data, fileName name: String) throws -> DictionaryImportPreview {
        if (name as NSString).pathExtension.lowercased() == "plist" { return try AppleDictionaryImporter.parse(data, fileName: name) }
        if let text = SKKDictionaryImporter.text(data), SKKDictionaryImporter.recognizes(text) {
            guard data.count <= maximumBytes else { throw DictionaryImportError.tooLarge }
            var preview = try SKKDictionaryImporter.parse(text, fileName: name)
            preview.sha256 = SHA256Digest.hex(data)
            return preview
        }
        return try DictionaryTable(data, fileName: name).preview()
    }

    struct Record { let position: Int; let reading: String?; let surface: String?; var annotation = "" }
    /// `excluded` are records the format left out before they became words.
    static func preview(_ records: [Record], fileName: String, id: UUID = UUID(), table: DictionaryTable? = nil, format: DictionaryFormat = .plist,
                        source: DictionarySourceDraft = .init(), sha256: String = "", excluded: [DictionaryImportIssue] = []) throws -> DictionaryImportPreview {
        var entries: [DictionaryEntry] = [], issues: [DictionaryImportIssue] = excluded, cautions: [DictionaryImportIssue] = []
        var seen: Set<CandidateKey> = [], duplicates = 0
        for record in records {
            func skip(_ reason: String) { issues.append(.init(id: record.position, reason: reason)) }
            guard let text = record.reading, let surface = record.surface else { skip("読み・表記の形式が正しくありません"); continue }
            let reading = text.trimmingCharacters(in: .whitespacesAndNewlines)
                .folding(options: .widthInsensitive, locale: Locale(identifier: "ja_JP"))
            guard !reading.isEmpty else { skip("読みがありません"); continue }
            guard !surface.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { skip("表記がありません"); continue }
            if let problem = ImportLimits.problem(reading: reading, surface: surface, annotation: record.annotation) { skip(problem); continue }
            let key = try CandidateKey(reading: reading, surface: surface)
            guard seen.insert(key).inserted else { duplicates += 1; continue }
            if let caution = ImportLimits.caution(surface) { cautions.append(.init(id: record.position, reason: caution)) }
            entries.append(DictionaryEntry(key: key, annotation: record.annotation.trimmingCharacters(in: .whitespacesAndNewlines)))
        }
        if !excluded.isEmpty { issues = issues.enumerated().sorted { ($0.element.id, $0.offset) < ($1.element.id, $1.offset) }.map(\.element) }
        return DictionaryImportPreview(id: id, fileName: fileName, totalCount: records.count + excluded.count,
            entries: entries, duplicateCount: duplicates, issues: issues, cautions: cautions, table: table,
            format: format, source: source, sha256: sha256)
    }
}

/// Apple's exported array of {shortcut, phrase} records; no system dictionary access.
public enum AppleDictionaryImporter {
    public static func parse(_ data: Data, fileName: String) throws -> DictionaryImportPreview {
        guard data.count <= DictionaryImporter.maximumBytes else { throw DictionaryImportError.tooLarge }
        var format = PropertyListSerialization.PropertyListFormat.xml
        guard let value = try? PropertyListSerialization.propertyList(from: data, options: [], format: &format),
              format == .xml || format == .binary, let rows = value as? [Any] else {
            throw DictionaryImportError.invalidFormat
        }
        guard rows.count <= DictionaryImporter.maximumEntries else { throw DictionaryImportError.tooManyEntries }
        var preview = try DictionaryImporter.preview(rows.enumerated().map { index, value in
            let row = value as? [String: Any]
            return .init(position: index + 1, reading: row?["shortcut"] as? String, surface: row?["phrase"] as? String)
        }, fileName: fileName)
        preview.sha256 = SHA256Digest.hex(data)
        return preview
    }
}
