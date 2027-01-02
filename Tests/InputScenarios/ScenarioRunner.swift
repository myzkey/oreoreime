import CoreGraphics
import Foundation
import Domain
import Application
import Infrastructure
import Session

/// Key names of scenarios and the keys of a US keyboard that they stand for.
public enum ScenarioKeys {
    static let named: [String: UInt16] = [
        "space": 49, "return": 36, "enter": 76, "escape": 53, "delete": 51, "tab": 48,
        "left": 123, "right": 124, "down": 125, "up": 126, "pagedown": 121, "pageup": 116,
        "eisu": 102, "kana": 104, "f6": 97, "f7": 98, "f8": 100, "f9": 101, "f10": 109
    ]
    static let characters: [Character: UInt16] = [
        "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9, "b": 11, "q": 12, "w": 13,
        "e": 14, "r": 15, "y": 16, "t": 17, "1": 18, "2": 19, "3": 20, "4": 21, "6": 22, "5": 23, "=": 24, "9": 25,
        "7": 26, "-": 27, "8": 28, "0": 29, "]": 30, "o": 31, "u": 32, "[": 33, "i": 34, "p": 35, "l": 37, "j": 38,
        "'": 39, "k": 40, ";": 41, "\\": 42, ",": 43, "/": 44, "n": 45, "m": 46, ".": 47, "`": 50
    ]
    static let modifiers: [String: KeyModifiers] = ["shift": .shift, "control": .control, "option": .option, "command": .command]

    /// A character as it is typed: an upper-case letter with Shift.
    static func typed(_ character: Character) -> InputKey {
        let lower = Character(character.lowercased())
        let shift = character.isUppercase && character.isASCII
        return InputKey(characters[lower] ?? 0, text: String(character), modifiers: shift ? .shift : [])
    }

    /// `shift+left`, `control+shift+r`, `space`, or one character.
    public static func key(_ name: String) -> InputKey? {
        var parts = name.split(separator: "+", omittingEmptySubsequences: false).map(String.init)
        guard let last = parts.popLast(), !last.isEmpty else { return nil }
        var modifiers: KeyModifiers = []
        for part in parts { guard let modifier = Self.modifiers[part] else { return nil }; modifiers.insert(modifier) }
        if let code = named[last] {
            return InputKey(code, text: code == 49 ? " " : code == 48 ? "\t" : nil, modifiers: modifiers)
        }
        guard last.count == 1, let character = last.first else { return nil }
        if modifiers.contains(.control), let code = characters[character], let scalar = character.asciiValue, character.isLetter {
            // Control gives the control character, as AppKit does.
            return InputKey(code, text: String(UnicodeScalar(scalar & 0x1F)), modifiers: modifiers)
        }
        let key = typed(character)
        return InputKey(key.code, text: key.text, modifiers: modifiers.union(key.modifiers))
    }
}

/// A field of an application: a document with a caret, like NSTextView.
@MainActor final class ScenarioClient: SessionClient {
    var applicationIdentifier: String?
    var secureInput = false
    var caret: CGRect? = CGRect(x: 100, y: 200, width: 1, height: 18)
    let document: NSMutableString
    var selection: NSRange
    private var marked: NSRange?
    private(set) var markedText = ""
    private(set) var phrases: [String] = []
    private let log: (String) -> Void
    var plain: String { document as String }

