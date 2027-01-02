import Foundation
import Testing
import Domain
import Application
import CSQLite
@testable import Infrastructure
@testable import SettingsFeature

// Only made-up words in temporary folders. See docs/storage-protection.md.
private let mark = "目印語ZQXJ"
private func mode(_ path: String) throws -> Int {
    try #require(FileManager.default.attributesOfItem(atPath: path)[.posixPermissions] as? NSNumber).intValue
}
/// The files of the folder that hold the mark, in any of the ways SQLite may write it.
private func traces(in directory: URL) throws -> [String] {
    try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil).filter { file in
        let data = try Data(contentsOf: file)
        return data.range(of: Data(mark.utf8)) != nil
    }.map(\.lastPathComponent).sorted()
}
@MainActor private func withFolder(_ body: @MainActor (URL) async throws -> Void) async throws {
    let directory = FileManager.default.temporaryDirectory.appendingPathComponent("oreoreime-protection-\(UUID())")
    defer { try? FileManager.default.removeItem(at: directory) }
    try await body(directory)
}
@MainActor private func withPreferences(_ body: @MainActor (UserDefaults) async throws -> Void) async throws {
    let name = "oreoreime-protection-test-\(UUID())", preferences = try #require(UserDefaults(suiteName: name))
    defer { preferences.removePersistentDomain(forName: name) }
    try await body(preferences)
}

