import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import SettingsFeature

/// The same numbers each time, so that a failure can be repeated.
private struct Dice: RandomNumberGenerator {
    var state: UInt64
    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state; z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9; z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
}
private func table(_ text: String) throws -> DictionaryTable { try DictionaryTable(Data(text.utf8), fileName: "合成.csv") }
private func backup(_ words: String, rules: String = "", learning: String = "") -> Data {
    Data("{\"format\":\"OreoreIME backup\",\"version\":1,\"dictionary\":[\(words)],\"rules\":[\(rules)],\"learning\":[\(learning)]}".utf8)
}

@Suite("壊れたファイルと悪意のあるファイル", .timeLimit(.minutes(1))) struct ImportHardeningTests {
    @Test func fieldsHaveALimit() throws {
        let long = ImportLimits.surfaceCharacters
        let found = try table("ながい,\(String(repeating: "長", count: long))\nながすぎ,\(String(repeating: "長", count: long + 1))\nめも,語,\(String(repeating: "注", count: long + 1))\n"
            // One visible character each.
            + "か\(String(repeating: "\u{3099}", count: 2_000)),結合\nけつごう,か\(String(repeating: "\u{0301}", count: long + 1))\n").preview()
        #expect(found.entries.map(\.key.reading) == ["ながい"] && found.issues.map(\.id) == [2, 3, 4, 5])
        #expect(throws: DictionaryImportError.self) { try table("よみ,\(String(repeating: "あ", count: ImportLimits.fieldCharacters + 1))\n") }
        #expect(throws: DictionaryImportError.self) { try table("よみ,\"\(String(repeating: "あ\n", count: ImportLimits.fieldCharacters))\"\n") }
    }
    @Test func tablesHaveALimit() throws {
        #expect(try table("よみ,語" + String(repeating: ",", count: ImportLimits.columns - 2)).columnCount == ImportLimits.columns)
        #expect(throws: DictionaryImportError.self) { try table("よみ,語" + String(repeating: ",", count: ImportLimits.columns - 1)) }
        for filler in [",", "a,b\n", "\"\"", "\n", "\t", "\"\n"] {
            let large = String(repeating: filler, count: DictionaryImporter.maximumBytes / filler.utf8.count)
            let start = ContinuousClock.now
            _ = try? table(large).preview()
            // Takes less than a second; a busy CI machine once needed twelve.
            #expect(ContinuousClock.now - start < .seconds(30))
        }
        for filler in ["あ /い/\n", "/", "あ /(concat \"\\0", ";\n", "あ /[/"] {
            let large = "あ /い/\n" + String(repeating: filler, count: DictionaryImporter.maximumBytes / filler.utf8.count - 10)
            let start = ContinuousClock.now
            _ = try? DictionaryImporter.read(Data(large.utf8), fileName: "SKK-JISYO.large")
            #expect(ContinuousClock.now - start < .seconds(30))
        }
    }
    @Test func charactersThatWorkATerminalAreRefused() throws {
        for scalar in ["\u{1B}[2J", "\u{07}", "\u{08}", "\u{7F}", "\u{9B}", "\0"] {
            #expect(try table("よみ,語\(scalar)\n").preview().issues.count == 1)
            #expect(try table("よみ,語,\(scalar)注\n").preview().issues.count == 1)
            let escaped = try #require(String(data: JSONEncoder().encode("語\(scalar)"), encoding: .utf8))
            #expect(try Backup(backup("{\"reading\":\"よみ\",\"surface\":\(escaped)}")).invalidCount == 1)
        }
        let kept = try table("よみ,\"一行目\n二行目\t右\"\n").preview()
        #expect(kept.issues.isEmpty && kept.entries.count == 1)
    }
    @Test func whatCannotBeSeenIsPointedOut() throws {
        for (surface, cautioned) in [("rm\n", true), ("a\u{202E}b", true), ("a\u{2066}b", true), ("a\u{200B}b", true), ("a\u{200D}b", true), ("a\u{E0041}", true),
                                     ("👨‍👩‍👧", false), ("🏴󠁧󠁢󠁥󠁮󠁧󠁿", false), ("❤️", false), ("葛󠄀", false), ("が", false), ("普通の語 1", false)] {
            let found = try table("よみ,\"\(surface)\"\n").preview()
            #expect(found.entries.first?.key.surface == surface.precomposedStringWithCanonicalMapping && found.cautions.count == (cautioned ? 1 : 0), "\(surface.unicodeScalars.map(\.value))")
        }
    }
    @Test func nestedAndBinaryFilesAreRefused() throws {
        for depth in [100, 5_000, 200_000] {
            let nested = "<?xml version=\"1.0\"?><plist version=\"1.0\">" + String(repeating: "<array>", count: depth) + String(repeating: "</array>", count: depth) + "</plist>"
            let preview = try? AppleDictionaryImporter.parse(Data(nested.utf8), fileName: "合成.plist")
            #expect(preview?.entries.isEmpty != false)
            for open in ["[", "{\"a\":"] { #expect(throws: BackupError.self) { try Backup(Data(String(repeating: open, count: depth).utf8)) } }
        }
    }
    @Test func onlyOrdinaryFilesAreRead() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        // Reading a pipe would wait for ever.
        let pipe = directory.appendingPathComponent("pipe.csv"); #expect(mkfifo(pipe.path, 0o600) == 0)
        for url in [pipe, directory, URL(fileURLWithPath: "/dev/zero")] {
            #expect(throws: DictionaryImportError.self) { try DictionaryImporter.read(url) }
            #expect(throws: DictionaryImportError.self) { try Backup.read(url) }
        }
        let file = directory.appendingPathComponent("words.csv"), link = directory.appendingPathComponent("link.csv")
        try Data("よみ,語\n".utf8).write(to: file); try FileManager.default.createSymbolicLink(at: link, withDestinationURL: file)
        #expect(try DictionaryImporter.read(link).entries.count == 1)
    }
    @Test func backupsHaveALimit() throws {
        let word = "{\"reading\":\"あ\",\"surface\":\"亜\"}"
        let many = Array(repeating: word, count: ImportLimits.dictionaryWords + 1).joined(separator: ",")
        #expect(throws: BackupError.tooManyRecords) { try Backup(backup(many)) }
        let numbers = try Backup(backup("", rules: #"{"reading":"あ","surface":"亜","kind":"boost","weight":99999999999999999999,"enabled":true},{"reading":"い","surface":"胃","kind":"boost","weight":-1,"enabled":true}"#,
                                        learning: #"{"reading":"あ","surface":"亜","chosen":1e400,"passedOver":0},{"reading":"い","surface":"胃","chosen":9223372036854775807,"passedOver":1}"#))
        #expect(numbers.invalidCount == 4 && numbers.rules.isEmpty && numbers.statistics?.isEmpty == true)
    }
    @Test func damageAnywhereIsSurvived() async throws {
        let key = try CandidateKey(reading: "そしき", surface: "組織"), other = try CandidateKey(reading: "いんよう", surface: "\"引用\",\n二行目")
        let entries = [DictionaryEntry(key: key, annotation: "注釈"), DictionaryEntry(key: other)]
        let policy = PolicySnapshot(rules: [key: try CandidateRule(key: key, kind: .pin)], dictionary: entries, statistics: [key: CandidateStatistics(key: key, positiveCount: 3, negativeCount: 1)])
        let preferences = try #require(UserDefaults(suiteName: "test.damage.\(UUID().uuidString)"))
        let rows = entries.map { ["shortcut": $0.key.reading, "phrase": $0.key.surface] }
        let samples: [(String, Data, @Sendable (Data) throws -> DictionaryImportPreview?)] = [
            ("csv", DictionaryTable.csv(entries), { try DictionaryTable($0, fileName: "a").preview() }),
            ("utf16", Data([0xFF, 0xFE]) + (try #require("そしき\t組織\nよみ\t語\n".data(using: .utf16LittleEndian))), { try DictionaryTable($0, fileName: "a").preview() }),
            ("xml", try PropertyListSerialization.data(fromPropertyList: rows, format: .xml, options: 0), { try AppleDictionaryImporter.parse($0, fileName: "a") }),
            ("binary", try PropertyListSerialization.data(fromPropertyList: rows, format: .binary, options: 0), { try AppleDictionaryImporter.parse($0, fileName: "a") }),
            ("skk", Data(";; Copyright (C) Test\n;; okuri-ari entries.\nあるk /歩/[く/歩/]/\n;; okuri-nasi entries.\nそしき /組織;注釈/(concat \"a\\057b\")/\nよみ /語/(skk-x)/\n".utf8),
             { try DictionaryImporter.read($0, fileName: "SKK-JISYO.a") }),
            ("backup", try Backup.encode(SettingsSnapshot(policy: policy, learningEnabled: true, allowedApplications: ["test"], learnsEverywhere: true, canUndoRule: false), preferences: preferences, includingLearning: true), { _ = try Backup($0); return nil })
        ]
        var dice = Dice(state: 20_261_230)
        for (name, original, read) in samples {
            #expect(throws: Never.self, "\(name)") { try read(original) }
            for round in 0..<3_000 {
                var data = original
                for _ in 0..<Int.random(in: 1...6, using: &dice) {
                    guard !data.isEmpty else { break }
                    let place = data.startIndex + Int.random(in: 0..<data.count, using: &dice)
                    switch Int.random(in: 0..<5, using: &dice) {
                    case 0: data[place] = UInt8.random(in: 0...255, using: &dice)
                    case 1: data.removeSubrange(place..<min(data.endIndex, place + Int.random(in: 1...20, using: &dice)))
                    case 2: data.insert(contentsOf: data[place..<min(data.endIndex, place + 30)], at: place)
                    case 3: data[place] = try #require(Data("\",\n\t{}[]<>\\\0".utf8).randomElement(using: &dice))
                    default: data = data.prefix(upTo: place)
                    }
                }
                // Refusing is fine; what is accepted has to be whole.
                guard let found = try? read(Data(data)) else { continue }
                #expect(found.totalCount == found.entries.count + found.duplicateCount + found.issues.count, "\(name) \(round)")
                #expect(found.entries.allSatisfy { ImportLimits.problem(reading: $0.key.reading, surface: $0.key.surface, annotation: $0.annotation) == nil }, "\(name) \(round)")
            }
        }
    }
    @MainActor @Test func theDictionaryAsAWholeHasALimit() async throws {
        try await withTestStore { store, url in
            let full = try (0..<ImportLimits.dictionaryWords - 1).map { DictionaryEntry(key: try CandidateKey(reading: "あ", surface: "語\($0)")) }
            _ = try await store.importEntries(full, replacingAnnotations: false)
            let model = SettingsModel(store: store), file = url.deletingLastPathComponent().appendingPathComponent("more.csv")
            try Data("い,二つ\nう,多い\n".utf8).write(to: file)
            await model.prepareDictionaryImport(from: file)
            #expect(await model.importDictionary() == false && model.statusIsError)
            #expect(await store.snapshot().dictionary.count == full.count)
            // Any number of words for one reading converts in a moment.
            let start = ContinuousClock.now
            let found = try await ConversionService(engine: ScriptedEngine([[]]), store: store).convert("あ")
            #expect(found.candidates.count == 500 && ContinuousClock.now - start < .seconds(1))
            try Data("い,最後\n".utf8).write(to: file)
            await model.prepareDictionaryImport(from: file); #expect(await model.importDictionary())
            model.dictionaryReading = "よみ"; model.dictionarySurface = "語\u{1B}"
            #expect(await model.saveEntry() == false && model.statusIsError)
        }
    }
    @Test func spreadsheetsGetNoFormulas() throws {
        let words = [("しき", "=1+1", ""), ("め", "@name", ""), ("でんわ", "+81", "-1"), ("ぜんかく", "＝１", ""), ("たぶ", "\t=1", ""), ("ふつう", "a=b", "普通")]
        let entries = try words.map { DictionaryEntry(key: try CandidateKey(reading: $0.0, surface: $0.1), annotation: $0.2) }
        #expect(DictionaryTable.formulaCount(entries) == 5)
        let plain = try DictionaryTable(DictionaryTable.csv(entries), fileName: "a").preview()
        #expect(plain.entries.map(\.key.surface) == words.map(\.1))
        let safe = try DictionaryTable(DictionaryTable.csv(entries, forSpreadsheets: true), fileName: "a").preview()
        #expect(DictionaryTable.formulaCount(safe.entries) == 0 && safe.entries.last?.key.surface == "a=b" && safe.entries.first?.key.surface == "'=1+1")
    }
}
