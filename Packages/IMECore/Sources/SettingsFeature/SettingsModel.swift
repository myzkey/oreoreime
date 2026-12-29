import Foundation
import Combine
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
    public init(store: (any SettingsStore)?) { self.store = store }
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
    public var exportedDictionary: Data {
        DictionaryTable.csv(snapshot.dictionary.sorted { ($0.key.reading, $0.key.surface) < ($1.key.reading, $1.key.surface) })
    }
    public func exportDictionary(to url: URL) async {
        guard available, !busy else { return }
        busy = true
        defer { busy = false }
        let data = exportedDictionary, count = snapshot.dictionary.count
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
            dictionaryImport = preview
        } catch let error as DictionaryImportError {
            dictionaryImportError = error.localizedDescription
        } catch {
            dictionaryImportError = "ファイルを読み込めませんでした。アクセスできるファイルを選び直してください。"
        }
    }
    @discardableResult public func importDictionary() async -> Bool {
        guard let preview = dictionaryImport, canImportDictionary else { return false }
        let replacing = importReplacesAnnotations
        var imported: DictionaryImportResult?
        let saved = await perform { imported = try await $0.importEntries(preview.entries, replacingAnnotations: replacing) }
        if saved, let imported {
            dictionaryImport = nil; dictionarySearch = ""
            let updated = imported.updated > 0 ? "・注釈を更新\(imported.updated)件" : ""
            status = "\(imported.added)件を取り込みました（登録済み\(imported.skipped)件をスキップ\(updated)）"
        }
        return saved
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
        await refresh() == .applied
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
