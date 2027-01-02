import CoreGraphics
import Foundation
import Domain
import Application
import Infrastructure
@testable import Session

@MainActor final class TestClient: SessionClient {
    var applicationIdentifier: String? = "test.allowed"
    var secureInput = false
    var caret: CGRect? = CGRect(x: 100, y: 200, width: 1, height: 18)
    var marked: [(text: String, cursor: Int)] = []
    var inserted: [String] = []
    func setMarkedText(_ text: String, cursorUTF16: Int) { marked.append((text, cursorUTF16)) }
    var phrases: [String] = []
    func setMarkedText(_ text: String, phrases ranges: [NSRange], focus: Int?) {
        setMarkedText(text, cursorUTF16: focus.map { ranges[$0].location } ?? text.utf16.count)
        phrases = ranges.enumerated().map { index, range in
            let part = (text as NSString).substring(with: range)
            return index == focus ? "[\(part)]" : part
        }
    }
    func insertText(_ text: String) { inserted.append(text) }
    /// What it tells of its field when asked for words of it, and how often it was asked.
    var surrounding: SurroundingText?
    private(set) var surroundingAsks = 0
    func surroundingText(beforeUTF16: Int, afterUTF16: Int) -> SurroundingText? {
        surroundingAsks += 1
        guard let surrounding, afterUTF16 == 0 else { return surrounding }
        return SurroundingText(before: surrounding.before, after: "", beforeIsCut: surrounding.beforeIsCut)
    }
}

@MainActor final class TestPresenter: CandidatePresenting {
    var onChoose: ((Int) -> Void)?
    var onPage: ((Int) -> Void)?
    var onRule: ((Candidate.ID, RuleKind) -> Void)?
    var onUndo: (() -> Void)?
    var shortcuts = CandidateShortcuts.defaults
    func setShortcuts(_ value: CandidateShortcuts) { shortcuts = value }
    var suggestionMode = false
    func setSuggestionMode(_ suggesting: Bool) { suggestionMode = suggesting }
    var phrases: [String] = [], focus: Int?
    func setPhrases(_ phrases: [String], focus: Int?) { self.phrases = phrases; self.focus = focus }
    var undoAvailable = false
    func setUndoAvailable(_ available: Bool) { undoAvailable = available }
    var candidates: [Candidate] = []
    var selected = 0
    var pageStart = 0
    var pageMoves: [Int] = []
    var visible = false
    var mismatch = false
    var reading = ""
    var message: String?
    var caret: CGRect?
    var shows = 0
    func show(candidates: [Candidate], selected: Int, reading: String, caret: CGRect?, message: String?) {
        self.candidates = candidates; self.selected = selected; self.reading = reading
        pageStart = selected / 8 * 8
        self.message = message; self.caret = caret; visible = !reading.isEmpty; shows += 1
    }
    func hide() { visible = false }
    var finishes = 0
    func finish() { finishes += 1; hide() }
    func selectionMatches(_ index: Int) -> Bool { visible && !mismatch && selected == index }
    func selectLineIndex(_ line: Int) -> Int? {
        let index = pageStart + line
        guard visible, (0..<8).contains(line), candidates.indices.contains(index) else { return nil }
        selected = index; return index
    }
    func scrollPage(_ delta: Int) {
        pageMoves.append(delta)
        guard !candidates.isEmpty else { return }
        pageStart = min(max(0, pageStart / 8 + delta), (candidates.count - 1) / 8) * 8
    }
    func click(_ index: Int) { selected = index; onChoose?(index) }
}