    init(application: String, text: String, selection: NSRange?, log: @escaping (String) -> Void) {
        applicationIdentifier = application; document = NSMutableString(string: text)
        self.selection = selection ?? NSRange(location: document.length, length: 0); self.log = log
    }
    var selectedRange: NSRange? { selection }
    var markedRange: NSRange? { marked }
    func text(in range: NSRange) -> String? { NSMaxRange(range) <= document.length ? document.substring(with: range) : nil }
    private func put(_ text: String, _ target: NSRange) -> NSRange {
        document.replaceCharacters(in: target, with: text)
        return NSRange(location: target.location, length: text.utf16.count)
    }
    func setMarkedText(_ text: String, cursorUTF16: Int) {
        let range = put(text, marked ?? selection)
        marked = text.isEmpty ? nil : range; markedText = text; phrases = []
        selection = NSRange(location: range.location + cursorUTF16, length: 0)
    }
    func setMarkedText(_ text: String, phrases ranges: [NSRange], focus: Int?) {
        setMarkedText(text, cursorUTF16: focus.map { ranges[$0].location } ?? text.utf16.count)
        phrases = ranges.enumerated().map { index, range in
            let part = (text as NSString).substring(with: range)
            return index == focus ? "[\(part)]" : part
        }
    }
    func insertText(_ text: String) {
        let range = put(text, marked ?? selection); marked = nil; markedText = ""; phrases = []
        selection = NSRange(location: NSMaxRange(range), length: 0)
        log(text)
    }
    func replace(_ range: NSRange, withMarkedText text: String, cursorUTF16: Int) {
        selection = range; marked = nil
        setMarkedText(text, cursorUTF16: cursorUTF16)
    }
    func surroundingText(limitUTF16 limit: Int) -> SurroundingText? {
        guard let anchor = marked ?? Optional(selection) else { return nil }
        let end = NSMaxRange(anchor), first = max(0, anchor.location - limit), last = min(document.length, end + limit)
        return SurroundingText(before: document.substring(with: NSRange(location: first, length: anchor.location - first)),
                               after: document.substring(with: NSRange(location: end, length: last - end)),
                               beforeIsCut: first > 0, afterIsCut: last < document.length)
    }
}

/// The candidate window, eight to a page.
@MainActor final class ScenarioPresenter: CandidatePresenting {
    var onChoose: ((Int) -> Void)?
    var onPage: ((Int) -> Void)?
    var onRule: ((Candidate.ID, RuleKind) -> Void)?
    var onUndo: (() -> Void)?
    private(set) var candidates: [Candidate] = []
    private(set) var selected = 0
    private(set) var visible = false
    private var pageStart = 0
    func setUndoAvailable(_ available: Bool) {}
    func show(candidates: [Candidate], selected: Int, reading: String, caret: CGRect?, message: String?) {
        self.candidates = candidates; self.selected = selected; pageStart = selected / 8 * 8; visible = !reading.isEmpty
    }
    func hide() { visible = false }
    func selectionMatches(_ index: Int) -> Bool { visible && selected == index }
    func selectLineIndex(_ line: Int) -> Int? {
        let index = pageStart + line
        guard visible, (0..<8).contains(line), candidates.indices.contains(index) else { return nil }
        selected = index; return index
    }
    func scrollPage(_ delta: Int) {
        guard !candidates.isEmpty else { return }
        pageStart = min(max(0, pageStart / 8 + delta), (candidates.count - 1) / 8) * 8
    }
}

/// Rules and confirmations in memory; nothing is written anywhere.
actor ScenarioStore: SessionPolicyStore {
    private var value = PolicySnapshot()
    private var previous: [CandidateKey: CandidateRule]?
    private(set) var confirmations = 0
    func snapshot() -> PolicySnapshot { value }
    func setRule(_ rule: CandidateRule) { previous = value.rules; value.rules[rule.key] = rule; value.revision += 1 }
    func removeRule(_ id: UUID) { previous = value.rules; value.rules = value.rules.filter { $0.value.id != id }; value.revision += 1 }
    func undoRule() throws {
        guard let previous else { throw StorageError.nothingToUndo }
        value.rules = previous; value.revision += 1; self.previous = nil
    }
    func learns(from application: String?) -> Bool { true }
    func recordConfirmation(_ key: CandidateKey, passedOver: [CandidateKey], pairs: [PhrasePair], application: String?, secure: Bool) {
        // As the real store does, nothing of a protected field is kept.
        if !secure { confirmations += 1 }
    }
    func withdrawConfirmations(_ keys: [CandidateKey]) { confirmations = max(0, confirmations - 1) }
}

