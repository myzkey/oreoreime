import Foundation
import Testing
import CSQLite
import Domain
import Infrastructure

@Suite("SQLite保存・学習・復旧") struct StorageContractTests {
    @Test func freshDatabaseHasPrivatePermissionsAndLearningOnEverywhere() async throws {
        try await withTestStore { store, url in
            let snapshot = await store.snapshot(), prefs = await store.settingsSnapshot()
            #expect(snapshot.rules.isEmpty && snapshot.dictionary.isEmpty && snapshot.statistics.isEmpty)
            #expect(prefs.learningEnabled && prefs.learnsEverywhere && prefs.allowedApplications.isEmpty)
            let file = try FileManager.default.attributesOfItem(atPath: url.path)
            let directory = try FileManager.default.attributesOfItem(atPath: url.deletingLastPathComponent().path)
            #expect((file[.posixPermissions] as? NSNumber)?.intValue == 0o600)
            #expect((directory[.posixPermissions] as? NSNumber)?.intValue == 0o700)
        }
    }

    @Test func ruleRemovalUndoAndEmptyUndo() async throws {
        try await withTestStore { store, _ in
            await #expect(throws: StorageError.self) { try await store.undoRule() }
            let rule = try CandidateRule(key: testKey("組織"), kind: .pin)
            try await store.setRule(rule)
            try await store.removeRule(rule.id)
            #expect(await store.snapshot().rules.isEmpty)
            let revision = await store.snapshot().revision
            try await store.removeRule(UUID())
            #expect(await store.snapshot().revision == revision)
            try await store.undoRule()
            #expect(await store.snapshot().rules[rule.key] == rule)
            await #expect(throws: StorageError.self) { try await store.undoRule() }
        }
    }

    @Test func undoIsOnlyLastOperationAndIsNotPersisted() async throws {
        try await withTestStore { store, url in
            let first = try CandidateRule(key: testKey("一"), kind: .block)
            let second = try CandidateRule(key: testKey("二"), kind: .pin)
            try await store.setRule(first); try await store.setRule(second)
            try await store.undoRule()
            #expect(await store.snapshot().rules == [first.key: first])
            let reopened = try SQLiteStore(url: url)
            #expect(await reopened.snapshot().rules == [first.key: first])
            await #expect(throws: StorageError.self) { try await reopened.undoRule() }
            await reopened.close()
        }
    }

    @Test func sameKeyUpsertRetainsIdentityAndUpdatesEnabledState() async throws {
        try await withTestStore { store, url in
            let original = try CandidateRule(key: testKey("姐式"), kind: .block)
            try await store.setRule(original)
            let replacement = try CandidateRule(key: original.key, kind: .boost, weight: 3, enabled: false)
            try await store.setRule(replacement)
            let snapshot = await store.snapshot()
            #expect(snapshot.rules.count == 1 && !snapshot.isBlocked(original.key))
            #expect(snapshot.rules[original.key]?.id == original.id)
            #expect(snapshot.rules[original.key]?.kind == .boost && snapshot.rules[original.key]?.weight == 3)
            let reopened = try SQLiteStore(url: url)
            #expect(await reopened.snapshot().rules == snapshot.rules)
            await reopened.close()
        }
    }

    @Test func dictionaryEditingDedupRemovalAndBoundSQLValues() async throws {
        try await withTestStore { store, url in
            let original = DictionaryEntry(key: try testKey("組織"), annotation: "初期")
            try await store.saveEntry(original)
            try await store.saveEntry(DictionaryEntry(key: original.key, annotation: "更新"))
            #expect(await store.snapshot().dictionary == [DictionaryEntry(id: original.id, key: original.key, annotation: "更新")])
            let unusual = DictionaryEntry(id: original.id, key: try testKey("'; DROP TABLE user_dictionary; --", reading: "てすと"), annotation: "引用'\n絵文字😀")
            try await store.saveEntry(unusual)
            #expect(await store.snapshot().dictionary == [unusual])
            let reopened = try SQLiteStore(url: url)
            #expect(await reopened.snapshot().dictionary == [unusual])
            await reopened.close()
            try await store.removeEntry(unusual.id)
            #expect(await store.snapshot().dictionary.isEmpty)
            // Dictionary edits must not create or replace rule Undo.
            await #expect(throws: StorageError.self) { try await store.undoRule() }
        }
    }

