import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import SettingsFeature

private func table(_ text: String, name: String = "合成.csv") throws -> DictionaryTable { try DictionaryTable(Data(text.utf8), fileName: name) }
private func words(_ preview: DictionaryImportPreview) -> [[String]] { preview.entries.map { [$0.key.reading, $0.key.surface, $0.annotation] } }

@Suite("CSV・TSVの取り込みと書き出し", .timeLimit(.minutes(1))) @MainActor struct DictionaryTableTests {
    @Test func quotedFieldsKeepTheirContents() throws {
        let found = try table("\u{FEFF}読み,表記,注釈\r\nてすと,\"一行目\r\n二行目\",\"a,b\"\r\nいんよう,\"\"\"引用\"\"\",\r\nたぶ,\"左\t右\",注\r\n").preview()
        #expect(words(found) == [["てすと", "一行目\r\n二行目", "a,b"], ["いんよう", "\"引用\"", ""], ["たぶ", "左\t右", "注"]])
        #expect(found.totalCount == 3 && found.issues.isEmpty)
    }
    @Test func columnsAreFoundByNameInAnyOrder() throws {
        let found = try table("品詞\t表記\tコメント\tよみ\n名詞\t組織\tメモ\tｿｼｷ\n")
        #expect(found.hasHeader && found.columns == .init(reading: 3, surface: 1, annotation: 2))
        #expect(try words(found.preview()) == [["そしき", "組織", "メモ"]])
    }
    @Test func otherInputMethodsFiles() throws {
        let google = try table("すらっく\tSlack\t固有名詞\t連絡用\nいんち\t\"\t名詞\t\n", name: "a.txt")
        #expect(!google.hasHeader && google.columns.annotation == 3)
        #expect(try words(google.preview()) == [["すらっく", "Slack", "連絡用"], ["いんち", "\"", ""]])
        var microsoft = Data([0xFF, 0xFE])
        microsoft.append(try #require("!Microsoft IME Dictionary Tool\r\n!Version:\r\n\r\nそしき\t組織\t名詞\r\nみやざき\t宮崎\t地名その他\r\n".data(using: .utf16LittleEndian)))
        let found = try DictionaryTable(microsoft, fileName: "ms.txt")
        #expect(found.columns.annotation == nil)
        #expect(try words(found.preview()) == [["そしき", "組織", ""], ["みやざき", "宮崎", ""]])
        #expect(try words(table("そしき,組織,社内\n").preview()) == [["そしき", "組織", "社内"]])
    }
    @Test func badRowsAreCountedWithTheirLines() throws {
        let found = try table("読み,表記\nそしき,\"組\n織\"\n\nそしき\n,表記だけ\nよみ, \nそしき,組織\nｿｼｷ,組織\n").preview()
        #expect(found.issues.map(\.id) == [5, 6, 7] && found.duplicateCount == 1)
        #expect(found.entries.count == 2 && found.totalCount == found.entries.count + found.duplicateCount + found.issues.count)
    }
    @Test func unreadableFilesAreRefused() throws {
        #expect(throws: DictionaryImportError.self) { try table("そしき,\"組織\nでーた,データ\n") }
        #expect(throws: DictionaryImportError.self) { try table("区切りのない文章\n") }
        #expect(throws: DictionaryImportError.self) { try table("") }
        #expect(throws: DictionaryImportError.self) { try DictionaryTable(#require("そしき,組織".data(using: .shiftJIS)), fileName: "sjis.csv") }
        #expect(throws: DictionaryImportError.self) { try DictionaryTable(Data(repeating: 0x61, count: DictionaryImporter.maximumBytes + 1), fileName: "large.csv") }
        let row = "そしき,組織\n"
        #expect(throws: DictionaryImportError.self) { try table(String(repeating: row, count: DictionaryImporter.maximumEntries + 1)) }
        #expect(try table("読み,表記\n" + String(repeating: row, count: DictionaryImporter.maximumEntries)).preview().totalCount == DictionaryImporter.maximumEntries)
    }
    @Test func everythingWrittenOutCanBeReadBack() throws {
        let entries = try [("そしき", "組織", ""), ("いんよう", "\"引用\"", "a,b"), ("かいぎょう", "一行目\n二行目", "注\t釈"), ("くうはく", "  前後  ", "#1"),
                           ("#", "!記号", ""), ("ABC", "英語😀", "が"), ("=", "=1+1", "'")].map {
            DictionaryEntry(key: try CandidateKey(reading: $0.0, surface: $0.1), annotation: $0.2)
        }
        let found = try DictionaryTable(DictionaryTable.csv(entries), fileName: "往復.csv").preview()
        #expect(words(found) == entries.map { [$0.key.reading, $0.key.surface, $0.annotation] } && found.issues.isEmpty)
        #expect(try DictionaryTable(DictionaryTable.csv([]), fileName: "空.csv").preview().entries.isEmpty)
    }
    @Test func thePreviewPredictsWhatIsWritten() async throws {
        try await withTestStore { store, url in
            let kept = DictionaryEntry(key: try CandidateKey(reading: "そしき", surface: "組織"), annotation: "既存")
            let plain = DictionaryEntry(key: try CandidateKey(reading: "でーた", surface: "データ"), annotation: "残る")
            try await store.saveEntry(kept); try await store.saveEntry(plain)
            let file = url.deletingLastPathComponent().appendingPathComponent("words.csv")
            try Data("組織,そしき,新しい注釈\nデータ,でーた,\n変換,へんかん,追加\n".utf8).write(to: file)
            let model = SettingsModel(store: store)
            await model.prepareDictionaryImport(from: file)
            #expect(model.dictionaryImportNewCount == 3)
            let id = model.dictionaryImport?.id
            await model.assignImportColumns(.init(reading: 1, surface: 0, annotation: 2), hasHeader: false)
            #expect(model.dictionaryImport?.id == id && model.dictionaryImportNewCount == 1 && model.dictionaryImportUpdatedKeys.isEmpty)
            await model.assignImportColumns(.init(reading: 1, surface: 0, annotation: 2), hasHeader: true)
            #expect(model.dictionaryImport?.totalCount == 2)
            await model.assignImportColumns(.init(reading: 1, surface: 0, annotation: 2), hasHeader: false)
            model.importReplacesAnnotations = true
            #expect(model.dictionaryImportUpdatedKeys == [kept.key])
            #expect(await model.importDictionary())
            #expect(model.status == "1件を取り込みました（登録済み1件をスキップ・注釈を更新1件）")
            let saved = await store.snapshot().dictionary
            #expect(saved.count == 3 && saved.contains(plain) && saved.contains(DictionaryEntry(id: kept.id, key: kept.key, annotation: "新しい注釈")))
            // Write it out, clear the dictionary and read it back.
            await model.exportDictionary(to: file); #expect(model.status == "3件を書き出しました")
            for entry in saved { try await store.removeEntry(entry.id) }
            await model.prepareDictionaryImport(from: file); #expect(!model.importReplacesAnnotations && model.dictionaryImportNewCount == 3)
            #expect(await model.importDictionary())
            #expect(Set(await store.snapshot().dictionary.map { "\($0.key) \($0.annotation)" }) == Set(saved.map { "\($0.key) \($0.annotation)" }))
        }
    }
}