/// Answers from the words of a scenario. While it holds, it keeps each answer
/// back until its reading is released, so that answers arrive in the order a
/// scenario gives.
actor ScenarioEngine: ConversionEngine {
    private let words: [String: [String]], readings: [String: [String]]
    private(set) var calls: [String] = []
    private var holding = false
    private var released: Set<String> = []
    private var held: [(continuation: CheckedContinuation<[Candidate], any Error>, reading: String)] = []
    init(words: [String: [String]], readings: [String: [String]]) { self.words = words; self.readings = readings }

    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) async throws -> [Candidate] {
        calls.append(reading)
        guard holding, !released.contains(reading) else { return try answer(reading) }
        return try await withCheckedThrowingContinuation { held.append(($0, reading)) }
    }
    func readings(of text: String, limit: Int, privacy: RequestPrivacy) -> [String] { readings[text] ?? [] }
    func hold(_ value: Bool) {
        holding = value; released = []
        if !value { for reading in Set(held.map(\.reading)) { _ = release(reading) } }
    }
    /// Answers what was asked for this reading, and from now on answers it at once.
    /// False when it was never asked for.
    func release(_ reading: String) -> Bool {
        released.insert(reading)
        let now = held.filter { $0.reading == reading }; held.removeAll { $0.reading == reading }
        for request in now {
            do { request.continuation.resume(returning: try answer(reading)) } catch { request.continuation.resume(throwing: error) }
        }
        return calls.contains(reading)
    }
    var heldCount: Int { held.count }
    func asked(_ reading: String) -> Bool { calls.contains(reading) }

    private func answer(_ reading: String) throws -> [Candidate] {
        guard let entry = words.first(where: { $0.key.replacingOccurrences(of: "/", with: "") == reading }) else {
            return [Candidate(key: try CandidateKey(reading: reading, surface: reading), span: TextSpan(count: reading.count), engineRank: 0)]
        }
        let parts = entry.key.split(separator: "/")
        return try entry.value.enumerated().map { rank, spelling in
            let surfaces = spelling.split(separator: "/")
            let phrases = parts.count > 1 && surfaces.count == parts.count
                ? try zip(parts, surfaces).map { try CandidateKey(reading: String($0), surface: String($1)) } : []
            return Candidate(key: try CandidateKey(reading: reading, surface: surfaces.joined()),
                             span: TextSpan(count: reading.count), engineRank: rank, phrases: phrases)
        }
    }
}

/// Carries out a scenario on the session that the app uses, through the same
/// boundaries as the app: keys in, marked text, commits and the candidate window out.
@MainActor public final class ScenarioRunner {
    public let scenario: Scenario
    private let session: InputSession
    private var client: ScenarioClient
    private let presenter = ScenarioPresenter(), store = ScenarioStore()
    private let mock: ScenarioEngine?
    private let engine: any ConversionEngine
    private var committed: [String] = []
    private let box: PrivacyBox
    private var privacy: PrivateInput { get { box.value } set { box.value = newValue } }
    private var lastHandled: Bool?
    private var failures: [ScenarioFailure] = []
    private let dropping: (InputKey) -> Bool

    /// `engine` is used for scenarios of the real engine; the others answer from their words.
    /// `dropping` loses the keys it picks before the session sees them, as a broken
    /// input method would: to see that the scenarios notice.
    public init(_ scenario: Scenario, engine real: (any ConversionEngine)? = nil, dropping: @escaping (InputKey) -> Bool = { _ in false }) throws {
        self.scenario = scenario; self.dropping = dropping
        let settings = scenario.settings
        if scenario.engine == .real {
            guard let real else { throw ScenarioError.invalid("\(scenario.id) needs the real engine") }
            mock = nil; engine = real
        } else {
            let mock = ScenarioEngine(words: scenario.words, readings: scenario.readings)
            self.mock = mock; engine = mock
        }
        let box = PrivacyBox(PrivateInput(enabled: settings.privateInput)); self.box = box
        let live: LiveConversionMode = settings.live == "always" ? .always : settings.live == "learned" ? .learned : .off
        let library = SnippetLibrary(keeping: settings.snippets.map { Snippet(name: $0.name, command: $0.command ?? "", text: $0.text) })
        let selection = settings.selection.map { NSRange(location: $0[0], length: $0.count > 1 ? $0[1] : 0) }
        client = ScenarioClient(application: settings.application, text: settings.text, selection: selection, log: { _ in })
        let suggestions = settings.suggestions
        session = InputSession(composer: RomanComposer(), engine: engine, store: store, presenter: presenter,
                               automaticSuggestionsEnabled: { suggestions }, liveConversion: { live }, liveDelay: .milliseconds(1),
                               snippets: { library }, privacy: { [box] in box.value })
        client = newClient(application: settings.application, text: settings.text, selection: selection)
        client.secureInput = settings.secure
        session.activate(client)
    }