@Suite("保存データの保護", .timeLimit(.minutes(2))) @MainActor struct StorageProtectionTests {
    @Test func everyFileOfTheDatabaseIsForTheOwnerAlone() async throws {
        try await withFolder { directory in
            let url = directory.appendingPathComponent("test.sqlite3"), store = try SQLiteStore(url: url)
            try await store.saveEntry(DictionaryEntry(key: testKey("組織")))
            for suffix in ["", "-wal", "-shm"] {
                #expect(FileManager.default.fileExists(atPath: url.path + suffix), "\(suffix)")
                #expect(try mode(url.path + suffix) == 0o600, "\(suffix)")
            }
            #expect(try mode(directory.path) == 0o700)
            await store.close()
        }
    }
    @Test func filesLeftOpenByAnEarlierVersionAreClosedAgain() async throws {
        try await withFolder { directory in
            let url = directory.appendingPathComponent("test.sqlite3")
            await (try SQLiteStore(url: url)).close()
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: directory.path)
            try FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: url.path)
            let store = try SQLiteStore(url: url)
            try await store.saveEntry(DictionaryEntry(key: testKey("組織")))
            let modes = try [directory.path, url.path, url.path + "-wal"].map(mode); #expect(modes == [0o700, 0o600, 0o600])
            await store.close()
        }
    }
    @Test func permissionsThatCannotBeSetAreReported() throws {
        let missing = FileManager.default.temporaryDirectory.appendingPathComponent("oreoreime-missing-\(UUID())")
        #expect(throws: StorageError.unprotected) { try SQLiteStore.protect(missing, mode: 0o600) }
        #expect(throws: (any Error).self) { try PrivateFile.protect(missing) }
    }
    @Test func deletedWordsLeaveNoTraceInTheFilesOrTheRanking() async throws {
        try await withFolder { directory in
            let url = directory.appendingPathComponent("test.sqlite3"), store = try SQLiteStore(url: url)
            let word = try testKey(mark, reading: "めじるし"), other = try testKey("目汁し", reading: "めじるし")
            let entry = DictionaryEntry(key: word, annotation: mark)
            try await store.saveEntry(entry)
            for _ in 0..<3 {
                try await store.recordConfirmation(word, passedOver: [other], pairs: [PhrasePair(previous: "前の\(mark)", key: word)], application: "a", secure: false)
            }
            // It has to be found first, or not finding it would prove nothing.
            #expect(!(try traces(in: directory)).isEmpty)
            try await store.removeEntry(entry.id)
            try await store.resetStatistics(key: nil)
            let left = try traces(in: directory); #expect(left.isEmpty, "\(left)")
            // Nothing that was learned comes back, in memory or when undone.
            try await store.withdrawConfirmations([word, word, word])
            let policy = await store.snapshot()
            #expect(policy.statistics.isEmpty && policy.contexts.count == 0 && policy.dictionary.isEmpty)
            let candidates = [try testCandidate("目汁し", reading: "めじるし", rank: 0), try testCandidate(mark, reading: "めじるし", rank: 1)]
            #expect(RankingPolicy.rank(candidates, snapshot: policy, after: "前の\(mark)").first?.key == other)
            await store.close()
            let reopened = try SQLiteStore(url: url)
            let again = await reopened.snapshot()
            #expect(again.statistics.isEmpty && again.contexts.count == 0 && again.dictionary.isEmpty)
            await reopened.close()
            #expect(try traces(in: directory).isEmpty)
        }
    }
    @Test func replacingFromABackupLeavesNoTraceOfWhatWasThere() async throws {
        try await withFolder { directory in
            let url = directory.appendingPathComponent("test.sqlite3"), store = try SQLiteStore(url: url)
            try await store.saveEntry(DictionaryEntry(key: testKey(mark, reading: "めじるし")))
            try await store.recordConfirmation(try testKey(mark, reading: "めじるし"), application: "a", secure: false)
            try await store.restore(RestoreRequest(entries: [], rules: [], statistics: [], learning: nil, replacing: true, preferringIncoming: false))
            #expect(try traces(in: directory).isEmpty)
            await store.close()
        }
    }

    // Backups locked with a passphrase.
    @Test func aLockedBackupOpensOnlyWithItsPassphrase() throws {
        let plain = Data("{\"secret\":\"\(mark)\"}".utf8)
        let sealed = try BackupSeal.seal(plain, passphrase: "正しいパスフレーズ", iterations: 1_000)
        #expect(BackupSeal.isSealed(sealed) && sealed.range(of: Data(mark.utf8)) == nil)
        #expect(try BackupSeal.open(sealed, passphrase: "正しいパスフレーズ") == plain)
        // The same passphrase typed in decomposed form.
        let decomposed = "正しいパスフレーズ".decomposedStringWithCanonicalMapping
        #expect(try BackupSeal.open(sealed, passphrase: decomposed) == plain)
        for wrong in ["", "正しいパスフレーズ ", "ちがうパスフレーズ"] {
            #expect(throws: BackupError.wrongPassphrase) { try BackupSeal.open(sealed, passphrase: wrong) }
        }
        // Two files of the same contents share neither salt nor nonce.
        let second = try BackupSeal.seal(plain, passphrase: "正しいパスフレーズ", iterations: 1_000)
        let a = try JSONDecoder().decode(BackupSeal.Envelope.self, from: sealed), b = try JSONDecoder().decode(BackupSeal.Envelope.self, from: second)
        #expect(a.salt != b.salt && a.sealed != b.sealed)
        #expect(throws: BackupError.shortPassphrase) { try BackupSeal.seal(plain, passphrase: "short", iterations: 1_000) }
    }
    @Test func aLockedBackupThatWasChangedIsRefused() throws {
        let sealed = try BackupSeal.seal(Data("{}".utf8), passphrase: "正しいパスフレーズ", iterations: 1_000)
        let envelope = try JSONDecoder().decode(BackupSeal.Envelope.self, from: sealed)
        func changed(_ make: (BackupSeal.Envelope) -> BackupSeal.Envelope) throws -> Data { try JSONEncoder().encode(make(envelope)) }
        var bytes = try #require(Data(base64Encoded: envelope.sealed)); bytes[bytes.count - 1] ^= 1
        let flipped = try changed { .init(format: $0.format, version: $0.version, kdf: $0.kdf, iterations: $0.iterations, salt: $0.salt, cipher: $0.cipher, sealed: bytes.base64EncodedString()) }
        #expect(throws: BackupError.wrongPassphrase) { try BackupSeal.open(flipped, passphrase: "正しいパスフレーズ") }
        // The salt and the count are bound to the contents too.
        let salt = Data(repeating: 7, count: 16).base64EncodedString()
        let resalted = try changed { .init(format: $0.format, version: $0.version, kdf: $0.kdf, iterations: $0.iterations, salt: salt, cipher: $0.cipher, sealed: $0.sealed) }
        #expect(throws: BackupError.wrongPassphrase) { try BackupSeal.open(resalted, passphrase: "正しいパスフレーズ") }
        for (iterations, error) in [(0, BackupError.notABackup), (BackupSeal.maximumIterations + 1, .notABackup)] {
            let costly = try changed { .init(format: $0.format, version: $0.version, kdf: $0.kdf, iterations: iterations, salt: $0.salt, cipher: $0.cipher, sealed: $0.sealed) }
            #expect(throws: error) { try BackupSeal.open(costly, passphrase: "正しいパスフレーズ") }
        }
        let newer = try changed { .init(format: $0.format, version: 2, kdf: $0.kdf, iterations: $0.iterations, salt: $0.salt, cipher: $0.cipher, sealed: $0.sealed) }
        #expect(throws: BackupError.newerVersion) { try BackupSeal.open(newer, passphrase: "正しいパスフレーズ") }
        #expect(throws: BackupError.notABackup) { try BackupSeal.open(Data("{\"format\":\"OreoreIME encrypted backup\"}".utf8), passphrase: "正しいパスフレーズ") }
    }
    @Test func aBackupIsLockedRestoredAndNothingChangesOnAWrongPassphrase() async throws {
        try await withPreferences { preferences in try await withFolder { directory in
            let old = try SQLiteStore(url: directory.appendingPathComponent("old.sqlite3")), new = try SQLiteStore(url: directory.appendingPathComponent("new.sqlite3"))
            try await old.saveEntry(DictionaryEntry(key: testKey(mark, reading: "めじるし"), annotation: "社内"))
            try await old.recordConfirmation(try testKey(mark, reading: "めじるし"), application: "a", secure: false)
            let file = directory.appendingPathComponent("backup.json")
            // An older file at the same place, readable by others, is replaced by one for the owner.
            try Data("old".utf8).write(to: file); try FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: file.path)
            let writer = SettingsModel(store: old, preferences: preferences)
            #expect(writer.backupEncrypts)
            writer.backupPassphrase = "正しいパスフレーズ"; writer.backupPassphraseAgain = "ちがう"
            #expect(writer.exportProblem != nil)
            await writer.exportBackup(to: file, includingLearning: true)
            let kept = try Data(contentsOf: file); #expect(writer.statusIsError && kept == Data("old".utf8))
            writer.backupPassphraseAgain = "正しいパスフレーズ"
            await writer.exportBackup(to: file, includingLearning: true)
            #expect(!writer.statusIsError && writer.backupPassphrase.isEmpty && writer.backupPassphraseAgain.isEmpty)
            #expect(try mode(file.path) == 0o600)
            let written = try Data(contentsOf: file)
            #expect(BackupSeal.isSealed(written) && written.range(of: Data(mark.utf8)) == nil)
            #expect(try FileManager.default.contentsOfDirectory(atPath: directory.path).allSatisfy { !$0.hasSuffix(".partial") })

            let reader = SettingsModel(store: new, preferences: preferences)
            await reader.prepareRestore(from: file)
            #expect(reader.lockedBackup?.fileName == "backup.json" && reader.backupPreview == nil && reader.backupError.isEmpty)
            #expect(!(await reader.unlockBackup(passphrase: "ちがうパスフレーズ")))
            #expect(reader.unlockError == BackupError.wrongPassphrase.localizedDescription && reader.backupPreview == nil && reader.lockedBackup != nil)
            #expect(await new.snapshot().dictionary.isEmpty)
            #expect(await reader.unlockBackup(passphrase: "正しいパスフレーズ"))
            let preview = try #require(reader.backupPreview)
            #expect(preview.backup.encrypted && reader.lockedBackup == nil && reader.unlockError.isEmpty)
            #expect(await reader.restoreBackup())
            let restored = await new.snapshot()
            #expect(restored.dictionary.map(\.key.surface) == [mark] && restored.statistics.count == 1)
            await old.close(); await new.close()
        } }
    }
    @Test func aPlainBackupStillRestoresAndSaysItIsNotLocked() async throws {
        try await withPreferences { preferences in try await withFolder { directory in
            let old = try SQLiteStore(url: directory.appendingPathComponent("old.sqlite3")), new = try SQLiteStore(url: directory.appendingPathComponent("new.sqlite3"))
            try await old.saveEntry(DictionaryEntry(key: testKey("組織")))
            let file = directory.appendingPathComponent("backup.json"), writer = SettingsModel(store: old, preferences: preferences)
            writer.backupEncrypts = false
            #expect(writer.exportProblem == nil)
            await writer.exportBackup(to: file, includingLearning: false)
            let plain = try Data(contentsOf: file), plainMode = try mode(file.path); #expect(!BackupSeal.isSealed(plain) && plainMode == 0o600)
            let reader = SettingsModel(store: new, preferences: preferences)
            await reader.prepareRestore(from: file)
            #expect(reader.lockedBackup == nil && reader.backupPreview?.backup.encrypted == false)
            #expect(await reader.restoreBackup())
            #expect(await new.snapshot().dictionary.count == 1)
            await old.close(); await new.close()
        } }
    }
    @Test func theStandardCostIsUsedAndStillOpens() throws {
        let sealed = try BackupSeal.seal(Data("{}".utf8), passphrase: "正しいパスフレーズ")
        #expect(try JSONDecoder().decode(BackupSeal.Envelope.self, from: sealed).iterations == BackupSeal.iterations)
        #expect(try BackupSeal.open(sealed, passphrase: "正しいパスフレーズ") == Data("{}".utf8))
    }
}

