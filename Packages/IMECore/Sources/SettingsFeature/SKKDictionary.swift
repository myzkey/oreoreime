import Foundation
import Domain

/// The text form of SKK dictionaries: `よみ /候補;注釈/候補/`. Candidates written as
/// Emacs Lisp are never evaluated. Only `(concat "…")` of plain strings is read,
/// as SKK writes 「/」 and 「;」 that way, and any other form is left out.
public enum SKKDictionaryImporter {
    /// Whether the text is laid out as an SKK dictionary.
    static func recognizes(_ text: String) -> Bool {
        var checked = 0, read = 0
        for line in lines(text) where !line.isEmpty {
            if line.hasPrefix(";; okuri-ari entries") || line.hasPrefix(";; okuri-nasi entries") { return true }
            // A header is a few hundred lines at most.
            read += 1
            if read > 10_000 { return false }
            if line.hasPrefix(";") { continue }
            checked += 1
            guard let space = line.firstIndex(of: " "), space != line.startIndex else { return false }
            let rest = line[line.index(after: space)...].trimmingCharacters(in: .whitespaces)
            guard rest.count >= 2, rest.hasPrefix("/"), rest.hasSuffix("/"), !line[..<space].contains("\t") else { return false }
            if checked == 3 { return true }
        }
        return checked > 0
    }

    /// One line at a time, so that a file that is refused early is not split whole.
    static func lines(_ text: String) -> some Sequence<Substring> {
        var rest = Substring(text)
        return AnyIterator {
            guard !rest.isEmpty else { return nil }
            let end = rest.firstIndex(where: \.isNewline) ?? rest.endIndex
            defer { rest = end == rest.endIndex ? "" : rest[rest.index(after: end)...] }
            return rest[..<end]
        }.lazy
    }
    /// The candidates of a line, one at a time, for the same reason.
    static func tokens(_ body: Substring) -> some Sequence<Substring> {
        var rest = body, done = body.isEmpty
        return AnyIterator {
            guard !done else { return nil }
            let end = rest.firstIndex(of: "/") ?? rest.endIndex
            defer { if end == rest.endIndex { done = true } else { rest = rest[rest.index(after: end)...] } }
            return rest[..<end]
        }.lazy
    }
    /// UTF-8, or EUC-JP, which most SKK dictionaries still use.
    static func text(_ data: Data) -> String? {
        if let text = String(data: data, encoding: .utf8) { return text.hasPrefix("\u{FEFF}") ? String(text.dropFirst()) : text }
        guard !data.prefix(2).elementsEqual([0xFF, 0xFE]), !data.prefix(2).elementsEqual([0xFE, 0xFF]) else { return nil }
        return String(data: data, encoding: .japaneseEUC)
    }

    static func parse(_ text: String, fileName: String) throws -> DictionaryImportPreview {
        var records: [DictionaryImporter.Record] = [], excluded: [DictionaryImportIssue] = [], header: [String] = []
        var okuriAri = false, started = false, number = 0
        func count() throws {
            guard records.count + excluded.count <= DictionaryImporter.maximumEntries else { throw DictionaryImportError.tooManyEntries }
        }
        for line in lines(text) {
            number += 1
            let line = line.trimmingCharacters(in: .whitespaces)
            if line.isEmpty { continue }
            if line.hasPrefix(";") {
                if line.hasPrefix(";; okuri-ari entries") { okuriAri = true; started = true }
                else if line.hasPrefix(";; okuri-nasi entries") { okuriAri = false; started = true }
                else if !started, header.count < 200 { header.append(String(line.drop { $0 == ";" }).trimmingCharacters(in: .whitespaces)) }
                continue
            }
            started = true
            func skip(_ reason: String) throws { excluded.append(.init(id: number, reason: reason)); try count() }
            guard let space = line.firstIndex(of: " ") else { try skip("SKK辞書の行の形式が正しくありません"); continue }
            let reading = String(line[..<space]), body = line[line.index(after: space)...].trimmingCharacters(in: .whitespaces)
            guard body.count >= 2, body.hasPrefix("/"), body.hasSuffix("/") else { try skip("SKK辞書の行の形式が正しくありません"); continue }
            if okuriAri || isOkuriAri(reading) { try skip("送りがなのある見出しは取り込みません"); continue }
            if reading.hasPrefix(">") || reading.hasSuffix(">") { try skip("接頭語・接尾語の見出しは取り込みません"); continue }
            if reading.contains("#") { try skip("数字を置き換える見出しは取り込みません"); continue }
            var block = false
            for token in tokens(body.dropFirst().dropLast()) where !token.isEmpty {
                // 「[く/苦/]」: candidates for one ending of the word.
                if block { if token == "]" { block = false }; continue }
                if token.hasPrefix("[") { block = true; try skip("送りがなごとの候補は取り込みません"); continue }
                let parts = token.split(separator: ";", maxSplits: 1, omittingEmptySubsequences: false)
                guard let surface = literal(String(parts[0])) else { try skip("式で書かれた候補は取り込みません"); continue }
                var annotation = parts.count > 1 ? String(parts[1]) : ""
                if annotation.hasPrefix("(") { annotation = literal(annotation) ?? "" }
                records.append(.init(position: number, reading: reading, surface: surface, annotation: annotation))
                try count()
            }
        }
        return try DictionaryImporter.preview(records, fileName: fileName, format: .skk,
            source: DictionarySourceDraft(header: header), excluded: excluded)
    }

