import Foundation
#if canImport(Combine)
import Combine
#endif
import Domain
import Application

public enum LearningHistorySort: String, CaseIterable, Identifiable {
    case count, reading
    public var id: Self { self }
}

public struct LearningHistoryEntry: Identifiable {
    public let key: CandidateKey
    public let positiveCount: Int
    public let negativeCount: Int
    public var id: CandidateKey { key }
}

/// State and commands used by SettingsView; test stores never use personal data.
@MainActor public final class SettingsModel: ObservableObject {
    private let store: (any SettingsStore)?
    private enum ReloadResult { case applied, superseded, failed }
    private struct LearningDraft: Equatable {
        var enabled = false
        var useSaved = true
        var everywhere = false
        var applications = ""
    }
    private var reloadGeneration: UInt64 = 0
    private var persistedLearning = LearningDraft()
    @Published public private(set) var snapshot = PolicySnapshot()
    @Published public var ruleSearch = ""
    @Published public var dictionarySearch = ""
    @Published public private(set) var dictionaryImport: DictionaryImportPreview?
    @Published public private(set) var dictionaryImportError = ""
    /// Off by default: what is registered already stays as it is.
    @Published public var importReplacesAnnotations = false
    /// Where the file being imported came from, as the user confirms it.
    @Published public var importSource = DictionarySourceDraft()
    /// The files imported so far, the latest first.
    @Published public private(set) var dictionarySources: [DictionarySource] = []
    @Published public var historySearch = ""
    @Published public var historySort: LearningHistorySort = .count
    @Published public var reading = ""
    @Published public var surface = ""
    @Published public var kind: RuleKind = .block
    @Published public var level = 1
    @Published public var ruleEnabled = true
    @Published public var dictionaryReading = ""
    @Published public var dictionarySurface = ""
    @Published public var annotation = ""
    @Published public private(set) var editingEntry: UUID?
    @Published public private(set) var editingRule: UUID?
    @Published public var learning = false
    @Published public var useLearning = true
    @Published public var applications = ""
    @Published public var learnsEverywhere = false
    @Published public private(set) var status = ""
    @Published public private(set) var statusIsError = false
    @Published public private(set) var busy = false
    @Published public private(set) var canUndoRule = false
    @Published public private(set) var backupPreview: BackupPreview?
    @Published public private(set) var backupError = ""
    @Published public var restoreOptions = RestoreOptions()
    /// On unless the user turns it off; a plain file can be read by anyone who has it.
    @Published public var backupEncrypts = BackupSeal.available
    @Published public var backupPassphrase = ""
    @Published public var backupPassphraseAgain = ""
    /// A locked backup that waits for its passphrase.
    @Published public private(set) var lockedBackup: LockedBackup?
    @Published public private(set) var unlockError = ""
    private let preferences: UserDefaults
    public init(store: (any SettingsStore)?, preferences: UserDefaults = .standard) { self.store = store; self.preferences = preferences }
    public var available: Bool { store != nil }
    public var learningDirty: Bool { learningDraft != persistedLearning }
    public var applicationIDs: [String] {
        Array(Set(applications.split(separator: "\n").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty })).sorted()
    }
    public func addApplication(_ identifier: String) {
        let identifier = identifier.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !identifier.isEmpty, !identifier.contains("\n") else { return }
        applications = Set(applicationIDs + [identifier]).sorted().joined(separator: "\n")
    }
    public func removeApplication(_ identifier: String) { applications = applicationIDs.filter { $0 != identifier }.joined(separator: "\n") }
    public func discardLearningChanges() { applyLearning(persistedLearning) }
    public func prepareRule(for entry: DictionaryEntry) {
        ruleSearch = ""
        if let rule = snapshot.rules[entry.key] { edit(rule) }
        else { clearRuleDraft(); reading = entry.key.reading; surface = entry.key.surface; kind = .pin }
    }
    public var filteredRules: [CandidateRule] {
        snapshot.rules.values.filter { ruleSearch.isEmpty || $0.key.reading.contains(ruleSearch) || $0.key.surface.contains(ruleSearch) }
            .sorted { ($0.key.reading, $0.key.surface) < ($1.key.reading, $1.key.surface) }
    }
    public var filteredEntries: [DictionaryEntry] {
        snapshot.dictionary.filter { dictionarySearch.isEmpty || $0.key.reading.contains(dictionarySearch) || $0.key.surface.contains(dictionarySearch) }
            .sorted { ($0.key.reading, $0.key.surface) < ($1.key.reading, $1.key.surface) }
    }
    public var dictionaryImportExistingKeys: Set<CandidateKey> { Set(snapshot.dictionary.map(\.key)) }
    public var dictionaryImportNewCount: Int {
        let existing = dictionaryImportExistingKeys
        return dictionaryImport?.entries.filter { !existing.contains($0.key) }.count ?? 0
    }
    /// Registered words whose annotation the import would replace.
    public var dictionaryImportUpdatedKeys: Set<CandidateKey> {
        guard importReplacesAnnotations, let entries = dictionaryImport?.entries else { return [] }
        let annotations = Dictionary(uniqueKeysWithValues: snapshot.dictionary.map { ($0.key, $0.annotation) })
        return Set(entries.filter { entry in !entry.annotation.isEmpty && annotations[entry.key].map { $0 != entry.annotation } == true }.map(\.key))
    }
    public var canImportDictionary: Bool { dictionaryImportNewCount > 0 || !dictionaryImportUpdatedKeys.isEmpty }
    /// Read the same file again with its columns assigned differently.
    public func assignImportColumns(_ columns: DictionaryTable.Columns, hasHeader: Bool) async {
        guard !busy, var table = dictionaryImport?.table else { return }
        busy = true
        defer { busy = false }
        table.columns = columns; table.hasHeader = hasHeader
        let changed = table
        do { dictionaryImport = try await Task.detached(priority: .userInitiated) { try changed.preview() }.value }
        catch { status = error.localizedDescription; statusIsError = true }
    }
    /// Words that a spreadsheet would take for a formula.
    public var formulaCount: Int { DictionaryTable.formulaCount(snapshot.dictionary) }
    public func exportedDictionary(forSpreadsheets: Bool = false) -> Data {
        DictionaryTable.csv(snapshot.dictionary.sorted { ($0.key.reading, $0.key.surface) < ($1.key.reading, $1.key.surface) }, forSpreadsheets: forSpreadsheets)
    }
    public func exportDictionary(to url: URL, forSpreadsheets: Bool = false) async {
        guard available, !busy else { return }
        busy = true
        defer { busy = false }
        let data = exportedDictionary(forSpreadsheets: forSpreadsheets), count = snapshot.dictionary.count
        do {
            try await Task.detached(priority: .userInitiated) { try data.write(to: url, options: .atomic) }.value
            status = "\(count)件を書き出しました"; statusIsError = false
        } catch { status = "書き出せませんでした。別の保存先を選んでください。"; statusIsError = true }
    }
    public func dismissDictionaryImportError() { dictionaryImportError = "" }
    public func cancelDictionaryImport() { if !busy { dictionaryImport = nil } }
    public func prepareDictionaryImport(from url: URL) async {
        guard available, !busy else { return }
        busy = true
        defer { busy = false }
        dictionaryImportError = ""; dictionaryImport = nil
        do {
            let preview = try await Task.detached(priority: .userInitiated) { try DictionaryImporter.read(url) }.value
            guard await refresh() == .applied else {
                dictionaryImportError = "保存済みの辞書を確認できませんでした。もう一度お試しください。"; return
            }
            status = ""; statusIsError = false; importReplacesAnnotations = false
            importSource = preview.source
            dictionaryImport = preview
        } catch let error as DictionaryImportError {
            dictionaryImportError = error.localizedDescription
        } catch {
            dictionaryImportError = "ファイルを読み込めませんでした。アクセスできるファイルを選び直してください。"
        }
    }
    @discardableResult public func importDictionary() async -> Bool {
        guard let preview = dictionaryImport, canImportDictionary else { return false }
        guard snapshot.dictionary.count + dictionaryImportNewCount <= ImportLimits.dictionaryWords else {
            status = "ユーザ辞書に登録できるのは\(ImportLimits.dictionaryWords.formatted())件までです。使わない単語を減らしてから取り込んでください。"; statusIsError = true
            return false
        }
        var draft = importSource
        for field in [\DictionarySourceDraft.url, \.version, \.license, \.notice] { draft[keyPath: field] = draft[keyPath: field].trimmingCharacters(in: .whitespacesAndNewlines) }
        if let problem = draft.problem { status = problem; statusIsError = true; return false }
        let source = DictionarySource(fileName: preview.fileName, format: preview.format.rawValue, url: draft.url, version: draft.version,
            license: draft.license, notice: draft.notice, sha256: preview.sha256, excluded: preview.issues.count)
        let replacing = importReplacesAnnotations
        var imported: DictionaryImportResult?
        let saved = await perform { imported = try await $0.importEntries(preview.entries, replacingAnnotations: replacing, source: source) }
        if saved, let imported {
            await loadDictionarySources()
            dictionaryImport = nil; dictionarySearch = ""
            let updated = imported.updated > 0 ? "・注釈を更新\(imported.updated)件" : ""
            let left = preview.issues.count + preview.duplicateCount > 0 ? "・取り込み対象外\(preview.issues.count)件・ファイル内の重複\(preview.duplicateCount)件" : ""
            status = "\(imported.added)件を取り込みました（登録済み\(imported.skipped)件をスキップ\(updated)\(left)）"
        }
        return saved
    }
    /// Why the backup cannot be written yet, or nil when it can.
    public var exportProblem: String? {
        guard backupEncrypts else { return nil }
        if backupPassphrase.count < BackupSeal.minimumPassphrase { return BackupError.shortPassphrase.localizedDescription }
        if backupPassphrase != backupPassphraseAgain { return "確認のパスフレーズが一致しません。" }
        return nil
    }
    public func exportBackup(to url: URL, includingLearning: Bool) async {
        guard let store, !busy else { return }
        if let exportProblem { status = exportProblem; statusIsError = true; return }
        busy = true
        defer { busy = false }
        let passphrase = backupEncrypts ? backupPassphrase : nil
        do {
            let data = try Backup.encode(try await store.settingsSnapshot(), preferences: preferences, includingLearning: includingLearning)
            try await Task.detached(priority: .userInitiated) {
                // Personal words: only for the owner, like the database itself.
                try PrivateFile.write(passphrase.map { try BackupSeal.seal(data, passphrase: $0) } ?? data, to: url)
            }.value
            backupPassphrase = ""; backupPassphraseAgain = ""
            status = passphrase == nil ? "バックアップを書き出しました（暗号化なし）" : "暗号化したバックアップを書き出しました"; statusIsError = false
        } catch let error as BackupError { status = error.localizedDescription; statusIsError = true }
        catch { status = "書き出せませんでした。別の保存先を選んでください。"; statusIsError = true }
    }
    public func cancelUnlock() { if !busy { lockedBackup = nil; unlockError = "" } }
    /// Opens the locked backup chosen last; nothing is changed until it is restored.
    @discardableResult public func unlockBackup(passphrase: String) async -> Bool {
        guard let locked = lockedBackup, !busy else { return false }
        busy = true
        defer { busy = false }
        unlockError = ""
        do {
            let backup = try await Task.detached(priority: .userInitiated) { try Backup(locked.data, passphrase: passphrase) }.value
            guard await refresh() == .applied else { unlockError = "保存済みのデータを確認できませんでした。もう一度お試しください。"; return false }
            status = ""; statusIsError = false; restoreOptions = RestoreOptions()
            lockedBackup = nil
            backupPreview = BackupPreview(fileName: locked.fileName, backup: backup)
            return true
        } catch let error as BackupError { unlockError = error.localizedDescription }
        catch { unlockError = BackupError.notABackup.localizedDescription }
        return false
    }
    public func dismissBackupError() { backupError = "" }
    public func cancelRestore() { if !busy { backupPreview = nil } }
    public func prepareRestore(from url: URL) async {
        guard available, !busy else { return }
        busy = true
        defer { busy = false }
        backupError = ""; backupPreview = nil; lockedBackup = nil; unlockError = ""
        do {
            let data = try await Task.detached(priority: .userInitiated) { try Backup.readFile(url) }.value
            if BackupSeal.isSealed(data) { lockedBackup = LockedBackup(fileName: url.lastPathComponent, data: data); return }
            let backup = try await Task.detached(priority: .userInitiated) { try Backup(data) }.value
            guard await refresh() == .applied else { backupError = "保存済みのデータを確認できませんでした。もう一度お試しください。"; return }
            status = ""; statusIsError = false; restoreOptions = RestoreOptions()
            backupPreview = BackupPreview(fileName: url.lastPathComponent, backup: backup)
        } catch let error as BackupError { backupError = error.localizedDescription }
        catch { backupError = "ファイルを読み込めませんでした。アクセスできるファイルを選び直してください。" }
    }
    /// The backup compared with what is stored now.
    public var restoreCounts: (entries: RestoreCount, rules: RestoreCount, history: RestoreCount) {
        guard let backup = backupPreview?.backup else { let none = RestoreCount(added: 0, same: 0, conflicting: 0); return (none, none, none) }
        func count<Value>(_ incoming: [Value], _ compare: (Value) -> Bool?) -> RestoreCount {
            let found = incoming.map(compare)
            return RestoreCount(added: found.count { $0 == nil }, same: found.count { $0 == true }, conflicting: found.count { $0 == false })
        }
        let annotations = Dictionary(uniqueKeysWithValues: snapshot.dictionary.map { ($0.key, $0.annotation) })
        return (count(backup.entries) { entry in annotations[entry.key].map { $0 == entry.annotation } },
                count(backup.rules) { rule in snapshot.rules[rule.key].map { $0.kind == rule.kind && $0.weight == rule.weight && $0.enabled == rule.enabled } },
                count(backup.statistics ?? []) { incoming in snapshot.statistics[incoming.key].map { $0.positiveCount == incoming.positiveCount } })
    }
    /// Replacing removes what is here now, so it has to be confirmed.
    @discardableResult public func restoreBackup(confirmed: Bool = false) async -> Bool {
        guard let backup = backupPreview?.backup else { return false }
        let options = restoreOptions
        guard !options.replacing || confirmed else { return false }
        guard options.replacing || snapshot.dictionary.count + restoreCounts.entries.added <= ImportLimits.dictionaryWords else {
            status = "ユーザ辞書に登録できるのは\(ImportLimits.dictionaryWords.formatted())件までです。使わない単語を減らしてから復元してください。"; statusIsError = true
            return false
        }
        let restored = await perform { store in
            let learning = options.settings ? backup.settings.learning(over: try await store.settingsSnapshot()) : nil
            try await store.restore(RestoreRequest(entries: backup.entries, rules: backup.rules, statistics: options.learning ? backup.statistics : nil,
                learning: learning, replacing: options.replacing, preferringIncoming: options.preferringBackup))
        }
        guard restored else { return false }
        if options.settings { backup.settings.apply(to: preferences, replacing: options.replacing); applyLearning(persistedLearning) }
        clearRuleDraft(); clearDictionaryDraft()
        backupPreview = nil; status = "バックアップから復元しました"
        return true
    }
    public var filteredHistory: [LearningHistoryEntry] {
        let query = historySearch.trimmingCharacters(in: .whitespacesAndNewlines)
        // Fold width for search only; keep the stored reading/surface unchanged.
        let kana = query.folding(options: .widthInsensitive, locale: Locale(identifier: "ja_JP"))
        let normalized = (try? CandidateKey(reading: kana, surface: query))?.reading ?? query
        return snapshot.statistics.values.filter {
            query.isEmpty || $0.key.reading.contains(normalized) || $0.key.surface.localizedStandardContains(query)
        }.sorted {
            if historySort == .count, $0.positiveCount != $1.positiveCount { return $0.positiveCount > $1.positiveCount }
            return ($0.key.reading, $0.key.surface) < ($1.key.reading, $1.key.surface)
        }.map { LearningHistoryEntry(key: $0.key, positiveCount: $0.positiveCount, negativeCount: $0.negativeCount) }
    }
    @discardableResult public func reload() async -> Bool {
        let applied = await refresh() == .applied
        if applied { await loadDictionarySources() }
        return applied
    }
    /// A record that cannot be read leaves the list as it was.
    private func loadDictionarySources() async {
        if let sources = try? await store?.dictionarySources() { dictionarySources = sources }
    }
    private var learningDraft: LearningDraft {
        LearningDraft(enabled: learning, useSaved: useLearning, everywhere: learnsEverywhere, applications: applications)
    }
    private func applyLearning(_ draft: LearningDraft) {
        learning = draft.enabled; useLearning = draft.useSaved; learnsEverywhere = draft.everywhere; applications = draft.applications
    }
    private func refresh() async -> ReloadResult {
        reloadGeneration &+= 1
        let request = reloadGeneration
        guard let store else { status = "保存データを読み込めません。"; statusIsError = true; return .failed }
        do {
            let value = try await store.settingsSnapshot()
            guard request == reloadGeneration else { return .superseded }
            let edited = learningDraft != persistedLearning
            snapshot = value.policy
            canUndoRule = value.canUndoRule
            persistedLearning = LearningDraft(enabled: value.learningEnabled, useSaved: value.policy.useLearning, everywhere: value.learnsEverywhere,
                applications: value.allowedApplications.sorted().joined(separator: "\n"))
            if !edited { applyLearning(persistedLearning) }
            return .applied
        } catch {
            guard request == reloadGeneration else { return .superseded }
            status = "保存データを読み込めません。"; statusIsError = true; return .failed
        }
    }
    public func edit(_ rule: CandidateRule) {
        editingRule = rule.id; reading = rule.key.reading; surface = rule.key.surface
        kind = rule.kind; level = max(1, rule.weight); ruleEnabled = rule.enabled
    }
    public func edit(_ entry: DictionaryEntry) {
        editingEntry = entry.id; dictionaryReading = entry.key.reading; dictionarySurface = entry.key.surface; annotation = entry.annotation
    }
    public func clearRuleDraft() { editingRule = nil; reading = ""; surface = ""; ruleEnabled = true }
    public func clearDictionaryDraft() { editingEntry = nil; dictionaryReading = ""; dictionarySurface = ""; annotation = "" }
    @discardableResult public func saveRule() async -> Bool {
        let id = editingRule, draftReading = reading, draftSurface = surface, draftKind = kind, draftLevel = level, enabled = ruleEnabled
        let succeeded = await perform { store in
            let key = try CandidateKey(reading: draftReading, surface: draftSurface)
            try await store.setRule(CandidateRule(id: id ?? UUID(), key: key, kind: draftKind,
                weight: (draftKind == .boost || draftKind == .demote) ? draftLevel : 0, enabled: enabled))
        }
        if succeeded, editingRule == id, reading == draftReading, surface == draftSurface, kind == draftKind, level == draftLevel, ruleEnabled == enabled { clearRuleDraft() }
        return succeeded
    }
    @discardableResult public func saveEntry() async -> Bool {
        let id = editingEntry, draftReading = dictionaryReading, draftSurface = dictionarySurface, draftAnnotation = annotation
        if let problem = ImportLimits.problem(reading: draftReading, surface: draftSurface, annotation: draftAnnotation) {
            status = problem + "。"; statusIsError = true; return false
        }
        let succeeded = await perform { store in
            let key = try CandidateKey(reading: draftReading, surface: draftSurface)
            try await store.saveEntry(DictionaryEntry(id: id ?? UUID(), key: key, annotation: draftAnnotation))
        }
        if succeeded, editingEntry == id, dictionaryReading == draftReading, dictionarySurface == draftSurface, annotation == draftAnnotation { clearDictionaryDraft() }
        return succeeded
    }
    @discardableResult public func setRuleEnabled(_ rule: CandidateRule, enabled: Bool) async -> Bool {
        await perform { store in var changed = rule; changed.enabled = enabled; try await store.setRule(changed) }
    }
    @discardableResult public func removeRule(_ id: UUID) async -> Bool { await perform { try await $0.removeRule(id) } }
    @discardableResult public func undoRule() async -> Bool {
        guard canUndoRule else { status = "取り消せるルール変更はありません。"; statusIsError = true; return false }
        let revision = snapshot.revision
        return await perform { try await $0.undoRule(expectedRevision: revision) }
    }
    @discardableResult public func removeEntry(_ id: UUID) async -> Bool { await perform { try await $0.removeEntry(id) } }
    @discardableResult public func saveLearning() async -> Bool {
        let submitted = learningDraft
        let allowed = Set(applications.split(separator: "\n").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty })
        let result = await perform { try await $0.setLearning(enabled: submitted.enabled, applications: allowed, everywhere: submitted.everywhere, useSaved: submitted.useSaved) }
        if result, learningDraft == submitted {
            let saved = LearningDraft(enabled: submitted.enabled, useSaved: submitted.useSaved, everywhere: submitted.everywhere, applications: allowed.sorted().joined(separator: "\n"))
            persistedLearning = saved; applyLearning(saved)
        }
        return result
    }
    @discardableResult public func resetStatistics(key: CandidateKey) async -> Bool { await perform { try await $0.resetStatistics(key: key) } }
    @discardableResult public func resetAllStatistics(confirmed: Bool) async -> Bool {
        guard confirmed else { return false }
        return await perform { try await $0.resetStatistics(key: nil) }
    }
    private func perform(_ action: (any SettingsStore) async throws -> Void) async -> Bool {
        guard let store else { status = "保存データを読み込めません。"; statusIsError = true; return false }
        guard !busy else { return false }
        busy = true; reloadGeneration &+= 1
        defer { busy = false }
        do {
            try await action(store)
            switch await refresh() {
            case .applied: status = "保存しました"; statusIsError = false; return true
            case .superseded: return true // A newer reload owns the displayed state.
            case .failed: return false
            }
        } catch PolicyWriteError.staleRevision {
            status = "ルールが更新されたため取り消しませんでした。内容を確認してください。"; statusIsError = true
            _ = await refresh(); return false
        } catch { status = "保存できませんでした。入力と保存先を確認してください。"; statusIsError = true; return false }
    }
}
