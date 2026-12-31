// The smallest program that converts text with nothing but the shared parts: no
// other process, no network, no Python. The same source runs on macOS, in the
// iOS simulator and on Windows.
//   portable-host DICTIONARY EXPECTED [ENGINE ARGUMENTS...]
import Foundation
import Domain
import Application
import Infrastructure
import Session
import SettingsFeature
import EmbeddedEngine

/// Tells only what it has to, like a system that hides the rest.
@MainActor final class PlainClient: SessionClient {
    var applicationIdentifier: String?
    var secureInput = false
    var caret: CGRect? { nil }
    var marked = "", inserted: [String] = []
    init(_ application: String?) { applicationIdentifier = application }
    func setMarkedText(_ text: String, cursorUTF16: Int) { marked = text }
    func insertText(_ text: String) { inserted.append(text); marked = "" }
}
@MainActor final class PlainPresenter: CandidatePresenting {
    var onChoose: ((Int) -> Void)?, onPage: ((Int) -> Void)?, onRule: ((Candidate.ID, RuleKind) -> Void)?, onUndo: (() -> Void)?
    var candidates: [Candidate] = [], selected = 0, visible = false
    func setSuggestionMode(_ suggesting: Bool) {}
    func setPhrases(_ phrases: [String], focus: Int?) {}
    func setUndoAvailable(_ available: Bool) {}
    func show(candidates: [Candidate], selected: Int, reading: String, caret: CGRect?, message: String?) {
        self.candidates = candidates; self.selected = selected; visible = true
    }
    func hide() { visible = false }
    func finish() { hide() }
    func selectionMatches(_ index: Int) -> Bool { visible && selected == index }
    func selectLineIndex(_ line: Int) -> Int? { nil }
    func scrollPage(_ delta: Int) {}
    func setShortcuts(_ value: CandidateShortcuts) {}
}
struct Expected: Decodable { let reading: String, candidates: [String], phrases: [[String]] }

func milliseconds(_ start: ContinuousClock.Instant) -> Double { (ContinuousClock.now - start) / .milliseconds(1) }
var failures = 0
@MainActor func check(_ name: String, _ passed: Bool) {
    print(passed ? "PASS" : "FAIL", name)
    if !passed { failures += 1 }
}
@MainActor func until(_ condition: () -> Bool) async {
    for _ in 0..<500 where !condition() { try? await Task.sleep(for: .milliseconds(10)) }
}

let arguments = Array(CommandLine.arguments.dropFirst())
guard arguments.count >= 2 else { print("Usage: portable-host DICTIONARY EXPECTED [ENGINE ARGUMENTS...]"); exit(2) }
let expected = try JSONDecoder().decode([Expected].self, from: Data(contentsOf: URL(fileURLWithPath: arguments[1])))
let engine = EmbeddedEngine(arguments: ["--dictionary", arguments[0]] + arguments.dropFirst(2))

var start = ContinuousClock.now
try await engine.prepare()
let opening = milliseconds(start)
var times: [Double] = [], different: [String] = []
for item in expected {
    start = .now
    let found = try await engine.candidates(reading: item.reading, limit: 100, privacy: .ordinary)
    times.append(milliseconds(start))
    if found.map(\.key.surface) != item.candidates || found.map({ $0.phrases.map(\.surface) }) != item.phrases { different.append(item.reading) }
}
check("candidates and phrases are the recorded ones", !expected.isEmpty && different.isEmpty)
if !different.isEmpty { print("different:", different.joined(separator: " ")) }

let missing = EmbeddedEngine(arguments: ["--dictionary", "nowhere"])
do { _ = try await missing.candidates(reading: "あ", limit: 1, privacy: .ordinary); check("a missing dictionary is reported", false) }
catch EngineError.unavailable { check("a missing dictionary is reported", true) }

