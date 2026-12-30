import Foundation
import Domain

/// A CSV or TSV file, and which of its columns hold what.
public struct DictionaryTable: Sendable {
    public struct Columns: Equatable, Sendable {
        public var reading: Int
        public var surface: Int
        public var annotation: Int?
        public init(reading: Int, surface: Int, annotation: Int? = nil) { self.reading = reading; self.surface = surface; self.annotation = annotation }
    }
    private struct Row: Sendable { let line: Int; let fields: [String] }
    private let rows: [Row]
    private let id = UUID()
    public let fileName: String
    public let columnCount: Int
    public var columns: Columns
    /// The first row names the columns and is not a word.
    public var hasHeader: Bool
    /// What the comment lines at the beginning say about the file.
    public let source: DictionarySourceDraft
    public let sha256: String
    public let format: DictionaryFormat

    public init(_ data: Data, fileName: String) throws {
        guard data.count <= DictionaryImporter.maximumBytes else { throw DictionaryImportError.tooLarge }
        let text = try Self.text(data)
        let first = text.split(whereSeparator: \.isNewline).first { !$0.hasPrefix("!") && !$0.hasPrefix("#") }
        let tab = first?.contains("\t") == true
        var parsed: [Row]
        do { parsed = try Self.parse(text, separator: tab ? "\t" : ",", quotes: true) }
        catch DictionaryImportError.unclosedQuote where tab {
            // Other input methods write tabs without quoting anything.
            parsed = try Self.parse(text, separator: "\t", quotes: false)
        }
        // Some exporters begin with a few lines about themselves.
        let words = parsed.drop { $0.fields.count == 1 && ($0.fields[0].hasPrefix("!") || $0.fields[0].hasPrefix("#")) }
        parsed = Array(words)
        guard parsed.count <= DictionaryImporter.maximumEntries + 1 else { throw DictionaryImportError.tooManyEntries }
        let width = parsed.map(\.fields.count).max() ?? 0
        guard width >= 2 else { throw DictionaryImportError.tooFewColumns }
        let names = parsed[0].fields.map { $0.trimmingCharacters(in: .whitespaces).lowercased() }
        func column(_ known: Set<String>) -> Int? { names.firstIndex(where: known.contains) }
        let reading = column(["読み", "よみ", "読み方", "ふりがな", "reading", "yomi", "shortcut"])
        let surface = column(["表記", "単語", "語句", "変換後", "surface", "word", "phrase"])
        if let reading, let surface {
            hasHeader = true
            columns = Columns(reading: reading, surface: surface, annotation: column(["注釈", "コメント", "メモ", "備考", "annotation", "comment", "note"]))
        } else {
            hasHeader = false
            columns = Columns(reading: 0, surface: 1, annotation: width == 3 && !Self.isPartOfSpeech(parsed) ? 2 : width >= 4 ? 3 : nil)
        }
        rows = parsed; self.fileName = fileName; columnCount = width
        guard rows.count - (hasHeader ? 1 : 0) <= DictionaryImporter.maximumEntries else { throw DictionaryImportError.tooManyEntries }
        format = tab ? .tsv : .csv; sha256 = SHA256Digest.hex(data)
        source = DictionarySourceDraft(header: SKKDictionaryImporter.lines(text).prefix(200).prefix { $0.hasPrefix("#") || $0.hasPrefix("!") }
            .map { String($0.drop { $0 == "#" || $0 == "!" }).trimmingCharacters(in: .whitespaces) })
    }

    public func preview() throws -> DictionaryImportPreview {
        let words = rows.dropFirst(hasHeader ? 1 : 0)
        guard words.count <= DictionaryImporter.maximumEntries else { throw DictionaryImportError.tooManyEntries }
        return try DictionaryImporter.preview(words.map { row in
            func field(_ index: Int) -> String? { row.fields.indices.contains(index) ? row.fields[index] : nil }
            return .init(position: row.line, reading: field(columns.reading), surface: field(columns.surface),
                         annotation: columns.annotation.flatMap(field) ?? "")
        }, fileName: fileName, id: id, table: self, format: format, source: source, sha256: sha256)
    }

    /// What to call a column when choosing one.
    public func title(ofColumn index: Int) -> String {
        guard let field = rows.lazy.compactMap({ $0.fields.indices.contains(index) && !$0.fields[index].isEmpty ? $0.fields[index] : nil }).first else {
            return "\(index + 1)列目"
        }
        let sample = field.split(whereSeparator: \.isNewline).first.map(String.init) ?? ""
        return "\(index + 1)列目（\(sample.count > 12 ? sample.prefix(12) + "…" : sample)）"
    }

