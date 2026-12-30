import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import Session
@testable import SettingsFeature

private actor ReadOnlyPolicy: PolicySnapshotReading {
    func snapshot() -> PolicySnapshot { PolicySnapshot(revision: 41) }
}
private struct LiteralComposition: CompositionEditing {
    private var buffer = CompositionBuffer()
    var text: String { buffer.text }
    var committedText: String { buffer.text }
    var cursorUTF16: Int { buffer.utf16Cursor }
    mutating func insert(_ text: String) { buffer.insert(text) }
    mutating func deleteBackward() { buffer.deleteBackward() }
    mutating func removeFirst(_ count: Int) {
        let rest = String(buffer.text.dropFirst(count)); buffer.clear(); buffer.insert(rest)
    }
    mutating func move(_ delta: Int) { buffer.move(delta) }
    mutating func clear() { buffer.clear() }
}

private actor ControlledSettingsRepository: SettingsStore {
    private var value = SettingsSnapshot(policy: PolicySnapshot(revision: 1), learningEnabled: false, allowedApplications: ["old"])
    private var reads = 0
    private var pausedRead: Int?
    private var failRead: Int?
    private var continuation: CheckedContinuation<Void, Never>?
    private var delayWrite = false
    private var writeContinuation: CheckedContinuation<Void, Never>?
    private var writeWaiter: CheckedContinuation<Void, Never>?
    private var waiters: [(Int, CheckedContinuation<Void, Never>)] = []
    func snapshot() -> PolicySnapshot { value.policy }
    func settingsSnapshot() async throws -> SettingsSnapshot {
        reads += 1
        let number = reads, captured = value, fail = failRead == reads
        if pausedRead == number {
            await withCheckedContinuation { continuation in
                self.continuation = continuation
                let ready = waiters.filter { $0.0 <= number }; waiters.removeAll { $0.0 <= number }
                ready.forEach { $0.1.resume() }
            }
        }
        if fail { throw TestFailure.store }
        return captured
    }
    func pause(_ read: Int, failing: Bool = false) { pausedRead = read; failRead = failing ? read : nil }
    func waitForRead(_ read: Int) async {
        if reads >= read { return }
        await withCheckedContinuation { waiters.append((read, $0)) }
    }
    func resume() { continuation?.resume(); continuation = nil; pausedRead = nil }
    func changePreferences(enabled: Bool, applications: Set<String>, useSaved: Bool) {
        var policy = value.policy; policy.revision += 1; policy.useLearning = useSaved
        value = SettingsSnapshot(policy: policy, learningEnabled: enabled, allowedApplications: applications)
    }
    func pauseNextWrite() { delayWrite = true }
    func waitForWrite() async {
        if writeContinuation != nil { return }
        await withCheckedContinuation { writeWaiter = $0 }
    }
    func resumeWrite() { writeContinuation?.resume(); writeContinuation = nil; delayWrite = false }
    func setRule(_ rule: CandidateRule) async {
        if delayWrite {
            await withCheckedContinuation {
                writeContinuation = $0; writeWaiter?.resume(); writeWaiter = nil
            }
        }
        var policy = value.policy; policy.rules[rule.key] = rule; policy.revision += 1
        value = SettingsSnapshot(policy: policy, learningEnabled: value.learningEnabled, allowedApplications: value.allowedApplications)
    }
    func removeRule(_ id: UUID) throws { throw TestFailure.store }
    func undoRule() throws { throw TestFailure.store }
    func saveEntry(_ entry: DictionaryEntry) throws { throw TestFailure.store }
    func importEntries(_ entries: [DictionaryEntry], replacingAnnotations: Bool, source: DictionarySource?) throws -> DictionaryImportResult { throw TestFailure.store }
    func dictionarySources() throws -> [DictionarySource] { [] }
    func restore(_ request: RestoreRequest) throws { throw TestFailure.store }
    func removeEntry(_ id: UUID) throws { throw TestFailure.store }
    func setLearning(enabled: Bool, applications: Set<String>, everywhere: Bool, useSaved: Bool) { changePreferences(enabled: enabled, applications: applications, useSaved: useSaved) }
    func resetStatistics(key: CandidateKey?) throws { throw TestFailure.store }
}

