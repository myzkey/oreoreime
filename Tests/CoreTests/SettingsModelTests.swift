import Foundation
import Testing
import CSQLite
import Domain
import Infrastructure
import Application
@testable import SettingsFeature

private actor DelayedSettingsStore: SettingsStore {
    let base: SQLiteStore
    private var continuation: CheckedContinuation<Void, Never>?
    private var started = false
    private var waiter: CheckedContinuation<Void, Never>?
    private(set) var saves = 0
    private let delayWrites: Bool
    private var failSnapshot = false
    private var failPreferences = false
    init(_ base: SQLiteStore, delayWrites: Bool = true) { self.base = base; self.delayWrites = delayWrites }
    func configure(snapshot: Bool = false, preferences: Bool = false) { failSnapshot = snapshot; failPreferences = preferences }
    func snapshot() async throws -> PolicySnapshot { if failSnapshot { throw TestFailure.store }; return await base.snapshot() }
    func settingsSnapshot() async throws -> SettingsSnapshot {
        if failSnapshot || failPreferences { throw TestFailure.store }
        return await base.settingsSnapshot()
    }
    func learningPreferences() async throws -> (enabled: Bool, applications: Set<String>) { if failPreferences { throw TestFailure.store }; return await base.learningPreferences() }
    func setRule(_ rule: CandidateRule) async throws {
        saves += 1; started = true
        if delayWrites { await withCheckedContinuation { continuation = $0; waiter?.resume(); waiter = nil } }
        try await base.setRule(rule)
    }
    func waitUntilSaving() async { if !started { await withCheckedContinuation { waiter = $0 } } }
    func resume() { continuation?.resume(); continuation = nil }
    func removeRule(_ id: UUID) async throws { try await base.removeRule(id) }
    func undoRule() async throws { try await base.undoRule() }
    func saveEntry(_ entry: DictionaryEntry) async throws { try await base.saveEntry(entry) }
    func importEntries(_ entries: [DictionaryEntry], replacingAnnotations: Bool, source: DictionarySource?) async throws -> DictionaryImportResult {
        try await base.importEntries(entries, replacingAnnotations: replacingAnnotations, source: source)
    }
    func dictionarySources() async throws -> [DictionarySource] { try await base.dictionarySources() }
    func restore(_ request: RestoreRequest) async throws { try await base.restore(request) }
    func removeEntry(_ id: UUID) async throws { try await base.removeEntry(id) }
    func recordConfirmation(_ key: CandidateKey, passedOver: [CandidateKey], pairs: [PhrasePair], application: String?, secure: Bool) async throws { try await base.recordConfirmation(key, passedOver: passedOver, application: application, secure: secure) }
    func setLearning(enabled: Bool, applications: Set<String>, everywhere: Bool, useSaved: Bool) async throws { try await base.setLearning(enabled: enabled, applications: applications, everywhere: everywhere, useSaved: useSaved) }
    func resetStatistics(key: CandidateKey?) async throws { try await base.resetStatistics(key: key) }
}