// How long the counts of words are kept, on a clock of the test's own.
private let firstDay = Date(timeIntervalSince1970: 1_800_000_000)
private func store(_ url: URL, day: Int, limit: Int = SQLiteStore.defaultStatisticsLimit) throws -> SQLiteStore {
    try SQLiteStore(url: url, statisticsLimit: limit, now: { firstDay.addingTimeInterval(Double(day) * 86_400) })
}
/// What an earlier version, which knows no dates of use, may have written.
private func write(_ url: URL, _ sql: String) throws {
    var db: OpaquePointer?
    guard sqlite3_open(url.path, &db) == SQLITE_OK else { throw StorageError.unavailable }
    defer { sqlite3_close(db) }
    guard sqlite3_exec(db, sql, nil, nil, nil) == SQLITE_OK else { throw StorageError.queryFailed }
}
private func count(_ url: URL, _ table: String) throws -> Int {
    var db: OpaquePointer?, statement: OpaquePointer?
    guard sqlite3_open(url.path, &db) == SQLITE_OK else { throw StorageError.unavailable }
    defer { sqlite3_finalize(statement); sqlite3_close(db) }
    guard sqlite3_prepare_v2(db, "SELECT count(*) FROM \(table)", -1, &statement, nil) == SQLITE_OK, sqlite3_step(statement) == SQLITE_ROW else { throw StorageError.queryFailed }
    return Int(sqlite3_column_int(statement, 0))
}