@Suite("アーキテクチャ境界と状態所有", .timeLimit(.minutes(1))) @MainActor struct ArchitectureContractTests {
    @Test func conversionAcceptsAReadOnlyRepository() async throws {
        let pool = try sessionCandidates(9)
        let result = try await ConversionService(engine: ScriptedEngine([pool]), store: ReadOnlyPolicy()).convert("そしき")
        #expect(result.policyRevision == 41 && result.candidates == pool)
    }
    @Test func sessionUsesInjectedCompositionWithoutRomanConverter() async {
        let client = TestClient(), session = InputSession(composer: LiteralComposition(), engine: ScriptedEngine(), store: SessionStore(), presenter: TestPresenter())
        session.activate(client)
        #expect(session.handle(InputKey(0, text: "raw-text😀"), client: client))
        #expect(client.marked.last?.text == "raw-text😀" && session.cursorUTF16 == 10)
        #expect(session.handle(InputKey(36), client: client))
        #expect(client.inserted == ["raw-text😀"])
    }
    @Test func repositoryReturnsAtomicImmutableSettingsSnapshot() async throws {
        try await withTestStore { store, _ in
            try await store.setLearning(enabled: true, applications: ["first"], useSaved: false)
            let first = await store.settingsSnapshot()
            try await store.setLearning(enabled: false, applications: ["second"], useSaved: true)
            let second = await store.settingsSnapshot()
            #expect(first.learningEnabled && !first.policy.useLearning && first.allowedApplications == ["first"])
            #expect(!second.learningEnabled && second.policy.useLearning && second.allowedApplications == ["second"])
            #expect(second.policy.revision == first.policy.revision + 1)
        }
    }
    @Test func closeIsIdempotentAndClosedConnectionCannotWrite() async throws {
        try await withTestStore { store, url in
            let rule = try CandidateRule(key: testKey("組織"), kind: .pin)
            try await store.setRule(rule); let before = await store.snapshot()
            await store.close(); await store.close()
            do { try await store.setRule(CandidateRule(key: testKey("姐式"), kind: .block)); Issue.record("Closed connection accepted a write") }
            catch StorageError.unavailable { }
            catch { Issue.record("Unexpected closed-store error: \(error)") }
            #expect(await store.snapshot().rules == before.rules)
            #expect(await store.settingsSnapshot().policy.revision == before.revision)
            let reopened = try SQLiteStore(url: url)
            #expect(await reopened.snapshot().rules == before.rules); await reopened.close()
        }
    }
    @Test(arguments: [false, true]) func olderSettingsReplyOrErrorCannotOverwriteNewerReload(failure: Bool) async {
        let store = ControlledSettingsRepository(), model = SettingsModel(store: store)
        await store.pause(1, failing: failure)
        let old = Task { await model.reload() }
        await store.waitForRead(1)
        await store.changePreferences(enabled: true, applications: ["new"], useSaved: false)
        #expect(await model.reload())
        await store.resume(); #expect(await old.value == false)
        #expect(model.snapshot.revision == 2 && model.learning && !model.useLearning && model.applications == "new" && !model.statusIsError)
    }
    @Test func editedLearningDraftSurvivesReloadAndUnrelatedSave() async throws {
        try await withTestStore { store, _ in
            try await store.setLearning(enabled: true, applications: ["persisted"], useSaved: true)
            let model = SettingsModel(store: store); await model.reload()
            model.learning = false; model.useLearning = false; model.applications = " test.unsaved "
            try await store.setLearning(enabled: true, applications: ["external"], useSaved: true)
            await model.reload()
            #expect(!model.learning && !model.useLearning && model.applications == " test.unsaved ")
            model.reading = "そしき"; model.surface = "組織"; #expect(await model.saveRule())
            #expect(!model.learning && !model.useLearning && model.applications == " test.unsaved ")
            #expect(await model.saveLearning())
            #expect(model.applications == "test.unsaved" && !model.statusIsError)
            let saved = await store.settingsSnapshot()
            #expect(!saved.learningEnabled && !saved.policy.useLearning && saved.allowedApplications == ["test.unsaved"])
        }
    }
    @Test func draftEditedWhileLoadingIsNotReplacedByPersistedPreferences() async {
        let store = ControlledSettingsRepository(), model = SettingsModel(store: store)
        await store.pause(1)
        let request = Task { await model.reload() }; await store.waitForRead(1)
        model.applications = "local edit"
        await store.resume(); #expect(await request.value)
        #expect(model.applications == "local edit" && model.snapshot.revision == 1)
    }
    @Test func uneditedLearningPreferencesFollowRepositoryReload() async {
        let store = ControlledSettingsRepository(), model = SettingsModel(store: store)
        #expect(await model.reload()); #expect(model.applications == "old")
        await store.changePreferences(enabled: true, applications: ["new"], useSaved: false)
        #expect(await model.reload()); #expect(model.learning && !model.useLearning && model.applications == "new")
    }
    @Test func committedSaveRemainsSuccessfulWhenNewerReloadOwnsPresentation() async {
        let store = ControlledSettingsRepository(), model = SettingsModel(store: store)
        model.reading = "そしき"; model.surface = "組織"
        await store.pause(1)
        let write = Task { await model.saveRule() }; await store.waitForRead(1)
        await store.changePreferences(enabled: true, applications: ["latest"], useSaved: false)
        #expect(await model.reload())
        await store.resume(); #expect(await write.value)
        #expect(model.snapshot.revision == 3 && model.snapshot.rules.count == 1 && model.applications == "latest")
        #expect(model.reading.isEmpty && !model.busy && !model.statusIsError)
    }
    @Test func startingSaveInvalidatesAnAlreadyPendingReload() async {
        let store = ControlledSettingsRepository(), model = SettingsModel(store: store)
        await store.pause(1)
        let read = Task { await model.reload() }; await store.waitForRead(1)
        model.reading = "そしき"; model.surface = "組織"; await store.pauseNextWrite()
        let write = Task { await model.saveRule() }; await store.waitForWrite()
        await store.resume(); #expect(await read.value == false)
        #expect(model.snapshot.revision == 0 && model.busy)
        await store.resumeWrite(); #expect(await write.value)
        #expect(model.snapshot.revision == 2 && model.snapshot.rules.count == 1 && !model.busy)
    }
}
