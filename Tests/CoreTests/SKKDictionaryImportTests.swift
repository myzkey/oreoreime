import Foundation
import Testing
import CSQLite
import Domain
import Application
import Infrastructure
@testable import SettingsFeature

/// Written for these tests, in the layout of a public SKK dictionary.
private let skkFixture = """
;; -*- mode: fundamental; coding: utf-8 -*-
;; Test dictionary for OreoreIME.
;; Copyright (C) 2026 Example Dictionary Project
;;
;; This program is free software; you can redistribute it and/or modify
;; it under the terms of the GNU General Public License as published by
;; the Free Software Foundation; either version 2, or (at your option)
;; any later version.
;;
;; okuri-ari entries.
はしr /走/
;; okuri-nasi entries.
けいやくしょ /契約書;法律/
そうむ /総務/総務;重複/
ゆーあーるえる /(concat "https:\\057\\057example.org")/
きょう /(skk-current-date)/今日/
お> /御/
#ねん /#1年/
みかk /未完/
ほうりつ /法律/[る/法る/]/
こわれた /閉じていない
\u{3000}
"""

private func skk(_ text: String, name: String = "SKK-JISYO.test") throws -> DictionaryImportPreview {
    try DictionaryImporter.read(Data(text.utf8), fileName: name)
}

