import Foundation
import Testing
import Domain
import Application
import Infrastructure
import CSQLite

private func key(_ surface: String, _ reading: String = "そしき") throws -> CandidateKey { try CandidateKey(reading: reading, surface: surface) }
private func candidate(_ surface: String, rank: Int = 0, count: Int = 3) throws -> Candidate {
    Candidate(key: try key(surface), span: TextSpan(count: count), engineRank: rank)
}
private func temporaryStore() throws -> (SQLiteStore, URL) {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("oreoreime-tests-\(UUID().uuidString)")
    return (try SQLiteStore(url: dir.appendingPathComponent("db.sqlite3")), dir)
}
private actor FakeEngine: ConversionEngine {
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) async throws -> [Candidate] {
        try [candidate("姐式"), candidate("組織", rank: 1), candidate("姐式の構成", rank: 2)]
    }
}

@Test func exactBlockAndPinBeatLearningAndDictionary() throws {
    let block = try CandidateRule(key: key("姐式"), kind: .block)
    let pin = try CandidateRule(key: key("組織"), kind: .pin)
    let snapshot = PolicySnapshot(rules: [block.key: block, pin.key: pin], statistics: [block.key: CandidateStatistics(key: block.key, positiveCount: 10000)])
    let pool = try [candidate("姐式"), candidate("組織", rank: 20), candidate("姐式の構成", rank: 1),
                    Candidate(key: key("姐式"), span: TextSpan(count: 3), engineRank: 100, isDictionary: true)]
    let result = RankingPolicy.rank(pool, snapshot: snapshot)
    #expect(result.map(\.key.surface) == ["組織", "姐式の構成"])
}
@Test func normalizationPreservesSurfaceDistinctions() throws {
    #expect(try key("組織", "ソシキ") == key("組織", "そしき"))
    #expect(try key("が", "ガ") == key("か\u{3099}", "か\u{3099}"))
    #expect(try key("Ａ") != key("A"))
    #expect(try key("A") != key("a"))
    #expect(try key("マージ", "まーじ").reading == "まーじ")
    #expect(try key("マージ", "マージ").reading == "まーじ")
    #expect(try key("コーヒー", "コーヒー").reading == "こーひー")
    #expect(try key("スーパー", "スーパー").reading == "すーぱー")
    #expect(try key("マージ", "まーじ") != key("マージ", "まあじ"))
    #expect(throws: ValidationError.self) { try key("") }
}
@Test func dedupKeepsDifferentSpansAndDeterministicOrder() throws {
    let pool = try [candidate("組織", count: 2), candidate("組織", count: 3), candidate("阻止機"), candidate("組織", count: 3)]
    let expected = RankingPolicy.rank(pool, snapshot: PolicySnapshot())
    #expect(expected.count == 3)
    #expect(RankingPolicy.rank(pool.reversed(), snapshot: PolicySnapshot()) == expected)
}
@Test func graphemeEditingAndUTF16Boundary() {
    var buffer = CompositionBuffer()
    buffer.insert("あ👨‍👩‍👧‍👦か\u{3099}")
    #expect(buffer.cursor == 3)
    #expect(buffer.utf16Cursor == buffer.text.utf16.count)
    buffer.move(-1); buffer.deleteBackward()
    #expect(buffer.text == "あか\u{3099}")
    #expect(buffer.utf16Cursor == 1)
    buffer.move(100); buffer.insert("き"); #expect(buffer.cursor == 3)
}
@Test func romanComposerContract() {
    var composer = RomanComposer()
    for character in "soshiki" { composer.insert(String(character)) }
    #expect(composer.text == "そしき")
    composer.move(-1); composer.deleteBackward()
    #expect(composer.text == "そき")
    composer.clear(); composer.insert("konnichiha")
    #expect(composer.text == "こんにちは")
    composer.clear(); composer.insert("nihon"); #expect(composer.committedText == "にほん")
}
@Test(arguments: [("ma-ji", "まーじ"), ("su-pa-", "すーぱー"), ("ko-hi-", "こーひー"), ("ra-men", "らーめん")])
func romanComposerLongVowels(input: String, expected: String) {
    var composer = RomanComposer()
    for character in input { composer.insert(String(character)) }
    #expect(composer.committedText == expected)
}
@Test func romanComposerLongVowelEditing() {
    var composer = RomanComposer()
    composer.insert("ma-ji")
    composer.move(-1)
    composer.deleteBackward()
    #expect(composer.text == "まじ")
    composer.insert("-")
    #expect(composer.text == "まーじ")
    #expect(composer.cursorUTF16 == 2)
}
@Test @MainActor func staleRevisionCannotApplyAfterEditOrFocusChange() {
    let gate = RevisionGate()
    let request = gate.invalidate(); #expect(gate.accepts(request))
    gate.invalidate(); #expect(!gate.accepts(request))
    let next = gate.invalidate(); gate.invalidate(); #expect(!gate.accepts(next))
}
@Test func persistenceUndoAndKeyEditing() async throws {
    let (store, dir) = try temporaryStore(); defer { try? FileManager.default.removeItem(at: dir) }
    let block = try CandidateRule(key: key("姐式"), kind: .block)
    try await store.setRule(block)
    let pin = try CandidateRule(id: block.id, key: key("組織"), kind: .pin)
    try await store.setRule(pin)
    #expect(await store.snapshot().rules[block.key] == nil)
    try await store.undoRule()
    #expect(await store.snapshot().rules[block.key] == block)
    #expect(await store.snapshot().rules[pin.key] == nil)
    let reopened = try SQLiteStore(url: dir.appendingPathComponent("db.sqlite3"))
    #expect(await reopened.snapshot().isBlocked(block.key))
    await reopened.close(); await store.close()
}
@Test func dictionaryMergeAndZeroCandidatesFallback() async throws {
    let (store, dir) = try temporaryStore(); defer { try? FileManager.default.removeItem(at: dir) }
    let entry = try DictionaryEntry(key: key("俺俺組織"))
    try await store.saveEntry(entry)
    let service = ConversionService(engine: FakeEngine(), store: store)
    #expect(try await service.convert("ソシキ").candidates.contains { $0.key == entry.key })
    for surface in ["姐式", "組織", "姐式の構成", "俺俺組織"] {
        try await store.setRule(CandidateRule(key: key(surface), kind: .block))
    }
    #expect(try await service.convert("そしき").candidates.isEmpty)
    #expect(await store.snapshot().dictionary.count == 1)
    await store.close()
}
@Test func learningGatesAndIndependentReset() async throws {
    let (store, dir) = try temporaryStore(); defer { try? FileManager.default.removeItem(at: dir) }
    let selected = try key("組織")
    try await store.setLearning(enabled: false, applications: [], everywhere: true, useSaved: true)
    try await store.recordConfirmation(selected, application: "allowed", secure: false)
    #expect(await store.snapshot().statistics.isEmpty)
    try await store.setLearning(enabled: true, applications: ["allowed"], useSaved: true)
    try await store.recordConfirmation(selected, application: nil, secure: false)
    try await store.recordConfirmation(selected, application: "unknown", secure: false)
    try await store.recordConfirmation(selected, application: "allowed", secure: true)
    #expect(await store.snapshot().statistics.isEmpty)
    try await store.recordConfirmation(selected, application: "allowed", secure: false)
    #expect(await store.snapshot().statistics[selected]?.positiveCount == 1)
    try await store.saveEntry(DictionaryEntry(key: selected))
    try await store.setRule(CandidateRule(key: selected, kind: .pin))
    try await store.resetStatistics()
    let snapshot = await store.snapshot()
    #expect(snapshot.statistics.isEmpty && snapshot.dictionary.count == 1 && snapshot.rules.count == 1)
    await store.close()
}
@Test func failedWritePreservesSnapshotAndUndo() async throws {
    let (store, dir) = try temporaryStore(); defer { try? FileManager.default.removeItem(at: dir) }
    let block = try CandidateRule(key: key("姐式"), kind: .block)
    try await store.setRule(block)
    let before = await store.snapshot()
    var lock: OpaquePointer?
    #expect(sqlite3_open(dir.appendingPathComponent("db.sqlite3").path, &lock) == SQLITE_OK)
    defer { sqlite3_close(lock) }
    #expect(sqlite3_exec(lock, "BEGIN IMMEDIATE", nil, nil, nil) == SQLITE_OK)
    do { try await store.setRule(CandidateRule(key: key("組織"), kind: .pin)); Issue.record("Write should fail under lock") }
    catch { }
    #expect(await store.snapshot().revision == before.revision)
    #expect(await store.snapshot().rules == before.rules)
    sqlite3_exec(lock, "ROLLBACK", nil, nil, nil)
    try await store.undoRule()
    #expect(await store.snapshot().rules.isEmpty)
    await store.close()
}
@Test func corruptDatabaseIsNotSilentlyReset() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("oreoreime-corrupt-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    let url = dir.appendingPathComponent("db.sqlite3"), content = Data("not a database".utf8)
    try content.write(to: url)
    #expect(throws: (any Error).self) { try SQLiteStore(url: url) }
    #expect(try Data(contentsOf: url) == content)
}
@Test func policyPerformanceWithTenThousandRules() throws {
    var rules: [CandidateKey: CandidateRule] = [:]
    for i in 0..<10000 {
        let k = try key("候補\(i)"); rules[k] = try CandidateRule(key: k, kind: .boost, weight: 1)
    }
    let snapshot = PolicySnapshot(rules: rules)
    let pool = try (0..<100).map { try candidate("候補\($0)", rank: $0) }
    var times: [Double] = []
    for _ in 0..<100 {
        let start = ContinuousClock.now
        #expect(RankingPolicy.rank(pool, snapshot: snapshot).count == 100)
        let d = start.duration(to: .now).components
        times.append(Double(d.seconds) * 1000 + Double(d.attoseconds) / 1e15)
    }
    print("Policy 100 candidates / 10k rules p95: \(times.sorted()[94]) ms")
}