@Suite("設定画面で使用する状態と保存コマンド", .timeLimit(.minutes(1))) @MainActor struct SettingsModelTests {
    @Test func applicationSelectionIsDraftedDeduplicatedAndDiscardable() async throws {
        try await withTestStore { store, _ in
            let model = SettingsModel(store: store); await model.reload()
            #expect(!model.learningDirty && !model.canUndoRule)
            model.addApplication(" com.apple.TextEdit "); model.addApplication("com.apple.TextEdit")
            model.addApplication("com.google.Chrome"); model.addApplication("")
            #expect(model.applicationIDs == ["com.apple.TextEdit", "com.google.Chrome"] && model.learningDirty)
            #expect(await store.learningPreferences().applications.isEmpty)
            await model.reload(); #expect(model.applicationIDs.count == 2)
            model.removeApplication("com.google.Chrome"); model.learning = true
            #expect(await model.saveLearning()); #expect(!model.learningDirty)
            #expect(await store.learningPreferences().applications == ["com.apple.TextEdit"])
            model.removeApplication("com.apple.TextEdit"); model.learning = false
            model.discardLearningChanges()
            #expect(model.learning && model.applicationIDs == ["com.apple.TextEdit"] && !model.learningDirty)
        }
    }
    @Test func dictionaryRuleHandoffRequiresExplicitSaveAndRetainsExistingRule() async throws {
        try await withTestStore { store, _ in
            let entry = DictionaryEntry(key: try testKey("個人語"))
            try await store.saveEntry(entry)
            let model = SettingsModel(store: store); await model.reload(); model.prepareRule(for: entry)
            #expect(model.kind == .pin && model.surface == entry.key.surface && model.reading == entry.key.reading)
            #expect(await store.snapshot().rules.isEmpty)
            #expect(await model.saveRule()); #expect(model.canUndoRule)
            let rule = try CandidateRule(key: entry.key, kind: .block)
            try await store.setRule(rule); await model.reload(); model.prepareRule(for: entry)
            #expect(model.editingRule == model.snapshot.rules[entry.key]?.id && model.kind == .block)
        }
    }
    @Test func staleSettingsUndoCannotUndoANewerRule() async throws {
        try await withTestStore { store, _ in
            let model = SettingsModel(store: store); await model.reload()
            model.reading = "そしき"; model.surface = "組織"; #expect(await model.saveRule())
            let newer = try CandidateRule(key: testKey("新しい候補"), kind: .pin)
            try await store.setRule(newer)
            #expect(await model.undoRule() == false)
            #expect(await store.snapshot().rules.count == 2 && model.statusIsError)
            await model.reload(); #expect(await model.undoRule())
            #expect(await store.snapshot().rules[newer.key] == nil && !model.canUndoRule)
        }
    }
    @Test func snapshotAndPreferencesReadFailureAreNotReportedAsSaved() async throws {
        try await withTestStore { store, _ in
            let failing = DelayedSettingsStore(store, delayWrites: false), model = SettingsModel(store: failing)
            for preferences in [false, true] {
                await failing.configure(snapshot: !preferences, preferences: preferences)
                #expect(await model.reload() == false)
                #expect(model.statusIsError && model.snapshot.rules.isEmpty)
            }
            model.reading = "そしき"; model.surface = "組織"
            #expect(await model.saveRule() == false)
            #expect(model.statusIsError && model.reading == "そしき" && model.snapshot.rules.isEmpty)
            #expect(await store.snapshot().rules.count == 1)
            await failing.configure()
            #expect(await model.saveRule()); #expect(!model.statusIsError && model.snapshot.rules.count == 1 && model.reading.isEmpty)
        }
    }
    @Test func ruleCRUDKeyChangeDisabledStateAndUndo() async throws {
        try await withTestStore { store, _ in
            let model = SettingsModel(store: store)
            #expect(await model.reload())
            model.reading = "ソシキ"; model.surface = "組織"; model.kind = .boost; model.level = 3
            #expect(await model.saveRule())
            let rule = try #require(model.filteredRules.first)
            #expect(rule.key.reading == "そしき" && rule.weight == 3 && model.reading.isEmpty && !model.statusIsError)
            #expect(await model.setRuleEnabled(rule, enabled: false))
            model.edit(try #require(model.filteredRules.first)); model.surface = "新組織"
            #expect(await model.saveRule())
            let edited = try #require(model.filteredRules.first)
            #expect(edited.id == rule.id && !edited.enabled && edited.key.surface == "新組織" && model.snapshot.rules[rule.key] == nil)
            #expect(await model.removeRule(edited.id)); #expect(model.filteredRules.isEmpty)
            #expect(await model.undoRule()); #expect(model.filteredRules == [edited])
            #expect(await model.undoRule() == false); #expect(model.statusIsError)
        }
    }
    @Test func independentDraftsSearchAndCancelDoNotWrite() async throws {
        try await withTestStore { store, _ in
            let rule = try CandidateRule(key: testKey("組織"), kind: .pin)
            let entry = DictionaryEntry(key: try testKey("個人組織"), annotation: "注記")
            try await store.setRule(rule); try await store.saveEntry(entry)
            let model = SettingsModel(store: store); await model.reload()
            model.edit(rule); model.edit(entry); model.reading = "未保存"; model.dictionarySurface = "別の未保存"
            model.ruleSearch = "組織"; model.dictionarySearch = "一致なし"
            #expect(model.filteredRules == [rule] && model.filteredEntries.isEmpty)
            await model.reload()
            #expect(model.reading == "未保存" && model.dictionarySurface == "別の未保存")
            model.clearRuleDraft(); #expect(model.dictionarySurface == "別の未保存" && model.editingEntry == entry.id)
            model.clearDictionaryDraft(); #expect(model.editingRule == nil && model.editingEntry == nil)
            #expect(await store.snapshot().rules[rule.key] == rule)
            #expect(await store.snapshot().dictionary == [entry])
        }
    }
    @Test func dictionaryCRUDRetainsAnnotationAndSortsSearchResults() async throws {
        try await withTestStore { store, _ in
            let model = SettingsModel(store: store)
            model.dictionaryReading = "ソシキ"; model.dictionarySurface = "個人組織"; model.annotation = "注釈😀"
            #expect(await model.saveEntry())
            let entry = try #require(model.filteredEntries.first)
            #expect(entry.key.reading == "そしき" && entry.annotation == "注釈😀")
            model.edit(entry); model.dictionaryReading = "べつ"; model.dictionarySurface = "別名"; model.annotation = "変更"
            #expect(await model.saveEntry())
            let edited = try #require(model.filteredEntries.first)
            #expect(edited.id == entry.id && edited.key.surface == "別名" && edited.annotation == "変更")
            model.dictionarySearch = "べつ"; #expect(model.filteredEntries == [edited])
            model.dictionarySearch = "個人組織"; #expect(model.filteredEntries.isEmpty)
            #expect(await model.removeEntry(edited.id)); #expect(model.snapshot.dictionary.isEmpty)
        }
    }
    @Test func invalidDraftAndMissingStoreAreFailuresWithoutLosingDraft() async throws {
        let missing = SettingsModel(store: nil); missing.reading = "そしき"; missing.surface = "組織"
        #expect(await missing.reload() == false); #expect(await missing.saveRule() == false)
        #expect(missing.statusIsError && missing.reading == "そしき")
        try await withTestStore { store, _ in
            let model = SettingsModel(store: store)
            model.reading = "そしき"; model.surface = ""
            #expect(await model.saveRule() == false)
            #expect(model.reading == "そしき" && model.statusIsError && model.snapshot.rules.isEmpty)
            model.surface = "組織"; model.kind = .boost; model.level = 4
            #expect(await model.saveRule() == false); #expect(model.surface == "組織")
            #expect(await model.saveEntry() == false); #expect(model.snapshot.dictionary.isEmpty)
        }
    }
    @Test func learningTrimDedupStopAndConfirmedResetPreserveRulesAndDictionary() async throws {
        try await withTestStore { store, _ in
            let key = try testKey("組織"), other = try testKey("阻止機")
            try await store.setRule(CandidateRule(key: key, kind: .pin)); try await store.saveEntry(DictionaryEntry(key: key))
            let model = SettingsModel(store: store)
            model.learning = true; model.useLearning = false; model.applications = " test.allowed \n\n test.allowed\n test.other \n"
            #expect(await model.saveLearning())
            #expect(await store.learningPreferences().applications == ["test.allowed", "test.other"])
            #expect(!model.useLearning && model.applications == "test.allowed\ntest.other")
            try await store.recordConfirmation(key, application: "test.allowed", secure: false)
            try await store.recordConfirmation(other, application: "test.allowed", secure: false)
            await model.reload(); #expect(model.snapshot.statistics.count == 2)
            #expect(await model.resetAllStatistics(confirmed: false) == false); #expect(model.snapshot.statistics.count == 2)
            #expect(await model.resetStatistics(key: key)); #expect(model.snapshot.statistics[key] == nil && model.snapshot.statistics[other] != nil)
            #expect(await model.resetAllStatistics(confirmed: true)); #expect(model.snapshot.statistics.isEmpty)
            #expect(model.snapshot.rules.count == 1 && model.snapshot.dictionary.count == 1)
            model.learning = false; model.applications = ""; model.useLearning = true
            #expect(await model.saveLearning()); #expect(model.applications.isEmpty && !model.learning && model.useLearning)
        }
    }
    @Test func historySearchRetainsASCIIReadingAndFoldsFullwidthInput() async throws {
        try await withTestStore { store, _ in
            try await store.setLearning(enabled: true, applications: ["test.history"], useSaved: true)
            let key = try CandidateKey(reading: "abc", surface: "英字の候補")
            try await store.recordConfirmation(key, application: "test.history", secure: false)
            let model = SettingsModel(store: store); await model.reload()
            for query in ["abc", "ａｂｃ"] {
                model.historySearch = query
                #expect(model.filteredHistory.map(\.key) == [key])
            }
        }
    }
    @Test func historySearchNormalizesReadingsAndSortsWithoutChangingData() async throws {
        try await withTestStore { store, _ in
            try await store.setLearning(enabled: true, applications: ["test.history"], useSaved: false)
            let data = try CandidateKey(reading: "でーた", surface: "データ")
            let organization = try CandidateKey(reading: "そしき", surface: "組織")
            let other = try CandidateKey(reading: "でーた", surface: "DATA")
            for key in [data, data, organization, other] {
                try await store.recordConfirmation(key, application: "test.history", secure: false)
            }
            let model = SettingsModel(store: store); await model.reload()
            #expect(model.filteredHistory.map(\.key) == [data, organization, other])
            #expect(model.filteredHistory.map(\.positiveCount) == [2, 1, 1])
            model.historySort = .reading
            #expect(model.filteredHistory.map(\.key) == [organization, other, data])
            for query in [" データ ", "ﾃﾞｰﾀ", "でーた"] {
                model.historySearch = query
                #expect(model.filteredHistory.map(\.key) == [other, data])
            }
            model.historySearch = "組織"; #expect(model.filteredHistory.map(\.key) == [organization])
            model.historySearch = "data"; #expect(model.filteredHistory.map(\.key) == [other])
            model.historySearch = "一致なし"; #expect(model.filteredHistory.isEmpty)
            #expect(model.snapshot.statistics.count == 3 && !model.useLearning)
            model.historySearch = " "; #expect(model.filteredHistory.count == 3)
            model.learning = false; model.addApplication("test.unsaved")
            try await store.recordConfirmation(organization, application: "test.history", secure: false)
            await model.reload()
            #expect(model.filteredHistory.first?.positiveCount == 2)
            #expect(model.learningDirty && !model.learning && model.applicationIDs.contains("test.unsaved"))
            #expect(await model.resetStatistics(key: data))
            #expect(model.filteredHistory.count == 2 && !model.filteredHistory.contains { $0.key == data })
            #expect(await model.resetAllStatistics(confirmed: true)); #expect(model.filteredHistory.isEmpty)
        }
    }
    @Test func failedSaveRetainsSnapshotAndDraftThenRetrySucceeds() async throws {
        try await withTestStore { store, url in
            let model = SettingsModel(store: store); model.reading = "そしき"; model.surface = "組織"
            var lock: OpaquePointer?
            #expect(sqlite3_open(url.path, &lock) == SQLITE_OK); defer { sqlite3_close(lock) }
            #expect(sqlite3_exec(lock, "BEGIN IMMEDIATE", nil, nil, nil) == SQLITE_OK)
            #expect(await model.saveRule() == false)
            #expect(model.statusIsError && model.reading == "そしき" && model.surface == "組織" && model.snapshot.rules.isEmpty && !model.busy)
            #expect(sqlite3_exec(lock, "ROLLBACK", nil, nil, nil) == SQLITE_OK)
            #expect(await model.saveRule()); #expect(!model.statusIsError && model.reading.isEmpty && model.snapshot.rules.count == 1)
        }
    }
    @Test func concurrentSaveIsSuppressedAndNewDraftSurvivesOldSave() async throws {
        try await withTestStore { store, _ in
            let delayed = DelayedSettingsStore(store), model = SettingsModel(store: delayed)
            model.reading = "そしき"; model.surface = "組織"
            let request = Task { await model.saveRule() }
            await delayed.waitUntilSaving(); #expect(model.busy)
            #expect(await model.saveRule() == false)
            model.reading = "べつ"; model.surface = "次のドラフト"
            await delayed.resume(); #expect(await request.value)
            #expect(await delayed.saves == 1)
            #expect(model.reading == "べつ" && model.surface == "次のドラフト" && model.snapshot.rules.count == 1 && !model.busy)
        }
    }
}