    @Test func savedLearningPreferencesAndTargetedResetAreIndependent() async throws {
        try await withTestStore { store, url in
            let first = try testKey("組織"), second = try testKey("阻止機")
            try await store.setLearning(enabled: true, applications: ["test.allowed"], useSaved: false)
            try await store.recordConfirmation(first, application: "test.allowed", secure: false)
            try await store.recordConfirmation(first, application: "test.allowed", secure: false)
            try await store.recordConfirmation(second, application: "test.allowed", secure: false)
            let reopened = try SQLiteStore(url: url)
            let prefs = await reopened.learningPreferences(), saved = await reopened.snapshot()
            #expect(prefs.enabled && prefs.applications == ["test.allowed"])
            #expect(!saved.useLearning && saved.statistics[first]?.positiveCount == 2)
            await reopened.close()
            try await store.resetStatistics(key: first)
            #expect(await store.snapshot().statistics[first] == nil)
            #expect(await store.snapshot().statistics[second]?.positiveCount == 1)
            try await store.setLearning(enabled: false, applications: ["test.allowed"], useSaved: true)
            try await store.recordConfirmation(second, application: "test.allowed", secure: false)
            #expect(await store.snapshot().statistics[second]?.positiveCount == 1)
            #expect(await store.snapshot().useLearning)
        }
    }

    @Test func blockedConfirmationIsNeverLearnedAndDeniedInputDoesNotChangeRevision() async throws {
        try await withTestStore { store, _ in
            let key = try testKey("姐式")
            try await store.setLearning(enabled: true, applications: ["test.allowed"], useSaved: true)
            try await store.setRule(CandidateRule(key: key, kind: .block))
            let revision = await store.snapshot().revision
            try await store.recordConfirmation(key, application: "test.allowed", secure: false)
            try await store.recordConfirmation(key, application: nil, secure: false)
            try await store.recordConfirmation(key, application: "test.allowed", secure: true)
            #expect(await store.snapshot().statistics.isEmpty)
            #expect(await store.snapshot().revision == revision)
        }
    }

    @Test func invalidMutatedRuleRollsBackAndPreservesUndo() async throws {
        try await withTestStore { store, _ in
            let original = try CandidateRule(key: testKey("組織"), kind: .pin)
            try await store.setRule(original)
            let before = await store.snapshot()
            var invalid = original; invalid.weight = 4
            await #expect(throws: ValidationError.self) { try await store.setRule(invalid) }
            #expect(await store.snapshot().rules == before.rules)
            #expect(await store.snapshot().revision == before.revision)
            try await store.undoRule()
            #expect(await store.snapshot().rules.isEmpty)
        }
    }

    @Test func failedPreferencesWriteDoesNotChangeMemoryOrDisk() async throws {
        try await withTestStore { store, url in
            var lock: OpaquePointer?
            #expect(sqlite3_open(url.path, &lock) == SQLITE_OK)
            defer { sqlite3_close(lock) }
            #expect(sqlite3_exec(lock, "BEGIN IMMEDIATE", nil, nil, nil) == SQLITE_OK)
            let revision = await store.snapshot().revision
            await #expect(throws: StorageError.self) { try await store.setLearning(enabled: false, applications: ["test.allowed"], useSaved: false) }
            let prefs = await store.settingsSnapshot()
            #expect(prefs.learningEnabled && prefs.learnsEverywhere && prefs.allowedApplications.isEmpty)
            #expect(await store.snapshot().revision == revision)
            #expect(sqlite3_exec(lock, "ROLLBACK", nil, nil, nil) == SQLITE_OK)
            try await store.setLearning(enabled: true, applications: ["test.recovered"], useSaved: false)
            let reopened = try SQLiteStore(url: url)
            #expect(await reopened.learningPreferences().applications == ["test.recovered"])
            #expect(await reopened.snapshot().useLearning == false)
            await reopened.close()
        }
    }

    @Test func futureSchemaIsRejectedWithoutChangingItsVersionOrRows() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("oreoreime-future-\(UUID())")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("future.sqlite3")
        var db: OpaquePointer?
        #expect(sqlite3_open(url.path, &db) == SQLITE_OK)
        defer { sqlite3_close(db) }
        #expect(sqlite3_exec(db, "PRAGMA user_version=99; CREATE TABLE sentinel(value TEXT); INSERT INTO sentinel VALUES('keep')", nil, nil, nil) == SQLITE_OK)
        #expect(throws: StorageError.self) { try SQLiteStore(url: url) }
        var statement: OpaquePointer?
        #expect(sqlite3_prepare_v2(db, "SELECT value, (SELECT user_version FROM pragma_user_version) FROM sentinel", -1, &statement, nil) == SQLITE_OK)
        defer { sqlite3_finalize(statement) }
        #expect(sqlite3_step(statement) == SQLITE_ROW)
        #expect(String(cString: sqlite3_column_text(statement, 0)) == "keep")
        #expect(sqlite3_column_int(statement, 1) == 99)
    }
}