    /// 「あるk」: the reading of a word with an ending, and the letter of the ending.
    static func isOkuriAri(_ reading: String) -> Bool {
        guard let last = reading.unicodeScalars.last, last.isASCII, last.properties.isAlphabetic, reading.unicodeScalars.count > 1 else { return false }
        return !reading.unicodeScalars.dropLast().last!.isASCII
    }

    /// The text of a candidate. Plain text stays as it is. `(concat "a\057b")` gives
    /// 「a/b」; any other form of Lisp gives nil.
    static func literal(_ candidate: String) -> String? {
        let scalars = Array(candidate.unicodeScalars)
        guard scalars.first == "(", scalars.last == ")", scalars.count > 2,
              scalars[1].isASCII, scalars[1].properties.isLowercase else { return candidate }
        guard candidate.hasPrefix("(concat ") else { return nil }
        var index = "(concat ".unicodeScalars.count, result = String.UnicodeScalarView(), strings = 0
        while index < scalars.count - 1 {
            let scalar = scalars[index]
            if scalar == " " { index += 1; continue }
            guard scalar == "\"" else { return nil }
            index += 1; strings += 1
            while true {
                guard index < scalars.count - 1 else { return nil }
                let character = scalars[index]; index += 1
                if character == "\"" { break }
                guard character == "\\" else { result.append(character); continue }
                guard index < scalars.count - 1 else { return nil }
                var digits = "", next = scalars[index]
                while digits.count < 3, ("0"..."7").contains(next) {
                    digits.unicodeScalars.append(next); index += 1
                    guard index < scalars.count - 1 else { break }
                    next = scalars[index]
                }
                if digits.isEmpty { result.append(scalars[index]); index += 1 }
                else if let value = UInt32(digits, radix: 8), let decoded = Unicode.Scalar(value) { result.append(decoded) }
                else { return nil }
            }
        }
        return strings > 0 && !result.isEmpty ? String(result) : nil
    }
}

/// What a file says about where it came from. The user can change all of it.
public struct DictionarySourceDraft: Equatable, Sendable {
    public var url = "", version = "", license = "", notice = ""
    public init(url: String = "", version: String = "", license: String = "", notice: String = "") {
        self.url = url; self.version = version; self.license = license; self.notice = notice
    }
    /// From the comment lines at the beginning of a file, without their marks:
    /// `source: https://…`, `version: …`, `license: …`, `copyright: …`, and the
    /// copyright lines that SKK dictionaries begin with.
    init(header lines: [String]) {
        var notices: [String] = []
        for line in lines.prefix(200) {
            let parts = line.split(maxSplits: 1, whereSeparator: { $0 == ":" || $0 == "：" })
            if parts.count == 2 {
                let key = parts[0].trimmingCharacters(in: .whitespaces).lowercased(), value = parts[1].trimmingCharacters(in: .whitespaces)
                switch key {
                case "source", "url", "出典", "出典url": if url.isEmpty { url = value }; continue
                case "version", "版", "バージョン": if version.isEmpty { version = value }; continue
                case "license", "licence", "ライセンス": if license.isEmpty { license = value }; continue
                case "copyright", "notice", "著作権表示": notices.append(value); continue
                default: break
                }
            }
            if line.range(of: "copyright", options: .caseInsensitive) != nil, notices.count < 20 { notices.append(line) }
        }
        let all = lines.joined(separator: " ")
        if license.isEmpty, all.contains("GNU General Public License") {
            license = all.range(of: "either versions? 2", options: .regularExpression) != nil && all.contains("any later version") ? "GPL-2.0-or-later" : "GNU General Public License"
        } else if license.isEmpty, all.range(of: "public domain", options: .caseInsensitive) != nil {
            license = "Public Domain"
        }
        notice = notices.joined(separator: "\n")
        for field in [\Self.url, \.version, \.license] { self[keyPath: field] = String(self[keyPath: field].prefix(DictionarySourceDraft.fieldCharacters)) }
        notice = String(notice.unicodeScalars.prefix(DictionarySourceDraft.noticeCharacters))
    }
    public static let fieldCharacters = 2_000, noticeCharacters = 10_000