actor SessionStore: SessionPolicyStore {
    struct Confirmation: Sendable { let key: CandidateKey; let app: String?; let secure: Bool }
    private var value = PolicySnapshot()
    private var previous: [CandidateKey: CandidateRule]?
    private(set) var confirmations: [Confirmation] = []
    private(set) var reads = 0
    var failWrites = false
    var failReads = false
    var failLearning = false
    private var pauseRead: Int?
    private var paused: CheckedContinuation<Void, Never>?
    private var waiters: [(Int, CheckedContinuation<Void, Never>)] = []
    func snapshot() async throws -> PolicySnapshot {
        reads += 1
        let captured = value, number = reads
        let ready = waiters.filter { $0.0 <= reads }; waiters.removeAll { $0.0 <= reads }
        ready.forEach { $0.1.resume() }
        if number == pauseRead { await withCheckedContinuation { paused = $0 } }
        if failReads { throw TestFailure.store }
        return captured
    }
    func waitForRead(_ number: Int) async {
        if reads >= number { return }
        await withCheckedContinuation { waiters.append((number, $0)) }
    }
    func pauseSnapshot(_ number: Int) { pauseRead = number }
    func resumeSnapshot() { pauseRead = nil; paused?.resume(); paused = nil }
    func configure(failWrites: Bool = false, failReads: Bool = false, failLearning: Bool = false) {
        self.failWrites = failWrites; self.failReads = failReads; self.failLearning = failLearning
    }
    func setRule(_ rule: CandidateRule) throws {
        if failWrites { throw TestFailure.store }
        previous = value.rules; value.rules[rule.key] = rule; value.revision += 1
    }
    func removeRule(_ id: UUID) throws {
        if failWrites { throw TestFailure.store }
        previous = value.rules; value.rules = value.rules.filter { $0.value.id != id }; value.revision += 1
    }
    func undoRule() throws {
        if failWrites { throw TestFailure.store }
        guard let previous else { throw StorageError.nothingToUndo }
        value.rules = previous; value.revision += 1; self.previous = nil
    }
    private(set) var passedOver: [[CandidateKey]] = []
    func learns(from application: String?) -> Bool { true }
    func recordConfirmation(_ key: CandidateKey, passedOver: [CandidateKey], pairs: [PhrasePair], application: String?, secure: Bool) throws {
        if failLearning { throw TestFailure.store }
        self.passedOver.append(passedOver)
        confirmations.append(Confirmation(key: key, app: application, secure: secure))
    }
    private(set) var withdrawn: [CandidateKey] = []
    func withdrawConfirmations(_ keys: [CandidateKey]) { withdrawn += keys }
    func learn(_ statistics: [CandidateStatistics]) {
        value.statistics = Dictionary(uniqueKeysWithValues: statistics.map { ($0.key, $0) }); value.revision += 1
    }
    func rules() -> [CandidateKey: CandidateRule] { value.rules }
    func hideWhileTyping(_ keys: Set<CandidateKey>) { value.typingOnly = keys; value.revision += 1 }
}

actor BarrierEngine: ConversionEngine {
    private(set) var calls: [(reading: String, limit: Int)] = [], marks: [RequestPrivacy] = []
    /// After how many calls it was told to forget, and how many had an answer then.
    private(set) var forgotten: [[Int]] = []
    func forgetRequests() { forgotten.append([calls.count, calls.count - responses.count]) }
    private var responses: [Int: CheckedContinuation<[Candidate], any Error>] = [:]
    private var waiters: [(Int, CheckedContinuation<Void, Never>)] = []
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) async throws -> [Candidate] {
        calls.append((reading, limit)); marks.append(privacy); let number = calls.count
        return try await withCheckedThrowingContinuation { continuation in
            responses[number] = continuation
            let ready = waiters.filter { $0.0 <= number }; waiters.removeAll { $0.0 <= number }
            ready.forEach { $0.1.resume() }
        }
    }
    func waitForCall(_ number: Int) async {
        if calls.count >= number { return }
        await withCheckedContinuation { waiters.append((number, $0)) }
    }
    func finish(_ number: Int, with candidates: [Candidate]) { responses.removeValue(forKey: number)?.resume(returning: candidates) }
    func fail(_ number: Int) { responses.removeValue(forKey: number)?.resume(throwing: TestFailure.engine) }
}

func sessionCandidates(_ count: Int = 20, reading: String = "そしき", prefix: String = "候補") throws -> [Candidate] {
    try (0..<count).map { try testCandidate("\(prefix)\($0 + 1)", reading: reading, rank: $0, count: reading.count) }
}