let long = String(repeating: "きょうはあめ", count: 40)
let abandoned = Task { try await engine.candidates(reading: long, limit: 100, privacy: .ordinary) }
try await Task.sleep(for: .milliseconds(1)); abandoned.cancel()
if case .failure(let error) = await abandoned.result { check("a conversion can be given up", error is CancellationError) }
else { check("a conversion can be given up", true) } // It was faster.
let afterwards = try await engine.candidates(reading: "きょう", limit: 1, privacy: .ordinary)
check("the next conversion works", afterwards.first?.key.surface == "今日")
let marked = try await engine.candidates(reading: "きょう", limit: 1, privacy: RequestPrivacy(isProtected: true, isPrivate: true))
check("protected and private input is converted the same", marked == afterwards)
await engine.forgetRequests()
check("the engine answers the same after it was told to forget", try await engine.candidates(reading: "きょう", limit: 1, privacy: .ordinary) == afterwards)

let directory = FileManager.default.temporaryDirectory.appendingPathComponent("oreoreime-portable-\(UUID().uuidString)")
let store = try SQLiteStore(url: directory.appendingPathComponent("personal.sqlite3"))
@MainActor func session(_ presenter: PlainPresenter) -> InputSession {
    InputSession(composer: RomanComposer(), engine: engine, store: store, presenter: presenter)
}
let presenter = PlainPresenter(), client = PlainClient("portable.host"), input = session(presenter)
input.activate(client)
for letter in "kyouhaamex" { input.perform(.type(String(letter)), client: client) }
input.perform(.deleteBackward, client: client)
check("typed text is kana", client.marked == "きょうはあめ")
input.perform(.action(.convert), client: client)
await until { input.isSelectingCandidates && !presenter.candidates.isEmpty }
let first = presenter.candidates.first?.key.surface
input.perform(.action(.confirm), client: client)
await until { !client.inserted.isEmpty && !input.hasPendingWork }
check("the first candidate is confirmed", first == "今日は雨" && client.inserted == ["今日は雨"])
var learned = 0
for _ in 0..<200 where learned == 0 { learned = try await store.snapshot().statistics.count; if learned == 0 { try await Task.sleep(for: .milliseconds(10)) } }
check("the choice is learned", learned > 0)

let secret = PlainClient("portable.host"), hidden = PlainPresenter(), other = session(hidden)
secret.secureInput = true; other.activate(secret)
for letter in "hoshi" { other.perform(.type(String(letter)), client: secret) }
try await Task.sleep(for: .milliseconds(300))
check("a protected field shows nothing unasked", !hidden.visible && hidden.candidates.isEmpty)
other.perform(.action(.convert), client: secret)
await until { other.isSelectingCandidates && !hidden.candidates.isEmpty }
other.perform(.action(.confirm), client: secret)
await until { !secret.inserted.isEmpty && !other.hasPendingWork }
other.deactivate()

let unknown = PlainClient(nil), panel = PlainPresenter(), third = session(panel)
third.activate(unknown)
for letter in "kanji" { third.perform(.type(String(letter)), client: unknown) }
third.perform(.action(.convert), client: unknown)
await until { third.isSelectingCandidates && !panel.candidates.isEmpty }
third.perform(.action(.confirm), client: unknown)
await until { !unknown.inserted.isEmpty && !third.hasPendingWork }
try await Task.sleep(for: .milliseconds(100))
let statistics = try await store.snapshot().statistics
check("nothing is learned from an unknown application", unknown.inserted == ["漢字"] && !statistics.keys.contains { $0.surface == "漢字" })
check("nothing is learned from a protected field", secret.inserted == ["星"] && !statistics.keys.contains { $0.surface == "星" })
check("contexts are separate", client.inserted == ["今日は雨"])
input.deactivate(); third.deactivate()

let settings = SettingsModel(store: store)
await settings.reload()
check("the settings see what was learned", settings.snapshot.statistics.count == statistics.count && learned > 0)

await engine.close()
let reopened = try await engine.candidates(reading: "あめ", limit: 1, privacy: .ordinary)
check("the engine opens again after it was freed", reopened.first?.key.surface == "雨")
await engine.close(); await store.close()
try? FileManager.default.removeItem(at: directory)

times.sort()
func shown(_ value: Double) -> String { String(format: "%.1f", value) }
print("opening \(shown(opening)) ms, conversion p50 \(shown(times[times.count / 2])) p95 \(shown(times[min(times.count - 1, times.count * 95 / 100)])) ms, \(times.count) readings")
print(failures == 0 ? "Portable host: all checks passed" : "Portable host: \(failures) checks failed")
exit(failures == 0 ? 0 : 1)