@Suite("SKK辞書と出典の記録", .timeLimit(.minutes(1))) @MainActor struct SKKDictionaryImportTests {
    @Test func readsWordsAndLeavesOutWhatItCannotUse() throws {
        let found = try skk(skkFixture)
        #expect(found.format == .skk && found.table == nil)
        #expect(found.entries.map { [$0.key.reading, $0.key.surface, $0.annotation] } == [
            ["けいやくしょ", "契約書", "法律"], ["そうむ", "総務", ""], ["ゆーあーるえる", "https://example.org", ""], ["きょう", "今日", ""], ["ほうりつ", "法律", ""],
        ])
        #expect(found.duplicateCount == 1)
        #expect(found.issues.map(\.id) == [11, 16, 17, 18, 19, 20, 21])
        #expect(found.issues.map(\.reason) == [
            "送りがなのある見出しは取り込みません", "式で書かれた候補は取り込みません", "接頭語・接尾語の見出しは取り込みません",
            "数字を置き換える見出しは取り込みません", "送りがなのある見出しは取り込みません", "送りがなごとの候補は取り込みません",
            "SKK辞書の行の形式が正しくありません",
        ])
        #expect(found.totalCount == found.entries.count + found.duplicateCount + found.issues.count)
        #expect(found.issueSummary.first?.reason == "送りがなのある見出しは取り込みません" && found.issueSummary.first?.count == 2)
        // 「法律」 is left in, the candidates for its ending are not.
        #expect(!found.entries.contains { $0.key.surface == "法る" })
    }
    @Test func readsWhereTheFileCameFrom() throws {
        let found = try skk(skkFixture)
        #expect(found.source.license == "GPL-2.0-or-later" && found.source.notice == "Copyright (C) 2026 Example Dictionary Project")
        #expect(found.source.url.isEmpty && found.sha256 == SHA256Digest.hex(Data(skkFixture.utf8)))
        let table = try DictionaryImporter.read(Data("# source: https://example.org/words.tsv\n# version: 2026-01\n# license: CC0-1.0\n# copyright: Example\nけいやく\t契約\t名詞\n".utf8), fileName: "words.tsv")
        #expect(table.format == .tsv && table.entries.map(\.key.surface) == ["契約"] && table.entries[0].annotation.isEmpty)
        #expect(table.source == DictionarySourceDraft(url: "https://example.org/words.tsv", version: "2026-01", license: "CC0-1.0", notice: "Example"))
        #expect(try DictionaryImporter.read(Data("よみ,表記\nけいやく,契約\n".utf8), fileName: "words.csv").format == .csv)
    }
    @Test func readsEUCJPAndRefusesOtherEncodings() throws {
        let data = try #require(";; okuri-nasi entries.\nけいやく /契約/\n".data(using: .japaneseEUC))
        #expect(String(data: data, encoding: .utf8) == nil)
        #expect(try DictionaryImporter.read(data, fileName: "SKK-JISYO.euc").entries.map(\.key.surface) == ["契約"])
        let broken = Data([0x8F, 0xFF, 0xFE, 0x20, 0x2F, 0xA4, 0x2F, 0x0A])
        #expect(throws: DictionaryImportError.self) { try DictionaryImporter.read(broken, fileName: "SKK-JISYO.broken") }
    }
    @Test func onlyTheLayoutOfSKKIsReadAsSKK() throws {
        #expect(SKKDictionaryImporter.recognizes("けいやく /契約/\nほう /法/\n"))
        for text in ["よみ,表記\nけいやく,契約\n", "けいやく\t契約\n", "# note: x y\nけいやく\t契約\n", "けいやく 契約\n", ""] {
            #expect(!SKKDictionaryImporter.recognizes(text), "\(text)")
        }
        // Lisp is never run: only plain strings are taken out of it.
        #expect(SKKDictionaryImporter.literal("(株)") == "(株)")
        #expect(SKKDictionaryImporter.literal("(concat \"a\\073b\" \"c\")") == "a;bc")
        for form in ["(concat \"a\" (shell-command \"x\"))", "(concat \"a)", "(eval 1)", "(concat)", "(concat \"\")"] {
            #expect(SKKDictionaryImporter.literal(form) == nil, "\(form)")
        }
        #expect(SKKDictionaryImporter.isOkuriAri("あるk") && !SKKDictionaryImporter.isOkuriAri("cpu") && !SKKDictionaryImporter.isOkuriAri("k"))
    }
    @Test func limitsAreTheSameAsForOtherFiles() throws {
        let many = (0...DictionaryImporter.maximumEntries).map { "よみ /語\($0)/" }.joined(separator: "\n")
        #expect(throws: DictionaryImportError.self) { try skk(many) }
        let wide = "よみ /" + (0...DictionaryImporter.maximumEntries).map { "語\($0)" }.joined(separator: "/") + "/"
        #expect(throws: DictionaryImportError.self) { try skk(wide) }
        let found = try skk("よみ /語\u{1B}[31m/\(String(repeating: "あ", count: 10_001))/\n\(String(repeating: "よ", count: 257)) /長い読み/\n")
        #expect(found.entries.isEmpty && found.issues.count == 3)
    }
    @Test func digestMatchesKnownValues() {
        #expect(SHA256Digest.hex(Data()) == "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        #expect(SHA256Digest.hex(Data("abc".utf8)) == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        #expect(SHA256Digest.hex(Data(repeating: 0x61, count: 1_000)) == "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3")
    }
    @Test func sourceRecordsAreChecked() {
        #expect(DictionarySourceDraft(url: "https://example.org/a", notice: "一行目\n二行目").problem == nil)
        for draft in [DictionarySourceDraft(url: "javascript:alert(1)"), .init(url: "file:///etc/passwd"), .init(url: "https://"),
                      .init(license: "GPL\u{1B}[2J"), .init(notice: "a\u{07}"), .init(version: String(repeating: "1", count: 2_001))] {
            #expect(draft.problem != nil, "\(draft)")
        }
    }
    @Test func importedWordsBecomeCandidatesWithTheirSource() async throws {
        try await withTestStore { store, url in
            let kept = DictionaryEntry(key: try CandidateKey(reading: "けいやくしょ", surface: "契約書"), annotation: "自分の注釈")
            let blocked = try CandidateKey(reading: "そうむ", surface: "総務")
            try await store.saveEntry(kept)
            try await store.setRule(CandidateRule(key: blocked, kind: .block))
            let file = url.deletingLastPathComponent().appendingPathComponent("SKK-JISYO.test")
            try Data(skkFixture.utf8).write(to: file)
            let model = SettingsModel(store: store)
            await model.reload()
            #expect(model.dictionarySources.isEmpty)
            let service = ConversionService(engine: ScriptedEngine(), store: store)
            let newWord = try CandidateKey(reading: "ゆーあーるえる", surface: "https://example.org")
            let before = try await service.convert("ゆーあーるえる").candidates
            #expect(!before.contains { $0.key == newWord })
            await model.prepareDictionaryImport(from: file)
            #expect(model.importSource.license == "GPL-2.0-or-later" && model.dictionaryImportNewCount == 4)
            // A source that cannot be kept stops the import before anything is written.
            model.importSource.url = "javascript:alert(1)"
            #expect(await model.importDictionary() == false)
            #expect(model.statusIsError && model.dictionaryImport != nil)
            #expect(await store.snapshot().dictionary == [kept])
            model.importSource.url = " https://example.org/SKK-JISYO.test "; model.importSource.version = "2026-12"
            #expect(await model.importDictionary())
            #expect(model.status == "4件を取り込みました（登録済み1件をスキップ・取り込み対象外7件・ファイル内の重複1件）")
            #expect(try await service.convert("ゆーあーるえる").candidates.contains { $0.key == newWord })
            #expect(try await service.convert("そうむ").candidates.isEmpty)
            #expect(await store.snapshot().dictionary.contains(kept))
            let source = try #require(model.dictionarySources.first)
            #expect(model.dictionarySources.count == 1 && source.fileName == "SKK-JISYO.test" && source.format == "SKK")
            #expect(source.url == "https://example.org/SKK-JISYO.test" && source.version == "2026-12" && source.license == "GPL-2.0-or-later")
            #expect(source.notice.contains("Copyright") && source.sha256 == SHA256Digest.hex(Data(skkFixture.utf8)))
            #expect(source.added == 4 && source.excluded == 7)
            let reopened = try SQLiteStore(url: url)
            #expect(try await reopened.dictionarySources() == model.dictionarySources)
            await reopened.close()
        }
    }
    @Test func aFailedImportKeepsTheDictionaryAndRecordsNothing() async throws {
        try await withTestStore { store, url in
            var connection: OpaquePointer?
            #expect(sqlite3_open(url.path, &connection) == SQLITE_OK)
            defer { sqlite3_close(connection) }
            #expect(sqlite3_exec(connection, "CREATE TRIGGER fail_source BEFORE INSERT ON dictionary_sources BEGIN SELECT RAISE(ABORT,'synthetic failure'); END", nil, nil, nil) == SQLITE_OK)
            let file = url.deletingLastPathComponent().appendingPathComponent("SKK-JISYO.test")
            try Data(skkFixture.utf8).write(to: file)
            let model = SettingsModel(store: store)
            await model.prepareDictionaryImport(from: file)
            #expect(await model.importDictionary() == false)
            #expect(model.statusIsError && model.dictionarySources.isEmpty)
            #expect(await store.snapshot().dictionary.isEmpty)
            #expect(try await store.dictionarySources().isEmpty)
            #expect(sqlite3_exec(connection, "DROP TRIGGER fail_source", nil, nil, nil) == SQLITE_OK)
            #expect(await model.importDictionary())
            #expect(model.dictionarySources.count == 1)
            #expect(await store.snapshot().dictionary.count == 5)
            // Imports without a file to name, such as words typed in, record nothing.
            _ = try await store.importEntries([DictionaryEntry(key: try CandidateKey(reading: "て", surface: "手"))], replacingAnnotations: false)
            #expect(try await store.dictionarySources().count == 1)
        }
    }
}