    private func newClient(application: String, text: String = "", selection: NSRange? = nil) -> ScenarioClient {
        ScenarioClient(application: application, text: text, selection: selection, log: { [unowned self] in committed.append($0) })
    }

    /// Every difference from what the scenario expects; none when it passed.
    public func run() async -> [ScenarioFailure] {
        for (index, step) in scenario.steps.enumerated() {
            currentStep = index + 1
            await perform(step, number: index + 1)
            if let expect = step.expect { await check(expect, step: index + 1) }
            // A scenario that cannot go on gives no more differences that mean anything.
            if failures.contains(where: { $0.kind == .scenario || $0.kind == .timing }) { break }
        }
        if let mock, await mock.heldCount > 0 {
            fail(scenario.steps.count, .scenario, "held", "every held answer released", "\(await mock.heldCount) held")
            await mock.hold(false)
        }
        await settle()
        if !stuck { session.deactivate() }
        return failures
    }

    private var stuck = false
    private var currentStep = 0
    /// Waits for the work that the keys started, but not for ever: a session that
    /// never settles is a difference too. While the engine holds answers, the work
    /// is done when what is left of it waits for a held answer.
    private func settle() async {
        guard !stuck else { return }
        let session = session, mock = mock
        let settled = await withCheckedContinuation { (done: CheckedContinuation<Bool, Never>) in
            let once = Once(done)
            Task { @MainActor in await session.waitForIdle(); once.resume(true) }
            Task { @MainActor in
                let deadline = ContinuousClock.now.advanced(by: .seconds(5))
                var quiet = 0, last = -1
                while ContinuousClock.now < deadline {
                    try? await Task.sleep(for: .milliseconds(1))
                    guard let mock else { continue }
                    let calls = await mock.calls.count, held = await mock.heldCount
                    quiet = held > 0 && calls == last ? quiet + 1 : 0; last = calls
                    if quiet >= 20 { return once.resume(true) }
                }
                once.resume(false)
            }
        }
        if !settled { stuck = true; fail(currentStep, .timing, "idle", "the work of the keys done", "still going after 5 s") }
    }

    private func press(_ key: InputKey) {
        if dropping(key) { lastHandled = false; return }
        lastHandled = session.handle(key, client: client)
    }

    private func perform(_ step: ScenarioStep, number: Int) async {
        if let text = step.type {
            // Typed characters follow each other faster than anything is answered.
            for character in text { press(ScenarioKeys.typed(character)) }
        } else if let keys = step.keys {
            // Named keys come at the pace of someone who looks at what they do.
            for name in keys.split(separator: " ") { if let key = ScenarioKeys.key(String(name)) { press(key); await settle() } }
        } else if let target = step.choose {
            await settle()
            guard let index = presenter.candidates.firstIndex(where: { $0.key.surface == target }) else {
                return fail(number, .candidates, "choose", target, list(presenter.candidates.prefix(10).map(\.key.surface)))
            }
            if !presenter.visible { press(ScenarioKeys.key("space")!); await settle() }
            var moves = 0
            while presenter.selected != index, moves < presenter.candidates.count {
                press(ScenarioKeys.key(presenter.selected < index ? "down" : "up")!); await settle(); moves += 1
            }
            if presenter.selected != index { fail(number, .candidates, "choose", target, "selection stayed at \(presenter.selected)") }
        } else if let application = step.app {
            session.deactivate()
            client = newClient(application: application)
            session.activate(client)
        } else if let secure = step.secure {
            client.secureInput = secure; session.protectionChanged()
        } else if let enabled = step.privateInput {
            privacy.enabled = enabled; session.protectionChanged()
        } else if let hold = step.hold {
            guard let mock else { return fail(number, .scenario, "hold", "the mock engine", "the real engine") }
            await mock.hold(hold)
        } else if let reading = step.awaitCalls {
            guard let mock else { return fail(number, .scenario, "asked", "the mock engine", "the real engine") }
            let deadline = ContinuousClock.now.advanced(by: .seconds(5))
            while await !mock.asked(reading), ContinuousClock.now < deadline { try? await Task.sleep(for: .milliseconds(1)) }
            if await !mock.asked(reading) { fail(number, .timing, "asked", reading, list(await mock.calls)) }
        } else if let reading = step.release {
            guard let mock else { return fail(number, .scenario, "release", "the mock engine", "the real engine") }
            if await !mock.release(reading) { return fail(number, .scenario, "release", "\(reading) asked for", list(await mock.calls)) }
        }
        await settle()
    }