@MainActor final class SessionFixture {
    let client = TestClient(), presenter = TestPresenter(), store = SessionStore()
    let session: InputSession
    init(engine: (any ConversionEngine)? = nil, storeAvailable: Bool = true, automaticSuggestionsEnabled: @escaping @MainActor () -> Bool = { false }, liveConversionEnabled: @escaping @MainActor () -> Bool = { false }, learnedLive: Bool = false, liveDelay: Duration = .milliseconds(1), shortcutSettings: @escaping @MainActor () -> CandidateShortcuts = { .defaults }, report: @escaping FailureReporter = FailureReport.ignore) throws {
        session = InputSession(composer: RomanComposer(), engine: try engine ?? ScriptedEngine([sessionCandidates()]), store: storeAvailable ? store : nil, presenter: presenter, automaticSuggestionsEnabled: automaticSuggestionsEnabled, liveConversion: { liveConversionEnabled() ? .always : learnedLive ? .learned : .off }, liveDelay: liveDelay, shortcutSettings: shortcutSettings, report: report)
        session.activate(client)
    }
    @discardableResult func press(_ code: UInt16, text: String? = nil, modifiers: KeyModifiers = []) -> Bool {
        session.handle(InputKey(code, text: text, modifiers: modifiers), client: client)
    }
    func type(_ text: String) { for c in text { _ = press(0, text: String(c)) } }
    func convert(_ input: String = "soshiki") async { type(input); press(49); await session.waitForIdle() }
}

/// A document that behaves like an application's text field.
@MainActor final class DocumentClient: SessionClient {
    var applicationIdentifier: String? = "test.document"
    var secureInput = false
    var caret: CGRect? = CGRect(x: 100, y: 200, width: 1, height: 18)
    var document = NSMutableString(string: "前文後文")
    var selection = NSRange(location: 2, length: 0)
    var marked: NSRange?
    var replaces = true, tellsMarked = true, tellsSelection = true
    /// How many questions are answered before an edit becomes visible.
    var lag = 0
    private var stale: (NSRange, String, Int)?
    var plain: String { document as String }
    var selectedRange: NSRange? {
        guard tellsSelection else { return nil }
        if let (old, _, left) = stale, left > 0 { stale?.2 = left - 1; return old }
        return selection
    }
    var markedRange: NSRange? { tellsMarked ? marked : nil }
    /// What was read out of the document, and whether it may be read at all.
    private(set) var reads: [NSRange] = []
    var tellsText = true
    func text(in range: NSRange) -> String? { reads.append(range); return tellsText && NSMaxRange(range) <= document.length ? document.substring(with: range) : nil }
    private func put(_ text: String, _ target: NSRange) -> NSRange {
        stale = (selection, plain, lag)
        document.replaceCharacters(in: target, with: text)
        return NSRange(location: target.location, length: text.utf16.count)
    }
    func setMarkedText(_ text: String, cursorUTF16: Int) {
        let range = put(text, marked ?? selection)
        marked = text.isEmpty ? nil : range; selection = NSRange(location: range.location + cursorUTF16, length: 0)
    }
    func insertText(_ text: String) {
        let range = put(text, marked ?? selection); marked = nil; selection = NSRange(location: NSMaxRange(range), length: 0)
    }
    func replace(_ range: NSRange, withMarkedText text: String, cursorUTF16: Int) {
        if replaces { selection = range }
        setMarkedText(text, cursorUTF16: cursorUTF16)
    }
    /// Like the adapter: both sides of the composition, read with `text(in:)`. It does not
    /// refuse a protected field itself, so that the session is seen not to ask there.
    var tellsSurrounding = true
    private(set) var surroundingAsks = 0
    func surroundingText(beforeUTF16: Int, afterUTF16: Int) -> SurroundingText? {
        surroundingAsks += 1
        guard tellsSurrounding, let anchor = markedRange ?? selectedRange else { return nil }
        let end = NSMaxRange(anchor), first = max(0, anchor.location - beforeUTF16), last = min(document.length, end + afterUTF16)
        func read(_ from: Int, _ to: Int) -> String? { from == to ? "" : text(in: NSRange(location: from, length: to - from)) }
        guard let before = read(first, anchor.location), let after = read(end, last) else { return nil }
        return SurroundingText(before: before, after: after, beforeIsCut: first > 0, afterIsCut: last < document.length)
    }
}