    /// Why it cannot be kept, or nil.
    public var problem: String? {
        if [url, version, license].contains(where: { $0.unicodeScalars.count > Self.fieldCharacters }) { return "出典URL・版・ライセンスは\(Self.fieldCharacters.formatted())文字までにしてください。" }
        if notice.unicodeScalars.count > Self.noticeCharacters { return "著作権表示は\(Self.noticeCharacters.formatted())文字までにしてください。" }
        let refused = CharacterSet.controlCharacters.subtracting(CharacterSet(charactersIn: "\n\t"))
        func control(_ scalar: Unicode.Scalar) -> Bool { scalar.properties.generalCategory == .control }
        if (url + version + license).unicodeScalars.contains(where: control)
            || notice.unicodeScalars.contains(where: { control($0) && refused.contains($0) }) { return "出典の記録に使えない文字が含まれています。" }
        let link = url.trimmingCharacters(in: .whitespaces)
        if !link.isEmpty {
            guard let parsed = URL(string: link), ["http", "https"].contains(parsed.scheme?.lowercased() ?? ""), parsed.host?.isEmpty == false else {
                return "出典URLは、http://かhttps://で始まる形で入力してください。"
            }
        }
        return nil
    }
}

/// SHA-256, for telling later which file the words came from.
enum SHA256Digest {
    private static let k: [UInt32] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
        0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
        0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
        0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ]
    static func hex(_ data: Data) -> String {
        var h: [UInt32] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]
        var message = [UInt8](data)
        let length = UInt64(message.count) &* 8
        message.append(0x80)
        while message.count % 64 != 56 { message.append(0) }
        for shift in stride(from: 56, through: 0, by: -8) { message.append(UInt8(truncatingIfNeeded: length >> UInt64(shift))) }
        var w = [UInt32](repeating: 0, count: 64)
        func rotate(_ x: UInt32, _ n: UInt32) -> UInt32 { x >> n | x << (32 - n) }
        for chunk in stride(from: 0, to: message.count, by: 64) {
            for i in 0..<16 {
                let at = chunk + i * 4
                w[i] = UInt32(message[at]) << 24 | UInt32(message[at + 1]) << 16 | UInt32(message[at + 2]) << 8 | UInt32(message[at + 3])
            }
            for i in 16..<64 {
                let s0 = rotate(w[i - 15], 7) ^ rotate(w[i - 15], 18) ^ w[i - 15] >> 3
                let s1 = rotate(w[i - 2], 17) ^ rotate(w[i - 2], 19) ^ w[i - 2] >> 10
                w[i] = w[i - 16] &+ s0 &+ w[i - 7] &+ s1
            }
            var (a, b, c, d, e, f, g, hh) = (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7])
            for i in 0..<64 {
                let t1 = hh &+ (rotate(e, 6) ^ rotate(e, 11) ^ rotate(e, 25)) &+ (e & f ^ ~e & g) &+ k[i] &+ w[i]
                let t2 = (rotate(a, 2) ^ rotate(a, 13) ^ rotate(a, 22)) &+ (a & b ^ a & c ^ b & c)
                (hh, g, f, e, d, c, b, a) = (g, f, e, d &+ t1, c, b, a, t1 &+ t2)
            }
            for (i, value) in [a, b, c, d, e, f, g, hh].enumerated() { h[i] = h[i] &+ value }
        }
        return h.map { String(format: "%08x", $0) }.joined()
    }
}