    /// The dictionary as a file this can read back. The mark at the beginning
    /// keeps spreadsheets from guessing another encoding.
    ///
    /// They also take 「=」 and a few more at the beginning for a formula, which can
    /// fetch or run something. `forSpreadsheets` puts an apostrophe before those,
    /// so such a file has other words in it and is not for reading back.
    public static func csv(_ entries: [DictionaryEntry], forSpreadsheets: Bool = false) -> Data {
        func cell(_ field: String) -> String { quoted(forSpreadsheets && isFormula(field) ? "'" + field : field) }
        func quoted(_ field: String) -> String {
            let plain = !field.contains { $0 == "\"" || $0 == "," || $0 == "\t" || $0.isNewline } && field.first?.isWhitespace != true && field.last?.isWhitespace != true
            return plain ? field : "\"" + field.replacingOccurrences(of: "\"", with: "\"\"") + "\""
        }
        let lines = [["読み", "表記", "注釈"]] + entries.map { [$0.key.reading, $0.key.surface, $0.annotation] }
        return Data(("\u{FEFF}" + lines.map { $0.map(cell).joined(separator: ",") + "\r\n" }.joined()).utf8)
    }

    static func isFormula(_ field: String) -> Bool {
        field.unicodeScalars.first { !CharacterSet.whitespacesAndNewlines.contains($0) }.map { "=+-@＝＋－＠".unicodeScalars.contains($0) } ?? false
    }
    public static func formulaCount(_ entries: [DictionaryEntry]) -> Int {
        entries.count { isFormula($0.key.reading) || isFormula($0.key.surface) || isFormula($0.annotation) }
    }

    private static func text(_ data: Data) throws -> String {
        let bytes = data.prefix(2)
        let utf16 = bytes.elementsEqual([0xFF, 0xFE]) || bytes.elementsEqual([0xFE, 0xFF])
        guard let text = String(data: data, encoding: utf16 ? .utf16 : .utf8) else { throw DictionaryImportError.notUTF8 }
        return text.hasPrefix("\u{FEFF}") ? String(text.dropFirst()) : text
    }
    /// 「名詞」 in the third column of other input methods is not a note.
    private static func isPartOfSpeech(_ rows: [Row]) -> Bool {
        rows.allSatisfy { row in
            guard row.fields.count > 2, !row.fields[2].isEmpty else { return true }
            return row.fields[2].count <= 12 && ["名詞", "動詞", "形容", "副詞", "連体詞", "接続詞", "感動詞", "助詞", "人名", "地名", "姓", "名", "組織", "短縮よみ", "顔文字", "接頭", "接尾", "助数詞", "数", "記号", "独立語", "抑制単語", "サジェストのみ"]
                .contains { row.fields[2] == $0 || $0.count > 1 && row.fields[2].contains($0) }
        }
    }
    private static func parse(_ text: String, separator: Unicode.Scalar, quotes: Bool) throws -> [Row] {
        var rows: [Row] = [], fields: [String] = [], field = String.UnicodeScalarView()
        var line = 1, start = 1, quoted = false, wasQuoted = false
        let scalars = Array(text.unicodeScalars)
        var index = 0
        var length = 0
        func endField() throws {
            guard fields.count < ImportLimits.columns else { throw DictionaryImportError.tooManyColumns }
            fields.append(String(field)); field = .init(); length = 0; wasQuoted = false
        }
        func add(_ scalar: Unicode.Scalar) throws {
            length += 1
            guard length <= ImportLimits.fieldCharacters else { throw DictionaryImportError.tooManyColumns }
            field.append(scalar)
        }
        func endRow() throws {
            try endField()
            defer { fields = [] }
            guard fields.contains(where: { !$0.trimmingCharacters(in: .whitespaces).isEmpty }) else { return }
            // The names of the columns, and a few lines about the file.
            guard rows.count <= DictionaryImporter.maximumEntries + 100 else { throw DictionaryImportError.tooManyEntries }
            rows.append(Row(line: start, fields: fields))
        }
        while index < scalars.count {
            let scalar = scalars[index]; index += 1
            let crlf = scalar == "\r" && index < scalars.count && scalars[index] == "\n"
            if quoted {
                if scalar == "\"" {
                    if index < scalars.count, scalars[index] == "\"" { try add("\""); index += 1 } else { quoted = false }
                } else {
                    try add(scalar)
                    if scalar == "\n" || scalar == "\r" && !crlf { line += 1 }
                }
            } else if scalar == separator {
                try endField()
            } else if scalar == "\n" || scalar == "\r" {
                if crlf { index += 1 }
                try endRow(); line += 1; start = line
            } else if quotes, scalar == "\"", field.isEmpty, !wasQuoted {
                quoted = true; wasQuoted = true
            } else { try add(scalar) }
        }
        guard !quoted else { throw DictionaryImportError.unclosedQuote(line: start) }
        if !field.isEmpty || !fields.isEmpty { try endRow() }
        return rows
    }
}
