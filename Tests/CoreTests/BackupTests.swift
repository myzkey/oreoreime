import Foundation
import Testing
import CSQLite
import Domain
import Application
import Infrastructure
@testable import SettingsFeature

@MainActor private func withStore(_ body: @MainActor (SQLiteStore, URL) async throws -> Void) async throws {
    let directory = FileManager.default.temporaryDirectory.appendingPathComponent("oreoreime-backup-\(UUID())")
    defer { try? FileManager.default.removeItem(at: directory) }
    let url = directory.appendingPathComponent("test.sqlite3"), store = try SQLiteStore(url: url)
    do { try await body(store, url) } catch { await store.close(); throw error }
    await store.close()
}
@MainActor private func withPreferences(_ body: @MainActor (UserDefaults) async throws -> Void) async throws {
    let name = "oreoreime-backup-test-\(UUID())", preferences = try #require(UserDefaults(suiteName: name))
    defer { preferences.removePersistentDomain(forName: name) }
    try await body(preferences)
}
/// Files in the older, plain form, which can still be written and read.
@MainActor private func plainExporter(_ store: SQLiteStore, _ preferences: UserDefaults) -> SettingsModel {
    let model = SettingsModel(store: store, preferences: preferences); model.backupEncrypts = false; return model
}
private func contents(_ policy: PolicySnapshot) -> [String] {
    (policy.dictionary.map { "辞書 \($0.key.reading) \($0.key.surface) \($0.annotation)" }
        + policy.rules.values.map { "規則 \($0.key.reading) \($0.key.surface) \($0.kind.rawValue) \($0.weight) \($0.enabled)" }
        + policy.statistics.values.map { "学習 \($0.key.reading) \($0.key.surface) \($0.positiveCount) \($0.negativeCount)" }).sorted()
}
private func file(_ body: String, version: Int = 1) -> Data { Data(#"{"format":"OreoreIME backup","version":\#(version),"dictionary":[],"rules":[]\#(body)}"#.utf8) }

@Suite("バックアップと復元", .timeLimit(.minutes(1))) @MainActor struct BackupTests {
    private func fill(_ store: SQLiteStore) async throws {
        try await store.setLearning(enabled: true, applications: ["test.app"], everywhere: false, useSaved: true)
        try await store.saveEntry(DictionaryEntry(key: testKey("組\n織\"😀", reading: "そしき"), annotation: "社内"))
        try await store.saveEntry(DictionaryEntry(key: testKey("データ", reading: "でーた")))
        try await store.setRule(CandidateRule(key: testKey("デー他", reading: "でーた"), kind: .block))
        try await store.setRule(CandidateRule(key: testKey("変換", reading: "へんかん"), kind: .boost, weight: 2, enabled: false))
        for _ in 0..<2 { try await store.recordConfirmation(testKey("宮崎", reading: "みやざき"), passedOver: [testKey("宮﨑", reading: "みやざき")], application: "test.app", secure: false) }
    }
    private func choose(_ preferences: UserDefaults) throws {
        preferences.set(false, forKey: "AutomaticSuggestionsEnabled"); preferences.set("always", forKey: LiveConversionMode.key)
        preferences.set(false, forKey: Misreading.preferenceKey)
        preferences.set(0.3, forKey: CandidateAppearance.transparencyKey)
        preferences.set(try RomanTable.standard.setting([".": "．"]).encoded(), forKey: RomanTable.preferenceKey)
        preferences.set(CandidateShortcuts(block: .init(code: 51, modifiers: .shift), keys: [.confirm: .init(code: 46, modifiers: .control)]).encoded(), forKey: CandidateShortcuts.preferenceKey)
        preferences.set("秘密", forKey: "SomeAPIKey")
    }
    @Test(arguments: [true, false]) func everythingMovesToAnotherMac(includingLearning: Bool) async throws {
        try await withPreferences { source in try await withPreferences { target in
            try await withStore { old, oldURL in try await withStore { new, _ in
                try await fill(old); try choose(source)
                let url = oldURL.deletingLastPathComponent().appendingPathComponent("backup.json")
                await plainExporter(old, source).exportBackup(to: url, includingLearning: includingLearning)
                let text = try String(contentsOf: url, encoding: .utf8)
                #expect(!text.contains("秘密") && !text.contains("APIKey") && text.contains("宮崎") == includingLearning)
                #expect(try FileManager.default.attributesOfItem(atPath: url.path)[.posixPermissions] as? Int == 0o600)
                let model = SettingsModel(store: new, preferences: target)
                await model.prepareRestore(from: url)
                #expect(model.restoreCounts.entries.added == 2 && model.restoreCounts.rules.added == 2 && model.restoreCounts.history.added == (includingLearning ? 2 : 0))
                #expect(await model.restoreBackup())
                let expected = contents(await old.snapshot()).filter { includingLearning || !$0.hasPrefix("学習") }
                #expect(contents(await new.snapshot()) == expected && model.backupPreview == nil && !model.statusIsError)
                let learning = await new.settingsSnapshot()
                #expect(!learning.learnsEverywhere && learning.allowedApplications == ["test.app"] && model.applications == "test.app")
                for key in ["AutomaticSuggestionsEnabled", Misreading.preferenceKey, LiveConversionMode.key, CandidateAppearance.transparencyKey] {
                    #expect(target.object(forKey: key) as? NSObject == source.object(forKey: key) as? NSObject, "\(key)")
                }
                #expect(RomanTable.decode(target.string(forKey: RomanTable.preferenceKey)).custom == [".": "．"])
                #expect(CandidateShortcuts.decode(target.string(forKey: CandidateShortcuts.preferenceKey)).block.modifiers == .shift)
                #expect(CandidateShortcuts.decode(target.string(forKey: CandidateShortcuts.preferenceKey)).keys == [.confirm: .init(code: 46, modifiers: .control)])
                #expect(target.object(forKey: "SomeAPIKey") == nil && target.object(forKey: CandidateAppearance.animationKey) == nil)
                // A second time changes nothing.
                await model.prepareRestore(from: url)
                #expect(model.restoreCounts.entries == RestoreCount(added: 0, same: 2, conflicting: 0) && model.restoreCounts.rules.same == 2)
                #expect(await model.restoreBackup()); #expect(contents(await new.snapshot()) == expected)
            } }
        } }
    }
    @Test(arguments: [false, true]) func mergingKeepsWhatIsHereAndResolvesConflicts(preferringBackup: Bool) async throws {
        try await withPreferences { preferences in try await withStore { old, url in try await withStore { new, _ in
            try await fill(old)
            let backup = url.deletingLastPathComponent().appendingPathComponent("backup.json")
            await plainExporter(old, preferences).exportBackup(to: backup, includingLearning: true)
            try await new.saveEntry(DictionaryEntry(key: testKey("データ", reading: "でーた"), annotation: "手元"))
            try await new.saveEntry(DictionaryEntry(key: testKey("手元だけ", reading: "てもと")))
            try await new.setRule(CandidateRule(key: testKey("デー他", reading: "でーた"), kind: .pin))
            for _ in 0..<5 { try await new.recordConfirmation(testKey("宮崎", reading: "みやざき"), application: "x", secure: false) }
            let model = SettingsModel(store: new, preferences: preferences)
            await model.prepareRestore(from: backup)
            #expect(model.restoreCounts.entries == RestoreCount(added: 1, same: 0, conflicting: 1) && model.restoreCounts.rules == RestoreCount(added: 1, same: 0, conflicting: 1))
            model.restoreOptions.preferringBackup = preferringBackup; model.restoreOptions.settings = false
            #expect(await model.restoreBackup())
            let found = contents(await new.snapshot())
            #expect(found.count == 7 && found.contains("辞書 てもと 手元だけ ") && found.contains("学習 みやざき 宮崎 5 0") && found.contains("学習 みやざき 宮﨑 0 2"))
            #expect(found.contains(preferringBackup ? "辞書 でーた データ " : "辞書 でーた データ 手元"))
            #expect(found.contains(preferringBackup ? "規則 でーた デー他 block 0 true" : "規則 でーた デー他 pin 0 true"))
            #expect(await new.settingsSnapshot().learnsEverywhere)
        } } }
    }
    @Test func replacingNeedsConfirmationAndRemovesTheRest() async throws {
        try await withPreferences { preferences in try await withStore { old, url in try await withStore { new, _ in
            try await fill(old)
            let backup = url.deletingLastPathComponent().appendingPathComponent("backup.json")
            await plainExporter(old, preferences).exportBackup(to: backup, includingLearning: false)
            try await new.saveEntry(DictionaryEntry(key: testKey("手元だけ", reading: "てもと")))
            try await new.recordConfirmation(testKey("履歴", reading: "りれき"), application: "x", secure: false)
            preferences.set(0.9, forKey: CandidateAppearance.transparencyKey)
            let model = SettingsModel(store: new, preferences: preferences)
            await model.prepareRestore(from: backup); model.restoreOptions.replacing = true
            let before = contents(await new.snapshot())
            #expect(await model.restoreBackup() == false); #expect(contents(await new.snapshot()) == before && model.backupPreview != nil)
            #expect(await model.restoreBackup(confirmed: true))
            // The file has no history, so the history here is kept.
            #expect(contents(await new.snapshot()) == (contents(await old.snapshot()).filter { !$0.hasPrefix("学習") } + ["学習 りれき 履歴 1 0"]).sorted())
            #expect(preferences.object(forKey: CandidateAppearance.transparencyKey) == nil && !model.canUndoRule)
        } } }
    }
    @Test func aFailedRestoreChangesNothing() async throws {
        try await withPreferences { preferences in try await withStore { store, url in
            try await fill(store)
            let backup = url.deletingLastPathComponent().appendingPathComponent("backup.json"), model = SettingsModel(store: store, preferences: preferences)
            preferences.set(0.3, forKey: CandidateAppearance.transparencyKey)
            model.backupEncrypts = false
            await model.exportBackup(to: backup, includingLearning: true)
            preferences.set(0.9, forKey: CandidateAppearance.transparencyKey)
            var connection: OpaquePointer?
            #expect(sqlite3_open(url.path, &connection) == SQLITE_OK); defer { sqlite3_close(connection) }
            #expect(sqlite3_exec(connection, "CREATE TRIGGER fail_restore BEFORE INSERT ON candidate_statistics BEGIN SELECT RAISE(ABORT,'synthetic failure'); END", nil, nil, nil) == SQLITE_OK)
            let before = contents(await store.snapshot())
            await model.prepareRestore(from: backup); model.restoreOptions.replacing = true
            #expect(await model.restoreBackup(confirmed: true) == false)
            #expect(model.statusIsError && model.backupPreview != nil); #expect(contents(await store.snapshot()) == before)
            #expect(preferences.double(forKey: CandidateAppearance.transparencyKey) == 0.9)
            let reopened = try SQLiteStore(url: url); #expect(contents(await reopened.snapshot()) == before); await reopened.close()
        } }
    }
    @Test func damagedAndUnknownFilesAreRefused() async throws {
        for data in [Data(), Data("{".utf8), Data("[]".utf8), Data(#"{"format":"other","version":1}"#.utf8), Data(#"{"format":"OreoreIME backup","version":1}"#.utf8), file("", version: 0)] {
            #expect(throws: BackupError.notABackup) { try Backup(data) }
        }
        #expect(throws: BackupError.newerVersion) { try Backup(file("", version: 2)) }
        #expect(throws: BackupError.newerVersion) { try Backup(Data(#"{"format":"OreoreIME backup","version":3,"words":{}}"#.utf8)) }
        #expect(throws: BackupError.tooLarge) { try Backup(Data(count: Backup.maximumBytes + 1)) }
        try await withPreferences { preferences in try await withStore { store, url in
            try await fill(store)
            let bad = url.deletingLastPathComponent().appendingPathComponent("bad.json"); try Data("{}".utf8).write(to: bad)
            let model = SettingsModel(store: store, preferences: preferences), before = contents(await store.snapshot())
            for target in [bad, bad.appendingPathComponent("missing")] {
                await model.prepareRestore(from: target)
                #expect(!model.backupError.isEmpty && model.backupPreview == nil); #expect(await model.restoreBackup(confirmed: true) == false)
                model.dismissBackupError()
            }
            #expect(contents(await store.snapshot()) == before)
        } }
    }
    @Test func unusableRecordsAreCountedAndLeftOut() throws {
        let long = String(repeating: "あ", count: 257)
        let backup = try Backup(Data("""
        {"format":"OreoreIME backup","version":1,"future":1,
         "dictionary":[{"reading":"そしき","surface":"組織"},{"reading":"ソシキ","surface":"組織","annotation":"重複"},{"reading":"","surface":"空"},{"reading":1},"文字",{"reading":"\(long)","surface":"長い"}],
         "rules":[{"reading":"あ","surface":"亜","kind":"pin","weight":0,"enabled":true},{"reading":"い","surface":"胃","kind":"pin","weight":2,"enabled":true},{"reading":"う","surface":"鵜","kind":"unknown","weight":0,"enabled":true}],
         "learning":[{"reading":"え","surface":"絵","chosen":2,"passedOver":0},{"reading":"え","surface":"江","chosen":-1,"passedOver":0}],
         "settings":{"panelTransparency":7,"liveConversion":"sometimes","panelAnimation":false,"romanTable":{"version":1,"custom":{"k":"ぬ"}},"learningApplications":["a\\nb"]}}
        """.utf8))
        #expect(backup.entries.map(\.key.surface) == ["組織"] && backup.rules.map(\.key.surface) == ["亜"] && backup.statistics?.count == 1)
        #expect(backup.duplicateCount == 1 && backup.invalidCount == 4 + 2 + 1 + 4)
        #expect(backup.settings.panelAnimation == false && backup.settings.panelTransparency == nil && backup.settings.romanTable == nil && backup.settings.learningApplications == nil)
    }
    /// Kana input was taken out; what an older version saved for it is left alone and never moves.
    @Test func theRemovedKanaInputSettingIsIgnored() async throws {
        try await withPreferences { preferences in try await withStore { store, url in
            preferences.set("kana", forKey: "KeyboardInput")
            let exported = url.deletingLastPathComponent().appendingPathComponent("backup.json")
            await plainExporter(store, preferences).exportBackup(to: exported, includingLearning: false)
            #expect(try !String(contentsOf: exported, encoding: .utf8).contains("KeyboardInput"))
            let backup = try Backup(file(#","settings":{"keyboardInput":"kana","KeyboardInput":"kana","panelAnimation":false}"#))
            #expect(backup.invalidCount == 0 && backup.settings.panelAnimation == false)
            preferences.removeObject(forKey: "KeyboardInput")
            backup.settings.apply(to: preferences, replacing: true)
            #expect(preferences.object(forKey: "KeyboardInput") == nil)
        } }
    }
    /// Laying candidates side by side was taken out. Older backups with it still restore,
    /// new ones leave it out, and what is stored here stays as it was and does nothing.
    @Test func theRemovedHorizontalLayoutIsIgnored() async throws {
        try await withPreferences { preferences in try await withStore { store, url in
            let key = Preferences.retiredPanelHorizontal.key
            preferences.set(true, forKey: key)
            #expect(CandidateAppearance(preferences: preferences) == CandidateAppearance())
            let exported = url.deletingLastPathComponent().appendingPathComponent("backup.json")
            await plainExporter(store, preferences).exportBackup(to: exported, includingLearning: false)
            let text = try String(contentsOf: exported, encoding: .utf8)
            #expect(!text.contains("panelHorizontal") && !text.contains(key))
            let backup = try Backup(file(#","settings":{"panelHorizontal":false,"panelAnimation":false}"#))
            #expect(backup.invalidCount == 0 && backup.settings.panelAnimation == false)
            backup.settings.apply(to: preferences, replacing: true)
            #expect(preferences.object(forKey: key) as? Bool == true && preferences.object(forKey: Preferences.panelAnimation.key) as? Bool == false)
        } }
    }
}