@Suite("学習の保持期間と上限", .timeLimit(.minutes(2))) @MainActor struct LearningRetentionTests {
    @Test func wordsNotUsedForLongAreForgottenAndTheDictionaryAndRulesStay() async throws {
        try await withFolder { directory in
            let url = directory.appendingPathComponent("test.sqlite3")
            let old = try testKey("古い語", reading: "ふるい"), skipped = try testKey("降るい", reading: "ふるい")
            let recent = try testKey("新しい語", reading: "あたらしい"), entry = DictionaryEntry(key: try testKey("辞書の語", reading: "じしょ"))
            let first = try store(url, day: 0)
            try await first.saveEntry(entry)
            try await first.setRule(CandidateRule(key: old, kind: .pin))
            try await first.recordConfirmation(old, passedOver: [skipped], application: "a", secure: false)
            await first.close()
            let middle = try store(url, day: 300)
            try await middle.recordConfirmation(recent, application: "a", secure: false)
            await middle.close()
            // Kept on the last day, forgotten on the next.
            let edge = try store(url, day: SQLiteStore.statisticsDays)
            #expect(await edge.snapshot().statistics.count == 3); await edge.close()
            let later = try store(url, day: SQLiteStore.statisticsDays + 1), policy = await later.snapshot()
            #expect(Set(policy.statistics.keys) == [recent])
            #expect(policy.dictionary == [entry] && policy.rules[old]?.kind == .pin)
            await later.close()
            #expect(try count(url, "candidate_used") == 1)
            // The word that was only passed over leaves no trace in the files.
            let files = try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
            #expect(try files.allSatisfy { try Data(contentsOf: $0).range(of: Data("降るい".utf8)) == nil })
        }
    }
    @Test func whatReachesItsAgeWhileRunningGoesOnTheNextDayAndDoesNotComeBack() async throws {
        try await withFolder { directory in
            final class Clock: @unchecked Sendable { var day = 0 }
            let clock = Clock(), url = directory.appendingPathComponent("test.sqlite3")
            let running = try SQLiteStore(url: url, now: { firstDay.addingTimeInterval(Double(clock.day) * 86_400) })
            let old = try testKey(mark, reading: "めじるし"), other = try testKey("目汁し", reading: "めじるし"), recent = try testKey("新しい語", reading: "あたらしい")
            let entry = DictionaryEntry(key: try testKey("辞書の語", reading: "じしょ")), pair = PhrasePair(previous: "前の語", key: old)
            try await running.saveEntry(entry)
            let ruled = try testKey("規則の語", reading: "きそく"); try await running.setRule(CandidateRule(key: ruled, kind: .pin))
            for _ in 0..<3 { try await running.recordConfirmation(old, passedOver: [other], pairs: [pair], application: "a", secure: false) }
            // Kept on the last day, gone on the next; the words are not old enough yet.
            clock.day = SQLiteStore.contextDays
            #expect(await running.snapshot().contexts[pair] == 3)
            clock.day = SQLiteStore.contextDays + 1
            let halfway = await running.snapshot()
            #expect(halfway.contexts.count == 0 && halfway.statistics.count == 2)
            clock.day = 300
            try await running.recordConfirmation(recent, application: "a", secure: false)
            clock.day = SQLiteStore.statisticsDays
            #expect(await running.snapshot().statistics.count == 3)
            clock.day = SQLiteStore.statisticsDays + 1
            let policy = await running.snapshot()
            #expect(Set(policy.statistics.keys) == [recent] && policy.dictionary == [entry] && policy.rules[ruled]?.kind == .pin)
            #expect(await running.settingsSnapshot().policy.statistics.keys.map(\.surface) == ["新しい語"])
            // Neither undoing nor ranking brings it back, and the files hold none of it.
            try await running.withdrawConfirmations([old, old, old])
            let after = await running.snapshot()
            #expect(after.statistics[old] == nil && after.statistics[other] == nil && after.contexts.count == 0)
            let candidates = [try testCandidate("目汁し", reading: "めじるし", rank: 0), try testCandidate(mark, reading: "めじるし", rank: 1)]
            #expect(RankingPolicy.rank(candidates, snapshot: after, after: "前の語").first?.key == other)
            #expect(try traces(in: directory).isEmpty)
            await running.close()
            #expect(try count(url, "candidate_used") == 1 && count(url, "candidate_context") == 0)
        }
    }
    @Test func theNumberOfWordsIsLimitedAndTheLongestUnusedGoFirst() async throws {
        try await withFolder { directory in
            let url = directory.appendingPathComponent("test.sqlite3"), limited = try store(url, day: 0, limit: 10)
            let entry = DictionaryEntry(key: try testKey("辞書の語", reading: "じしょ"))
            try await limited.saveEntry(entry)
            let words = try (0..<10).map { try testKey("語\($0)", reading: "ご\($0)") }, newest = try testKey("新語", reading: "しんご")
            for word in words { try await limited.recordConfirmation(word, application: "a", secure: false) }
            #expect(await limited.snapshot().statistics.count == 10)
            // Chosen again, the first word is now among the latest.
            try await limited.recordConfirmation(words[0], application: "a", secure: false)
            try await limited.recordConfirmation(newest, application: "a", secure: false)
            let kept = await limited.snapshot()
            #expect(kept.statistics.count == 9 && kept.statistics[newest]?.positiveCount == 1 && kept.statistics[words[0]]?.positiveCount == 2)
            #expect(kept.statistics[words[1]] == nil && kept.statistics[words[2]] == nil && kept.dictionary == [entry])
            await limited.close()
            // A smaller limit applies as soon as the file is opened.
            let smaller = try store(url, day: 1, limit: 3)
            #expect(Set(await smaller.snapshot().statistics.keys) == [newest, words[0], words[9]])
            // So does it to what a backup brings.
            let incoming = try (0..<5).map { CandidateStatistics(key: try testKey("戻す語\($0)", reading: "もどす\($0)"), positiveCount: 1) }
            try await smaller.restore(RestoreRequest(entries: [], rules: [], statistics: incoming, learning: nil, replacing: true, preferringIncoming: false))
            let restored = await smaller.snapshot()
            #expect(restored.statistics.count == 3 && restored.dictionary.isEmpty)
            await smaller.close()
        }
    }
    @Test func wordsCountedByAnEarlierVersionCountFromTheDayTheyAreFound() async throws {
        try await withFolder { directory in
            let url = directory.appendingPathComponent("test.sqlite3"), first = try store(url, day: 0)
            try await first.recordConfirmation(try testKey("先の語", reading: "さきの"), application: "a", secure: false)
            await first.close()
            // An earlier version learns a word, without a date.
            try write(url, "INSERT INTO candidate_statistics VALUES('まえの','前の版の語',2)")
            let found = try store(url, day: 300)
            #expect(await found.snapshot().statistics.count == 2); await found.close()
            #expect(try count(url, "candidate_used") == 2)
            let later = try store(url, day: 1 + SQLiteStore.statisticsDays)
            #expect(await later.snapshot().statistics.keys.map(\.surface) == ["前の版の語"]); await later.close()
            let gone = try store(url, day: 301 + SQLiteStore.statisticsDays)
            #expect(await gone.snapshot().statistics.isEmpty); await gone.close()
            // The dates of words an earlier version forgot go too.
            try write(url, "INSERT INTO candidate_passed_over VALUES('まえの','前の版の語',1)")
            await (try store(url, day: 800)).close()
            try write(url, "DELETE FROM candidate_passed_over")
            await (try store(url, day: 800)).close()
            #expect(try count(url, "candidate_used") == 0)
        }
    }
    @Test func aLockedBackupStillCarriesTheCountsWhichCountFromTheRestore() async throws {
        try await withPreferences { preferences in try await withFolder { directory in
            let word = try testKey(mark, reading: "めじるし"), entry = DictionaryEntry(key: try testKey("辞書の語", reading: "じしょ"))
            let old = try store(directory.appendingPathComponent("old.sqlite3"), day: 0)
            try await old.saveEntry(entry)
            try await old.recordConfirmation(word, application: "a", secure: false)
            let file = directory.appendingPathComponent("backup.json"), writer = SettingsModel(store: old, preferences: preferences)
            writer.backupPassphrase = "正しいパスフレーズ"; writer.backupPassphraseAgain = "正しいパスフレーズ"
            await writer.exportBackup(to: file, includingLearning: true)
            let written = try Data(contentsOf: file); #expect(!writer.statusIsError && BackupSeal.isSealed(written))
            await old.close()
            // Restored long after it was written: the counts are not dropped at once.
            let url = directory.appendingPathComponent("new.sqlite3"), new = try store(url, day: 1_000)
            let reader = SettingsModel(store: new, preferences: preferences)
            await reader.prepareRestore(from: file)
            #expect(await reader.unlockBackup(passphrase: "正しいパスフレーズ"))
            #expect(await reader.restoreBackup())
            #expect(await new.snapshot().statistics[word]?.positiveCount == 1); await new.close()
            let later = try store(url, day: 1_001 + SQLiteStore.statisticsDays), policy = await later.snapshot()
            #expect(policy.statistics.isEmpty && policy.dictionary.map(\.key) == [entry.key])
            await later.close()
        } }
    }
}