    private func fail(_ step: Int, _ kind: FailureKind, _ field: String, _ expected: String, _ actual: String) {
        failures.append(ScenarioFailure(step: step, kind: kind, field: field, expected: expected, actual: actual))
    }
    private func list(_ values: some Sequence<String>) -> String { "[" + values.map { "\"\($0)\"" }.joined(separator: ", ") + "]" }
    private func compare<T: Equatable & CustomStringConvertible>(_ step: Int, _ kind: FailureKind, _ field: String, _ expected: T?, _ actual: T) {
        if let expected, expected != actual { fail(step, kind, field, "\(expected)", "\(actual)") }
    }
    private func compare(_ step: Int, _ kind: FailureKind, _ field: String, _ expected: [String]?, _ actual: [String]) {
        if let expected, expected != actual { fail(step, kind, field, list(expected), list(actual)) }
    }

    private func check(_ expect: ScenarioExpectation, step: Int) async {
        let surfaces = presenter.visible ? presenter.candidates.map(\.key.surface) : []
        compare(step, .composition, "marked", expect.marked, client.markedText)
        compare(step, .composition, "phrases", expect.phrases, client.phrases)
        compare(step, .candidates, "panel", expect.panel, presenter.visible)
        if let expected = expect.candidates, Array(surfaces.prefix(expected.count)) != expected {
            fail(step, .candidates, "candidates", list(expected), list(surfaces.prefix(max(expected.count, 1) + 2)))
        }
        for word in expect.includes ?? [] where !surfaces.contains(word) { fail(step, .candidates, "includes", word, list(surfaces.prefix(10))) }
        for word in expect.excludes ?? [] where surfaces.contains(word) { fail(step, .candidates, "excludes", word, list(surfaces.prefix(10))) }
        compare(step, .candidates, "selected", expect.selected, presenter.selected)
        compare(step, .commit, "committed", expect.committed, committed)
        compare(step, .commit, "text", expect.text, client.plain)
        if let expected = expect.calls {
            // A reading asked for again at once, for more candidates, counts once.
            let calls = (await mock?.calls ?? []).reduce(into: [String]()) { if $0.last != $1 { $0.append($1) } }
            compare(step, .engine, "calls", expected, calls)
        }
        if let expected = expect.learned { compare(step, .learning, "learned", expected, await store.confirmations) }
        compare(step, .mode, "mode", expect.mode, session.inputModeIndicator.rawValue)
        compare(step, .mode, "direct", expect.direct, session.isDirectInputMode)
        compare(step, .mode, "latin", expect.latin, session.isTemporaryLatinInput)
        compare(step, .mode, "private", expect.privateInput, session.isPrivateInput)
        if let expected = expect.handled { compare(step, .key, "handled", expected, lastHandled ?? false) }
    }
}

@MainActor private final class PrivacyBox {
    var value: PrivateInput
    init(_ value: PrivateInput) { self.value = value }
}

@MainActor private final class Once {
    private var continuation: CheckedContinuation<Bool, Never>?
    init(_ continuation: CheckedContinuation<Bool, Never>) { self.continuation = continuation }
    func resume(_ value: Bool) { continuation?.resume(returning: value); continuation = nil }
}
