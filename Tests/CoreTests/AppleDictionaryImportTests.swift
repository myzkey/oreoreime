import Foundation
import Testing
import CSQLite
import Domain
import Application
import Infrastructure
@testable import SettingsFeature

private let appleDictionaryFixture = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
    .deletingLastPathComponent().appendingPathComponent("Fixtures/apple-user-dictionary.plist")
private func applePlist(_ rows: Any, format: PropertyListSerialization.PropertyListFormat = .xml) throws -> Data {
    try PropertyListSerialization.data(fromPropertyList: rows, format: format, options: 0)
}

@Suite("Appleユーザ辞書の取り込み", .timeLimit(.minutes(1))) @MainActor struct AppleDictionaryImportTests {
    @Test(arguments: [PropertyListSerialization.PropertyListFormat.xml, .binary])
    func supportsAppleRecordsAndPreservesPhrases(format: PropertyListSerialization.PropertyListFormat) throws {
        let phrase = "  一行目\n二行目😀 & < > '  "
        let data = try applePlist([
            ["shortcut": " ﾃﾞｰﾀ ", "phrase": phrase],
            ["shortcut": "でーた", "phrase": phrase],
            ["shortcut": "ＡＢＣ", "phrase": "英語の読み"],
            ["shortcut": "が", "phrase": "か\u{3099}"],
        ], format: format)
        let preview = try AppleDictionaryImporter.parse(data, fileName: "合成辞書.plist")
        #expect(preview.totalCount == 4 && preview.entries.count == 3 && preview.duplicateCount == 1 && preview.issues.isEmpty)
        #expect(preview.entries[0].key.reading == "でーた" && preview.entries[0].key.surface == phrase)
        #expect(preview.entries[1].key.reading == "ABC" && preview.entries[2].key.surface == "が")
    }
    @Test func skippedRowsHaveReasonsAndSourcePositions() throws {
        let data = try applePlist([
            ["shortcut": "", "phrase": "読みなし"],
            ["shortcut": "よみ", "phrase": "   "],
            ["shortcut": 123, "phrase": "型違い"],
            ["shortcut": "よ\nみ", "phrase": "改行読み"],
            ["shortcut": "よみ", "phrase": "途中\0以降"],
            ["shortcut": String(repeating: "あ", count: 257), "phrase": "長すぎる読み"],
            ["shortcut": "せいじょう", "phrase": "正常"],
        ] as [[String: Any]], format: .binary)
        let preview = try AppleDictionaryImporter.parse(data, fileName: "合成.plist")
        #expect(preview.entries.map(\.key.surface) == ["正常"])
        #expect(preview.issues.map(\.id) == [1, 2, 3, 4, 5, 6])
        #expect(preview.issues[0].reason == "読みがありません")
        #expect(preview.issues[4].reason.contains("制御文字"))
    }
    @Test func rejectsInvalidFileRootAndOversizedInput() throws {
        for data in [Data("not a plist".utf8), try applePlist(["phrase": "辞書ではない設定ファイル"])] {
            #expect(throws: AppleDictionaryImportError.self) { try AppleDictionaryImporter.parse(data, fileName: "invalid.plist") }
        }
        #expect(throws: AppleDictionaryImportError.self) {
            try AppleDictionaryImporter.parse(Data(repeating: 0, count: AppleDictionaryImporter.maximumBytes + 1), fileName: "large.plist")
        }
        let excessive = try applePlist(Array(repeating: ["shortcut": "よみ", "phrase": "語句"], count: AppleDictionaryImporter.maximumEntries + 1), format: .binary)
        #expect(throws: AppleDictionaryImportError.self) { try AppleDictionaryImporter.parse(excessive, fileName: "many.plist") }
        #expect(try AppleDictionaryImporter.parse(applePlist([]), fileName: "empty.plist").entries.isEmpty)
    }
    @Test func previewCancelFailureAndEmptyImportNeverWrite() async throws {
        try await withTestStore { store, url in
            let model = SettingsModel(store: store)
            model.dictionaryReading = "未保存の読み"; model.dictionarySurface = "未保存の表記"
            await model.prepareAppleDictionaryImport(from: appleDictionaryFixture)
            #expect(model.dictionaryImportNewCount == 3 && model.appleDictionaryImport?.duplicateCount == 1)
            #expect(await store.snapshot().dictionary.isEmpty)
            model.cancelDictionaryImport()
            #expect(model.appleDictionaryImport == nil); #expect(await model.importAppleDictionary() == false)
            #expect(model.dictionaryReading == "未保存の読み" && model.dictionarySurface == "未保存の表記")
            let invalid = url.deletingLastPathComponent().appendingPathComponent("invalid.plist")
            try Data("broken".utf8).write(to: invalid)
            await model.prepareAppleDictionaryImport(from: invalid)
            #expect(!model.dictionaryImportError.isEmpty && model.appleDictionaryImport == nil)
            model.dismissDictionaryImportError(); #expect(model.dictionaryImportError.isEmpty)
            await model.prepareAppleDictionaryImport(from: invalid.appendingPathComponent("missing"))
            #expect(!model.dictionaryImportError.isEmpty && !model.busy)
            try applePlist([]).write(to: invalid)
            await model.prepareAppleDictionaryImport(from: invalid)
            #expect(model.dictionaryImportNewCount == 0); #expect(await model.importAppleDictionary() == false)
            #expect(await store.snapshot().dictionary.isEmpty)
        }
    }
    @Test func appendsAtomicallyPreservesDuplicatesAndFeedsConversion() async throws {
        try await withTestStore { store, url in
            let key = try CandidateKey(reading: "そしき", surface: "組織")
            let existing = DictionaryEntry(key: key, annotation: "既存の注釈")
            try await store.saveEntry(existing)
            try await store.setRule(CandidateRule(key: key, kind: .block))
            try await store.setLearning(enabled: true, applications: ["test.apple"], useSaved: true)
            let dataKey = try CandidateKey(reading: "でーた", surface: "データ")
            try await store.recordConfirmation(dataKey, application: "test.apple", secure: false)
            let model = SettingsModel(store: store)
            await model.prepareAppleDictionaryImport(from: appleDictionaryFixture)
            #expect(model.dictionaryImportNewCount == 2)
            // A confirmation-time concurrent edit must also survive the import.
            let concurrent = DictionaryEntry(key: dataKey, annotation: "プレビュー後に保存")
            try await store.saveEntry(concurrent)
            model.dictionarySearch = "以前の検索"
            #expect(await model.importAppleDictionary())
            #expect(model.appleDictionaryImport == nil && model.dictionarySearch.isEmpty)
            #expect(model.status.contains("1件を取り込みました") && model.status.contains("登録済み2件"))
            #expect(model.snapshot.dictionary.count == 3 && model.snapshot.dictionary.contains(existing) && model.snapshot.dictionary.contains(concurrent))
            #expect(model.snapshot.isBlocked(key) && model.snapshot.statistics[dataKey]?.positiveCount == 1)
            let service = ConversionService(engine: ScriptedEngine(), store: store)
            #expect(try await service.convert("でーた").candidates.contains { $0.key == dataKey })
            #expect(try await service.convert("そしき").candidates.isEmpty)
            let reopened = try SQLiteStore(url: url)
            #expect(await reopened.snapshot().dictionary == model.snapshot.dictionary)
            await reopened.close()
            await model.prepareAppleDictionaryImport(from: appleDictionaryFixture)
            #expect(model.dictionaryImportNewCount == 0); #expect(await model.importAppleDictionary() == false)
        }
    }
    @Test func failedBatchRollsBackDiskAndCacheThenCanRetry() async throws {
        try await withTestStore { store, url in
            var connection: OpaquePointer?
            #expect(sqlite3_open(url.path, &connection) == SQLITE_OK)
            defer { sqlite3_close(connection) }
            #expect(sqlite3_exec(connection, "CREATE TRIGGER fail_import BEFORE INSERT ON user_dictionary WHEN NEW.reading='でーた' BEGIN SELECT RAISE(ABORT,'synthetic failure'); END", nil, nil, nil) == SQLITE_OK)
            let model = SettingsModel(store: store)
            await model.prepareAppleDictionaryImport(from: appleDictionaryFixture)
            let before = model.snapshot.revision
            #expect(await model.importAppleDictionary() == false)
            #expect(model.statusIsError && model.appleDictionaryImport != nil && !model.busy)
            #expect(await store.snapshot().dictionary.isEmpty && model.snapshot.revision == before)
            let reopened = try SQLiteStore(url: url)
            #expect(await reopened.snapshot().dictionary.isEmpty); await reopened.close()
            #expect(sqlite3_exec(connection, "DROP TRIGGER fail_import", nil, nil, nil) == SQLITE_OK)
            #expect(await model.importAppleDictionary())
            #expect(!model.statusIsError && model.snapshot.dictionary.count == 3)
        }
    }
}
