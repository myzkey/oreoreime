import Foundation
import Domain
import Application
import Infrastructure

func testKey(_ surface: String, reading: String = "そしき") throws -> CandidateKey {
    try CandidateKey(reading: reading, surface: surface)
}

func testCandidate(_ surface: String, reading: String = "そしき", rank: Int = 0,
                   start: Int = 0, count: Int = 3, dictionary: Bool = false) throws -> Candidate {
    Candidate(key: try testKey(surface, reading: reading), span: TextSpan(start: start, count: count),
              engineRank: rank, isDictionary: dictionary)
}

@MainActor func withTestStore(_ body: @MainActor (SQLiteStore, URL) async throws -> Void) async throws {
    let directory = FileManager.default.temporaryDirectory.appendingPathComponent("oreoreime-contract-\(UUID())")
    let url = directory.appendingPathComponent("test.sqlite3")
    let store = try SQLiteStore(url: url)
    do { try await body(store, url) }
    catch {
        await store.close()
        try? FileManager.default.removeItem(at: directory)
        throw error
    }
    await store.close()
    try FileManager.default.removeItem(at: directory)
}

/// Most tests are about ordinary input. The app itself has to say it each time.
extension ConversionEngine {
    func candidates(reading: String, limit: Int) async throws -> [Candidate] { try await candidates(reading: reading, limit: limit, privacy: .ordinary) }
}
extension ConversionService {
    init(engine: any ConversionEngine, store: any PolicySnapshotReading, clock: LocalClock = .system, addresses: (any AddressLookup)? = nil, loanwords: (any LoanwordLookup)? = nil, personal: PersonalData = .all) {
        self.init(engine: engine, store: store, privacy: .ordinary, clock: clock, addresses: addresses, loanwords: loanwords, personal: personal)
    }
}

enum TestFailure: Error { case engine, store }

actor MemoryPolicyStore: PolicyStore {
    private var value: PolicySnapshot
    private(set) var reads = 0
    let fail: Bool
    init(_ value: PolicySnapshot = PolicySnapshot(), fail: Bool = false) { self.value = value; self.fail = fail }
    func snapshot() throws -> PolicySnapshot {
        reads += 1
        if fail { throw TestFailure.store }
        return value
    }
    func setRule(_ rule: CandidateRule) { value.rules[rule.key] = rule; value.revision += 1 }
    func removeRule(_ id: UUID) { value.rules = value.rules.filter { $0.value.id != id }; value.revision += 1 }
    func undoRule() throws { throw StorageError.nothingToUndo }
}

actor ScriptedEngine: ConversionEngine {
    struct Call: Equatable, Sendable { let reading: String; let limit: Int }
    private let batches: [[Candidate]]
    private let fail: Bool
    private(set) var calls: [Call] = []
    init(_ batches: [[Candidate]] = [[]], fail: Bool = false) { self.batches = batches; self.fail = fail }
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) throws -> [Candidate] {
        calls.append(Call(reading: reading, limit: limit))
        if fail { throw TestFailure.engine }
        return batches[min(calls.count - 1, batches.count - 1)]
    }
}

// Explicit barriers make the in-flight policy test independent of timing/sleeps.
actor SuspendedEngine: ConversionEngine {
    private var started = false
    private var startWaiters: [CheckedContinuation<Void, Never>] = []
    private var response: CheckedContinuation<[Candidate], Never>?
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) async -> [Candidate] {
        await withCheckedContinuation { continuation in
            response = continuation
            started = true
            startWaiters.forEach { $0.resume() }; startWaiters.removeAll()
        }
    }
    func waitUntilStarted() async {
        if started { return }
        await withCheckedContinuation { startWaiters.append($0) }
    }
    func complete(_ candidates: [Candidate]) { response?.resume(returning: candidates); response = nil }
}
