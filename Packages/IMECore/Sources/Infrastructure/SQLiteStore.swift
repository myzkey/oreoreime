import Foundation
import CSQLite
import Domain
import Application

public enum StorageError: Error {
    case unavailable, queryFailed, unsupportedSchema, nothingToUndo
    /// The files could not be made readable by their owner alone.
    case unprotected
}

// All SQLite handles and statements belong to this actor. No input text is logged.
public actor SQLiteStore: SessionPolicyStore, SettingsStore {
    private var closed = false
    private let db: OpaquePointer
    private var cache: PolicySnapshot
    private var undo: [CandidateRule]?
    private var learningEnabled = false
    private var allowedApplications: Set<String> = []
    private var learnsEverywhere = false
    /// Enough to give way to the preferred word without sinking out of sight.
    static let passedOverLimit = 3
    public static var defaultURL: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("io.github.myzkey.oreoreime/personal-ime.sqlite3")
    }
    /// Pairs of phrases are kept for half a year after they were last chosen, and
    /// the oldest give way to new ones.
    public static let contextDays = 180
    /// The counts of a word are kept for a little over a year after they last
    /// changed, so that words used once a year, such as those of a season, stay.
    public static let statisticsDays = 400
    /// As many words as the benchmark measures (Tests/Fixtures/performance-budgets.json).
    public static let defaultStatisticsLimit = 100_000
    private let contextLimit: Int
    private let statisticsLimit: Int
    private let now: @Sendable () -> Date
    /// The day whose ages were last looked at. The input method may run for months.
    private var checkedDay: Int
    private static func day(_ date: Date) -> Int { Int(date.timeIntervalSince1970 / 86_400) }
    public init(url: URL = SQLiteStore.defaultURL, contextLimit: Int = 20_000, statisticsLimit: Int = SQLiteStore.defaultStatisticsLimit, now: @escaping @Sendable () -> Date = { Date() }) throws {
        self.contextLimit = contextLimit; self.statisticsLimit = statisticsLimit; self.now = now
        checkedDay = Self.day(now())
        let directory = url.deletingLastPathComponent()
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true,
                                               attributes: [.posixPermissions: 0o700])
        try Self.protect(directory, mode: 0o700)
        // Created for the owner alone before SQLite opens it: the -wal and -shm
        // files that SQLite makes later take the same permissions.
        if !FileManager.default.fileExists(atPath: url.path),
           !FileManager.default.createFile(atPath: url.path, contents: nil, attributes: [.posixPermissions: 0o600]) { throw StorageError.unavailable }
        try Self.protect(url, mode: 0o600)
        var handle: OpaquePointer?
        guard url.withUnsafeFileSystemRepresentation({ sqlite3_open_v2($0, &handle, SQLITE_OPEN_CREATE | SQLITE_OPEN_READWRITE | SQLITE_OPEN_FULLMUTEX, nil) }) == SQLITE_OK,
              let handle else {
            if let handle { sqlite3_close(handle) }; throw StorageError.unavailable
        }
        do {
            sqlite3_busy_timeout(handle, 1000)
            let version = try Self.rows(handle, "PRAGMA user_version").first?.first ?? "0"
            guard version == "0" || version == "1" else { throw StorageError.unsupportedSchema }
            // What is deleted is overwritten with zeros, and nothing goes to a temporary file.
            try Self.execute(handle, "PRAGMA secure_delete=ON")
            try Self.execute(handle, "PRAGMA temp_store=MEMORY")
            try Self.execute(handle, "PRAGMA journal_mode=WAL")
            try Self.execute(handle, "BEGIN IMMEDIATE")
            try Self.execute(handle, "CREATE TABLE IF NOT EXISTS candidate_rules(id TEXT PRIMARY KEY, reading TEXT NOT NULL CHECK(length(reading)>0), surface TEXT NOT NULL CHECK(length(surface)>0), kind TEXT NOT NULL CHECK(kind IN ('block','pin','boost','demote')), weight INTEGER NOT NULL CHECK(weight BETWEEN 0 AND 3), enabled INTEGER NOT NULL CHECK(enabled IN (0,1)), UNIQUE(reading,surface), CHECK((kind IN ('block','pin') AND weight=0) OR (kind IN ('boost','demote') AND weight BETWEEN 1 AND 3)))")
            try Self.execute(handle, "CREATE TABLE IF NOT EXISTS user_dictionary(id TEXT PRIMARY KEY, reading TEXT NOT NULL CHECK(length(reading)>0), surface TEXT NOT NULL CHECK(length(surface)>0), annotation TEXT NOT NULL, UNIQUE(reading,surface))")
            try Self.execute(handle, "CREATE TABLE IF NOT EXISTS candidate_statistics(reading TEXT NOT NULL, surface TEXT NOT NULL, positive_count INTEGER NOT NULL CHECK(positive_count>=0), PRIMARY KEY(reading,surface))")
            // A table of its own, so earlier versions can still open and write the file.
            try Self.execute(handle, "CREATE TABLE IF NOT EXISTS candidate_passed_over(reading TEXT NOT NULL, surface TEXT NOT NULL, count INTEGER NOT NULL CHECK(count>0), PRIMARY KEY(reading,surface))")
            try Self.execute(handle, "CREATE TABLE IF NOT EXISTS candidate_context(previous TEXT NOT NULL, reading TEXT NOT NULL, surface TEXT NOT NULL, count INTEGER NOT NULL CHECK(count>0), day INTEGER NOT NULL, PRIMARY KEY(previous,reading,surface))")
            try Self.execute(handle, "DELETE FROM candidate_context WHERE day<?", [String(Self.day(now()) - Self.contextDays)])
            // When each word was last chosen or passed over. A table of its own, as above.
            try Self.execute(handle, "CREATE TABLE IF NOT EXISTS candidate_used(reading TEXT NOT NULL, surface TEXT NOT NULL, day INTEGER NOT NULL, PRIMARY KEY(reading,surface))")
            try Self.execute(handle, "CREATE INDEX IF NOT EXISTS candidate_used_day ON candidate_used(day)")
            let forgot = try Self.forget(handle, today: Self.day(now()), keeping: statisticsLimit)
            try Self.execute(handle, "CREATE TABLE IF NOT EXISTS preferences(key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            try Self.execute(handle, "CREATE TABLE IF NOT EXISTS dictionary_sources(id TEXT PRIMARY KEY, file_name TEXT NOT NULL, format TEXT NOT NULL, url TEXT NOT NULL, version TEXT NOT NULL, license TEXT NOT NULL, notice TEXT NOT NULL, sha256 TEXT NOT NULL, imported_at REAL NOT NULL, added INTEGER NOT NULL CHECK(added>=0), excluded INTEGER NOT NULL CHECK(excluded>=0))")
            try Self.execute(handle, "PRAGMA user_version=1")
            try Self.execute(handle, "COMMIT")
            // What was forgotten does not stay in the log either.
            if forgot { _ = try? Self.rows(handle, "PRAGMA wal_checkpoint(TRUNCATE)") }
            self.cache = try Self.load(handle, revision: 0)
            self.db = handle
            // On everywhere until the user decides; a saved choice is kept as it was.
            let saved = try Self.rows(handle, "SELECT value FROM preferences WHERE key='learningEnabled'").first?.first
            let everywhere = try Self.rows(handle, "SELECT value FROM preferences WHERE key='learnsEverywhere'").first?.first
            self.learningEnabled = saved.map { $0 == "1" } ?? true
            self.learnsEverywhere = everywhere.map { $0 == "1" } ?? (saved == nil)
            let apps = try Self.rows(handle, "SELECT value FROM preferences WHERE key='allowedApplications'").first?.first ?? ""
            self.allowedApplications = Set(apps.split(separator: "\n").map(String.init))
            for suffix in ["", "-wal", "-shm"] where FileManager.default.fileExists(atPath: url.path + suffix) {
                try Self.protect(URL(fileURLWithPath: url.path + suffix), mode: 0o600)
            }
        } catch { sqlite3_close(handle); throw error }
    }
    /// Sets the permissions and reads them back, so that a failure is not passed over.
    static func protect(_ url: URL, mode: Int) throws {
        #if os(Windows)
        // Windows has no such bits; the folder of the user is closed to others by its ACL.
        guard FileManager.default.fileExists(atPath: url.path) else { throw StorageError.unprotected }
        #else
        do {
            try FileManager.default.setAttributes([.posixPermissions: mode], ofItemAtPath: url.path)
            let found = try FileManager.default.attributesOfItem(atPath: url.path)[.posixPermissions] as? NSNumber
            guard let found, found.intValue & 0o077 == 0 else { throw StorageError.unprotected }
        } catch let error as StorageError { throw error } catch { throw StorageError.unprotected }
        #endif
    }
    /// Drops the counts of words not chosen or passed over for `statisticsDays`, and
    /// past `limit` words the ones that went longest without. The user dictionary and
    /// the rules are other tables and stay.
    @discardableResult private static func forget(_ db: OpaquePointer, today: Int, keeping limit: Int) throws -> Bool {
        func number(_ sql: String, _ values: [String] = []) throws -> Int { Int(try rows(db, sql, values).first?.first ?? "") ?? 0 }
        // Words counted by an earlier version or brought by a backup have no date yet,
        // and an earlier version may have forgotten words that still have one. Either
        // changes the number of rows, and only then is the whole history read again.
        let words = try number("SELECT (SELECT count(*) FROM candidate_statistics)+(SELECT count(*) FROM candidate_passed_over p WHERE NOT EXISTS (SELECT 1 FROM candidate_statistics s WHERE s.reading=p.reading AND s.surface=p.surface))")
        if try number("SELECT count(*) FROM candidate_used") != words {
            // Those count from today.
            for table in ["candidate_statistics", "candidate_passed_over"] {
                try execute(db, "INSERT OR IGNORE INTO candidate_used SELECT reading,surface,? FROM \(table)", [String(today)])
            }
            try execute(db, "DELETE FROM candidate_used WHERE NOT EXISTS (SELECT 1 FROM candidate_statistics s WHERE s.reading=candidate_used.reading AND s.surface=candidate_used.surface) AND NOT EXISTS (SELECT 1 FROM candidate_passed_over p WHERE p.reading=candidate_used.reading AND p.surface=candidate_used.surface)")
        }
        let used = try number("SELECT count(*) FROM candidate_used"), cutoff = String(today - statisticsDays), over = max(0, used - max(0, limit))
        let expired = try number("SELECT EXISTS(SELECT 1 FROM candidate_used WHERE day<?)", [cutoff]) == 1
        guard over > 0 || expired else { return false }
        let forgotten = "(reading,surface) IN (SELECT reading,surface FROM candidate_used WHERE day<?1 UNION ALL SELECT * FROM (SELECT reading,surface FROM candidate_used ORDER BY day, rowid LIMIT ?2))"
        // The dates go last, as they say what else goes.
        for table in ["candidate_statistics", "candidate_passed_over", "candidate_used"] {
            try execute(db, "DELETE FROM \(table) WHERE \(forgotten)", [cutoff, String(over)])
        }
        return true
    }
    /// Moves what the write-ahead log holds into the file and empties the log, so
    /// that deleted rows do not stay there. Busy readers only make it wait for the
    /// next time; the deletion itself is already saved.
    @discardableResult private func checkpoint() -> Bool {
        (try? Self.rows(db, "PRAGMA wal_checkpoint(TRUNCATE)").first?.first) == "0"
    }
    // Actor lives for the application lifetime. Test stores can explicitly close their connection.
    public func close() {
        guard !closed else { return }
        sqlite3_close_v2(db); closed = true
    }
    public func snapshot() -> PolicySnapshot { expireIfNewDay(); return cache }
    /// What reaches its age while the input method keeps running goes on the first
    /// use of a new day, as it would when the file is opened next, and from memory too.
    private func expireIfNewDay() {
        let today = Self.day(now())
        guard today != checkedDay, !closed else { return }
        // Once a day even if it fails; the next start tries again.
        checkedDay = today
        let words = String(today - Self.statisticsDays), pairs = String(today - Self.contextDays)
        guard let expired = try? Self.rows(db, "SELECT reading,surface FROM candidate_used WHERE day<?", [words]),
              let stale = try? Self.rows(db, "SELECT previous,reading,surface FROM candidate_context WHERE day<?", [pairs]),
              !expired.isEmpty || !stale.isEmpty else { return }
        var next = cache; next.revision &+= 1
        for row in expired { if let key = try? CandidateKey(reading: row[0], surface: row[1]) { next.statistics[key] = nil } }
        for row in stale { if let key = try? CandidateKey(reading: row[1], surface: row[2]) { next.contexts[PhrasePair(previous: row[0], key: key)] = 0 } }
        do {
            try transaction(result: next) {
                // The dates go last, as they say what else goes.
                for table in ["candidate_statistics", "candidate_passed_over", "candidate_used"] {
                    try Self.execute(db, "DELETE FROM \(table) WHERE (reading,surface) IN (SELECT reading,surface FROM candidate_used WHERE day<?)", [words])
                }
                try Self.execute(db, "DELETE FROM candidate_context WHERE day<?", [pairs])
            }
        } catch { return }
        // Undoing a confirmation must not bring any of it back.
        journal = []
        checkpoint()
    }
    public func settingsSnapshot() -> SettingsSnapshot {
        expireIfNewDay()
        return SettingsSnapshot(policy: cache, learningEnabled: learningEnabled, allowedApplications: allowedApplications,
                         learnsEverywhere: learnsEverywhere, canUndoRule: undo != nil)
    }
    public func learningPreferences() -> (enabled: Bool, applications: Set<String>) { (learningEnabled, allowedApplications) }
    public func setLearning(enabled: Bool, applications: Set<String>, everywhere: Bool, useSaved: Bool) throws {
        let learning = LearningPreferences(enabled: enabled, applications: applications, everywhere: everywhere, useSaved: useSaved)
        try transaction { try writeLearning(learning) }
        adopt(learning)
    }
    private func writeLearning(_ learning: LearningPreferences) throws {
        for (key, value) in [("learningEnabled", learning.enabled ? "1" : "0"), ("allowedApplications", learning.applications.sorted().joined(separator: "\n")),
                             ("learnsEverywhere", learning.everywhere ? "1" : "0"), ("useLearning", learning.useSaved ? "1" : "0")] {
            try Self.execute(db, "INSERT OR REPLACE INTO preferences VALUES(?,?)", [key, value])
        }
    }
    private func adopt(_ learning: LearningPreferences) {
        learningEnabled = learning.enabled; allowedApplications = learning.applications; learnsEverywhere = learning.everywhere
    }
    public func restore(_ request: RestoreRequest) throws {
        let stored = request.replacing ? PolicySnapshot() : cache
        try transaction {
            if request.replacing {
                for table in ["user_dictionary", "candidate_rules"] { try Self.execute(db, "DELETE FROM \(table)") }
                if request.statistics != nil { for table in ["candidate_statistics", "candidate_passed_over", "candidate_context", "candidate_used"] { try Self.execute(db, "DELETE FROM \(table)") } }
            }
            for entry in request.entries {
                try Self.execute(db, "INSERT INTO user_dictionary VALUES(?,?,?,?) ON CONFLICT(reading,surface) DO \(request.preferringIncoming ? "UPDATE SET annotation=excluded.annotation" : "NOTHING")",
                    [entry.id.uuidString, entry.key.reading, entry.key.surface, entry.annotation])
            }
            for rule in request.rules where request.preferringIncoming || stored.rules[rule.key] == nil { try writeRule(rule) }
            for incoming in request.statistics ?? [] {
                // The larger count, so that restoring twice changes nothing.
                let known = stored.statistics[incoming.key], identity = [incoming.key.reading, incoming.key.surface]
                let chosen = max(known?.positiveCount ?? 0, incoming.positiveCount)
                if chosen > 0 { try Self.execute(db, "INSERT OR REPLACE INTO candidate_statistics VALUES(?,?,?)", identity + [String(chosen)]) }
                if known == nil, incoming.negativeCount > 0 {
                    try Self.execute(db, "INSERT OR REPLACE INTO candidate_passed_over VALUES(?,?,?)", identity + [String(min(Self.passedOverLimit, incoming.negativeCount))])
                }
            }
            // What a backup brings counts from today, within the same limit.
            if request.statistics != nil { try Self.forget(db, today: Self.day(now()), keeping: statisticsLimit) }
            if let learning = request.learning { try writeLearning(learning) }
        }
        if let learning = request.learning { adopt(learning) }
        undo = nil; journal = []
        if request.replacing { checkpoint() }
    }
    public func setRule(_ rule: CandidateRule) throws {
        let previous = Array(cache.rules.values)
        try transaction {
            try Self.execute(db, "DELETE FROM candidate_rules WHERE id=?", [rule.id.uuidString])
            try writeRule(rule)
        }
        undo = previous
    }
    public func removeRule(_ id: Foundation.UUID) throws {
        guard cache.rules.values.contains(where: { $0.id == id }) else { return }
        let previous = Array(cache.rules.values)
        try transaction { try Self.execute(db, "DELETE FROM candidate_rules WHERE id=?", [id.uuidString]) }
        undo = previous
        checkpoint()
    }
    public func undoRule() throws {
        guard let action = undo else { throw StorageError.nothingToUndo }
        try transaction {
            try Self.execute(db, "DELETE FROM candidate_rules")
            for previous in action { try writeRule(previous) }
        }
        undo = nil
    }
    public func undoRule(expectedRevision: UInt64) throws {
        guard cache.revision == expectedRevision else { throw PolicyWriteError.staleRevision }
        try undoRule()
    }
    public func saveEntry(_ entry: DictionaryEntry) throws {
        try transaction {
            try Self.execute(db, "DELETE FROM user_dictionary WHERE id=?", [entry.id.uuidString])
            try Self.execute(db, "INSERT INTO user_dictionary VALUES(?,?,?,?) ON CONFLICT(reading,surface) DO UPDATE SET annotation=excluded.annotation",
                             [entry.id.uuidString, entry.key.reading, entry.key.surface, entry.annotation])
        }
    }
    public func removeEntry(_ id: Foundation.UUID) throws {
        try transaction { try Self.execute(db, "DELETE FROM user_dictionary WHERE id=?", [id.uuidString]) }
        checkpoint()
    }
    public func importEntries(_ entries: [DictionaryEntry], replacingAnnotations: Bool, source: DictionarySource?) throws -> DictionaryImportResult {
        guard !entries.isEmpty else { return DictionaryImportResult(added: 0, skipped: 0) }
        var added = 0, updated = 0, known = Set(cache.dictionary.map(\.key))
        let conflict = replacingAnnotations
            ? "DO UPDATE SET annotation=excluded.annotation WHERE excluded.annotation<>'' AND annotation<>excluded.annotation" : "DO NOTHING"
        try transaction {
            for entry in entries {
                try Self.execute(db, "INSERT INTO user_dictionary VALUES(?,?,?,?) ON CONFLICT(reading,surface) \(conflict)",
                    [entry.id.uuidString, entry.key.reading, entry.key.surface, entry.annotation])
                let changed = Int(sqlite3_changes(db))
                if known.insert(entry.key).inserted { added += changed } else { updated += changed }
            }
            if let source {
                try Self.execute(db, "INSERT OR REPLACE INTO dictionary_sources VALUES(?,?,?,?,?,?,?,?,?,?,?)", [
                    source.id.uuidString, source.fileName, source.format, source.url, source.version, source.license, source.notice,
                    source.sha256, String(source.importedAt.timeIntervalSince1970), String(added), String(max(0, source.excluded)),
                ])
            }
        }
        return DictionaryImportResult(added: added, updated: updated, skipped: entries.count - added - updated)
    }
    public func dictionarySources() throws -> [DictionarySource] {
        guard !closed else { throw StorageError.unavailable }
        return try Self.rows(db, "SELECT id,file_name,format,url,version,license,notice,sha256,imported_at,added,excluded FROM dictionary_sources ORDER BY imported_at DESC, rowid DESC").compactMap { row in
            guard let id = Foundation.UUID(uuidString: row[0]) else { return nil }
            return DictionarySource(id: id, fileName: row[1], format: row[2], url: row[3], version: row[4], license: row[5], notice: row[6], sha256: row[7],
                importedAt: Date(timeIntervalSince1970: Double(row[8]) ?? 0), added: max(Int(row[9]) ?? 0, 0), excluded: max(Int(row[10]) ?? 0, 0))
        }
    }
    public func learns(from application: String?) -> Bool {
        guard learningEnabled, let application else { return false }
        return learnsEverywhere || allowedApplications.contains(application)
    }
    public func recordConfirmation(_ key: CandidateKey, passedOver: [CandidateKey], pairs: [PhrasePair], application: String?, secure: Bool) throws {
        guard !secure, learns(from: application), !cache.isBlocked(key) else { return }
        expireIfNewDay()
        // This runs for every confirmed word, so it must not reread the history.
        var next = cache; next.revision &+= 1
        var confirmed = next.statistics[key] ?? CandidateStatistics(key: key)
        confirmed.positiveCount += 1; confirmed.negativeCount = 0
        next.statistics[key] = confirmed
        let skipped = Set(passedOver).subtracting([key])
        let before = skipped.union([key]).map { ($0, cache.statistics[$0]) }
        for other in skipped {
            var statistics = next.statistics[other] ?? CandidateStatistics(key: other)
            statistics.negativeCount = min(Self.passedOverLimit, statistics.negativeCount + 1)
            next.statistics[other] = statistics
        }
        var contexts: [PhrasePair: Int] = [:]
        for pair in pairs where !pair.key.isMomentary && !cache.isBlocked(pair.key) { contexts.merge(next.contexts.add(pair)) { first, _ in first } }
        let crowded = next.contexts.count > contextLimit, full = next.statistics.count > statisticsLimit
        try transaction(result: crowded || full ? nil : next) {
            try writeContexts(contexts.keys, of: next)
            // Room for a while, as this reads everything again.
            if crowded { try Self.execute(db, "DELETE FROM candidate_context WHERE rowid IN (SELECT rowid FROM candidate_context ORDER BY day, rowid LIMIT ?)", [String(next.contexts.count - contextLimit * 9 / 10)]) }
            try Self.execute(db, "INSERT INTO candidate_statistics VALUES(?,?,1) ON CONFLICT(reading,surface) DO UPDATE SET positive_count=positive_count+1", [key.reading, key.surface])
            try Self.execute(db, "DELETE FROM candidate_passed_over WHERE reading=? AND surface=?", [key.reading, key.surface])
            for other in skipped {
                try Self.execute(db, "INSERT INTO candidate_passed_over VALUES(?,?,1) ON CONFLICT(reading,surface) DO UPDATE SET count=min(\(Self.passedOverLimit),count+1)", [other.reading, other.surface])
            }
            // Replaced, not updated, so that the order of the rows is the order of use.
            let today = String(Self.day(now()))
            for used in [key] + skipped { try Self.execute(db, "INSERT OR REPLACE INTO candidate_used VALUES(?,?,?)", [used.reading, used.surface, today]) }
            // Room for a while, as this reads everything again.
            if full { try Self.forget(db, today: Self.day(now()), keeping: statisticsLimit * 9 / 10) }
        }
        if full { checkpoint() }
        journal.append((key, before, contexts)); if journal.count > Self.journalLimit { journal.removeFirst() }
    }
    /// The state before each recent confirmation, in memory only.
    private var journal: [(confirmed: CandidateKey, before: [(CandidateKey, CandidateStatistics?)], contexts: [PhrasePair: Int])] = []
    private static let journalLimit = 64
    private func writeContexts(_ pairs: some Sequence<PhrasePair>, of policy: PolicySnapshot) throws {
        for pair in pairs {
            let identity = [pair.previous, pair.key.reading, pair.key.surface], count = policy.contexts[pair]
            if count > 0 { try Self.execute(db, "INSERT OR REPLACE INTO candidate_context VALUES(?,?,?,?,?)", identity + [String(count), String(Self.day(now()))]) }
            else { try Self.execute(db, "DELETE FROM candidate_context WHERE previous=? AND reading=? AND surface=?", identity) }
        }
    }
    public func withdrawConfirmations(_ keys: [CandidateKey]) throws {
        var next = cache, remaining = journal, changed: Set<CandidateKey> = [], pairs: Set<PhrasePair> = []
        for key in keys.reversed() {
            guard let index = remaining.lastIndex(where: { $0.confirmed == key }) else { continue }
            let undone = remaining.remove(at: index)
            for (other, statistics) in undone.before { next.statistics[other] = statistics; changed.insert(other) }
            for (pair, count) in undone.contexts { next.contexts[pair] = count; pairs.insert(pair) }
        }
        guard !changed.isEmpty else { return }
        next.revision &+= 1
        try transaction(result: next) {
            try writeContexts(pairs, of: next)
            for key in changed {
                let identity = [key.reading, key.surface]
                try Self.execute(db, "DELETE FROM candidate_statistics WHERE reading=? AND surface=?", identity)
                try Self.execute(db, "DELETE FROM candidate_passed_over WHERE reading=? AND surface=?", identity)
                guard let statistics = next.statistics[key] else {
                    try Self.execute(db, "DELETE FROM candidate_used WHERE reading=? AND surface=?", identity); continue
                }
                if statistics.positiveCount > 0 { try Self.execute(db, "INSERT INTO candidate_statistics VALUES(?,?,?)", identity + [String(statistics.positiveCount)]) }
                if statistics.negativeCount > 0 { try Self.execute(db, "INSERT INTO candidate_passed_over VALUES(?,?,?)", identity + [String(statistics.negativeCount)]) }
            }
        }
        journal = remaining
    }
    public func resetStatistics(key: CandidateKey? = nil) throws {
        defer { journal = [] }
        try transaction {
            for table in ["candidate_statistics", "candidate_passed_over", "candidate_used"] {
                if let key { try Self.execute(db, "DELETE FROM \(table) WHERE reading=? AND surface=?", [key.reading, key.surface]) }
                else { try Self.execute(db, "DELETE FROM \(table)") }
            }
            // The word is forgotten as what came before others, too, and so is what
            // was learned inside of a sentence.
            if let key { try Self.execute(db, "DELETE FROM candidate_context WHERE reading=? AND surface=? OR previous=? OR instr(?,previous||surface)>0", [key.reading, key.surface, key.surface, key.surface]) }
            else { try Self.execute(db, "DELETE FROM candidate_context") }
        }
        checkpoint()
    }
    private func writeRule(_ rule: CandidateRule) throws {
        _ = try CandidateRule(id: rule.id, key: rule.key, kind: rule.kind, weight: rule.weight, enabled: rule.enabled)
        try Self.execute(db, "INSERT INTO candidate_rules VALUES(?,?,?,?,?,?) ON CONFLICT(reading,surface) DO UPDATE SET kind=excluded.kind,weight=excluded.weight,enabled=excluded.enabled",
                         [rule.id.uuidString, rule.key.reading, rule.key.surface, rule.kind.rawValue, String(rule.weight), rule.enabled ? "1" : "0"])
    }
    private func transaction(result: PolicySnapshot? = nil, _ body: () throws -> Void) throws {
        guard !closed else { throw StorageError.unavailable }
        try Self.execute(db, "BEGIN IMMEDIATE")
        do {
            try body()
            let next = try result ?? Self.load(db, revision: cache.revision &+ 1)
            try Self.execute(db, "COMMIT")
            cache = next
        } catch { try? Self.execute(db, "ROLLBACK"); throw error }
    }
    private static func load(_ db: OpaquePointer, revision: UInt64) throws -> PolicySnapshot {
        var result = PolicySnapshot(revision: revision)
        // A damaged file may hold any number, and these are added to.
        func count(_ text: String) -> Int { min(max(Int(text) ?? 0, 0), 1_000_000) }
        for row in try rows(db, "SELECT id,reading,surface,kind,weight,enabled FROM candidate_rules") {
            guard let id = Foundation.UUID(uuidString: row[0]), let kind = RuleKind(rawValue: row[3]), let weight = Int(row[4]) else { throw StorageError.queryFailed }
            let key = try CandidateKey(reading: row[1], surface: row[2])
            result.rules[key] = try CandidateRule(id: id, key: key, kind: kind, weight: weight, enabled: row[5] == "1")
        }
        for row in try rows(db, "SELECT id,reading,surface,annotation FROM user_dictionary") {
            guard let id = Foundation.UUID(uuidString: row[0]) else { throw StorageError.queryFailed }
            result.dictionary.append(DictionaryEntry(id: id, key: try CandidateKey(reading: row[1], surface: row[2]), annotation: row[3]))
        }
        for row in try rows(db, "SELECT reading,surface,positive_count FROM candidate_statistics") {
            let key = try CandidateKey(reading: row[0], surface: row[1])
            result.statistics[key] = CandidateStatistics(key: key, positiveCount: count(row[2]))
        }
        for row in try rows(db, "SELECT reading,surface,count FROM candidate_passed_over") {
            let key = try CandidateKey(reading: row[0], surface: row[1])
            result.statistics[key, default: CandidateStatistics(key: key)].negativeCount = count(row[2])
        }
        for row in try rows(db, "SELECT previous,reading,surface,count FROM candidate_context") {
            result.contexts[PhrasePair(previous: row[0], key: try CandidateKey(reading: row[1], surface: row[2]))] = count(row[3])
        }
        result.useLearning = try rows(db, "SELECT value FROM preferences WHERE key='useLearning'").first?.first != "0"
        return result
    }
    private static func execute(_ db: OpaquePointer, _ sql: String, _ values: [String] = []) throws { _ = try rows(db, sql, values) }
    private static func rows(_ db: OpaquePointer, _ sql: String, _ values: [String] = []) throws -> [[String]] {
        var statement: OpaquePointer?
        guard sqlite3_prepare_v2(db, sql, -1, &statement, nil) == SQLITE_OK, let statement else { throw StorageError.queryFailed }
        defer { sqlite3_finalize(statement) }
        for (index, value) in values.enumerated() {
            let status = value.withCString { sqlite3_bind_text(statement, Int32(index + 1), $0, -1, unsafeBitCast(-1, to: sqlite3_destructor_type.self)) }
            guard status == SQLITE_OK else { throw StorageError.queryFailed }
        }
        var result: [[String]] = []
        while true {
            let status = sqlite3_step(statement)
            if status == SQLITE_DONE { return result }
            guard status == SQLITE_ROW else { throw StorageError.queryFailed }
            result.append((0..<sqlite3_column_count(statement)).map { column in
                sqlite3_column_text(statement, column).map { String(cString: $0) } ?? ""
            })
        }
    }
}
