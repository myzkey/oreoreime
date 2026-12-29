import CoreGraphics
import Foundation
import Domain
import Application

public typealias KeyModifiers = ShortcutModifiers

public enum InputModeIndicator: String, Sendable { case hiragana, alphabetic }

public struct InputKey: Sendable {
    public let code: UInt16
    public let text: String?
    public let modifiers: KeyModifiers
    public let isKeyDown: Bool
    public init(_ code: UInt16, text: String? = nil, modifiers: KeyModifiers = [], isKeyDown: Bool = true) {
        self.code = code; self.text = text; self.modifiers = modifiers; self.isKeyDown = isKeyDown
    }
}

@MainActor public protocol SessionClient: AnyObject {
    var applicationIdentifier: String? { get }
    var secureInput: Bool { get }
    var caret: CGRect? { get }
    func setMarkedText(_ text: String, cursorUTF16: Int)
    func insertText(_ text: String)
}

@MainActor public protocol CandidatePresenting: AnyObject {
    var onChoose: ((Int) -> Void)? { get set }
    var onPage: ((Int) -> Void)? { get set }
    var onRule: ((Candidate.ID, RuleKind) -> Void)? { get set }
    var onUndo: (() -> Void)? { get set }
    func setSuggestionMode(_ suggesting: Bool)
    func setUndoAvailable(_ available: Bool)
    func show(candidates: [Candidate], selected: Int, reading: String, caret: CGRect?, message: String?)
    func hide()
    /// Hide because the selected candidate was confirmed.
    func finish()
    func selectionMatches(_ index: Int) -> Bool
    func selectLineIndex(_ line: Int) -> Int?
    func scrollPage(_ delta: Int)
    func toggleLayout()
    func setShortcuts(_ value: CandidateShortcuts)
}

public extension CandidatePresenting {
    func setSuggestionMode(_ suggesting: Bool) {}
    func scrollPage(_ delta: Int) {}
    func toggleLayout() {}
    func finish() { hide() }
    func setShortcuts(_ value: CandidateShortcuts) {}
}

/// The production IMK controller delegates all editing, selection and async work
/// to this session. Test clients/presenters exercise exactly this implementation.
@MainActor public final class InputSession {
    enum Mode { case hiragana, katakana, halfKatakana, fullLatin, halfLatin, direct }
    private var composer: SessionComposition
    private let gate = RevisionGate()
    private let engine: any ConversionEngine
    private let store: (any SessionPolicyStore)?
    private let panel: any CandidatePresenting
    private var pending: (reading: String, revision: UInt64, live: Bool)?
    private let automaticSuggestionsEnabled: @MainActor () -> Bool
    private var suggestionsSuppressed = false
    private let liveConversion: @MainActor () -> LiveConversionMode
    private let liveDelay: Duration
    private let shortcutSettings: @MainActor () -> CandidateShortcuts
    private var liveTask: Task<Void, Never>?
    private var liveCandidate: Candidate?
    private var liveSuppressed = false
    /// A learned word the user turned back into kana with Escape.
    private var declined: CandidateKey?
    private var currentClient: (any SessionClient)?
    private var confirmationToken: UUID?
    private var continuationInput: [InputKey]?
    private var conversionTask: Task<Void, Never>?
    private var ruleChangePending = false
    private var ruleUndoRevision: UInt64?
    public var onActivityChanged: (() -> Void)?
    public var hasPendingWork: Bool { !composer.text.isEmpty || liveTask != nil || conversionTask != nil || !actions.isEmpty || confirmationPending }
    private var actions: [UUID: Task<Void, Never>] = [:]
    private(set) var candidates: [Candidate] = []
    private(set) var selected = 0
    private enum Activity { case inactive, editing, suggesting, selecting }
    private var activity: Activity = .inactive
    var suggesting: Bool { activity == .suggesting }
    public var isSelectingCandidates: Bool { selecting }
    var selecting: Bool { activity == .selecting }
    var active: Bool { activity != .inactive }
    public var isActive: Bool { active }
    public var isDirectInputMode: Bool { mode == .direct }
    public var isTemporaryLatinInput: Bool { composer.isLatin }
    public var inputBehaviorMode: InputBehaviorMode { mode == .direct ? .direct : .hiragana }
    public var inputModeIndicator: InputModeIndicator {
        mode == .direct || composer.isLatin ? .alphabetic : .hiragana
    }
    var busy: Bool { conversionTask != nil }
    private(set) var mode: Mode = .hiragana
    private(set) var message: String?
    var reading: String { composer.text }
    public var cursorUTF16: Int { composer.cursorUTF16 }
    var confirmationPending: Bool { confirmationToken != nil }

    public init(composer: any CompositionEditing, engine: any ConversionEngine, store: (any SessionPolicyStore)?, presenter: any CandidatePresenting, automaticSuggestionsEnabled: @escaping @MainActor () -> Bool = { true }, liveConversion: @escaping @MainActor () -> LiveConversionMode = { .off }, liveDelay: Duration = .milliseconds(100), shortcutSettings: @escaping @MainActor () -> CandidateShortcuts = { .defaults }) {
        self.composer = SessionComposition(kana: composer); self.engine = engine; self.store = store; self.panel = presenter
        self.automaticSuggestionsEnabled = automaticSuggestionsEnabled
        self.liveConversion = liveConversion; self.liveDelay = liveDelay
        self.shortcutSettings = shortcutSettings
        panel.onChoose = { [weak self] index in self?.choose(index) }
        panel.onPage = { [weak self] delta in self?.page(delta) }
        panel.onRule = { [weak self] id, kind in
            guard let self, active, (selecting || suggesting), let index = candidates.firstIndex(where: { $0.id == id }), panel.selectionMatches(index) else { return }
            promoteSuggestions(); selected = index; changeRule(kind)
        }
        panel.onUndo = { [weak self] in
            guard let self, active, (selecting || suggesting), !ruleChangePending, let revision = ruleUndoRevision else { return }
            undoRule(expectedRevision: revision)
        }
    }
    public func activate(_ client: (any SessionClient)?) {
        defer { onActivityChanged?() }
        // Activation is an explicit session boundary. Remote proxy replacement
        // during handle() is not: IMK may create a fresh proxy for each event.
        if active, let previous = currentClient, !composer.text.isEmpty { commitLiteral(previous) }
        reset(); currentClient = client; activity = .editing
    }
    public func deactivate() {
        defer { onActivityChanged?() }
        if let client = currentClient, !composer.text.isEmpty { commitLiteral(client) }
        reset(); activity = .inactive; currentClient = nil
    }
    public func commitComposition() {
        defer { onActivityChanged?() }
        if let client = currentClient, !composer.text.isEmpty { commitLiteral(client) }
    }
    public func selectInputMode(_ value: InputBehaviorMode, client: (any SessionClient)? = nil) {
        defer { onActivityChanged?() }
        if let client { currentClient = client }
        if let client = currentClient, !composer.text.isEmpty { commitLiteral(client) }
        else { reset() }
        mode = value == .direct ? .direct : .hiragana
    }
    public func hidePalettes() {
        if suggesting { suggestionsSuppressed = true; activity = .editing }
        panel.hide()
    }
    public func handle(_ event: InputKey?, client: (any SessionClient)?) -> Bool {
        defer { onActivityChanged?() }
        guard let event, event.isKeyDown, let client else { return false }
        currentClient = client; if !active { activity = .editing }
        let shortcuts = shortcutSettings()
        panel.setShortcuts(shortcuts)
        var modifiers = event.modifiers
        var key = event.code
        if modifiers == .control {
            switch key {
            case 45: key = 125
            case 35: key = 126
            case 4: key = 51
            case 38: key = 97
            case 40: key = 98
            default: break
            }
            if key != event.code { modifiers = [] }
        }
        if continuationInput != nil {
            if key == 53 || !modifiers.intersection([.command, .option]).isEmpty {
                continuationInput = nil; confirmationToken = nil
            } else {
                continuationInput?.append(event); return true
            }
        }
        if (selecting || suggesting), event.code == shortcuts.undo.code, event.modifiers == shortcuts.undo.modifiers {
            guard !ruleChangePending else { return true }
            if let revision = ruleUndoRevision {
                undoRule(expectedRevision: revision)
            } else {
                message = "取り消せる変更がありません"; render()
            }
            return true
        }
        if (selecting || suggesting), event.code == shortcuts.block.code, event.modifiers == shortcuts.block.modifiers {
            if suggesting { message = "↓で候補を選び、\(shortcuts.block.display)で除外できます"; render() }
            else if candidates.isEmpty { message = "除外する候補がありません"; render() }
            else { changeRule(.block) }
            return true
        }
        if selecting, modifiers == [.control, .option] {
            switch key {
            case 126: changeRule(.boost); return true
            case 125: changeRule(.demote); return true
            case 35: changeRule(.pin); return true
            default: break
            }
        }
        if selecting {
            if modifiers == .control, key == 9 || key == 15 {
                panel.scrollPage(key == 9 ? 1 : -1); return true
            }
            if modifiers == .shift, key == 125 || key == 126 {
                panel.scrollPage(key == 125 ? 1 : -1); return true
            }
            if modifiers.isEmpty, key == 121 || key == 116 {
                panel.scrollPage(key == 121 ? 1 : -1); return true
            }
        }
        if !modifiers.intersection([.command, .control, .option]).isEmpty { return false }
        if key == 102 { commitComposition(); mode = .direct; return true }
        if key == 104 { commitComposition(); mode = .hiragana; return true }
        if let shape = Self.shapes[key] {
            guard !composer.text.isEmpty else { return false }
            mode = shape
            // These spellings differ in length from the kana being edited.
            if resized { composer.move(composer.text.count) }
            leaveSelection(); liveSuppressed = true; suggestionsSuppressed = true; updateMarked(client); return !composer.text.isEmpty
        }
        guard mode != .direct else { return false }
        switch key {
        case 36, 76:
            guard !composer.text.isEmpty else { return false }
            if selecting, candidates.indices.contains(selected) { confirmCandidate(client) }
            else if liveText != nil { confirmLive(client) }
            else { commitDeclining(client) }
            return true
        case 53:
            guard !composer.text.isEmpty else { return false }
            if composer.isLatin { reset(); client.setMarkedText("", cursorUTF16: 0); return true }
            if selecting || suggesting || (liveConversion() == .always && !liveSuppressed && (liveCandidate != nil || liveTask != nil || busy)) || (liveConversion() == .learned && liveText != nil) {
                let shown = liveConversion() == .learned && !selecting && liveText != nil ? liveCandidate?.key : nil
                leaveSelection(); declined = shown; liveSuppressed = true; suggestionsSuppressed = true; updateMarked(client) }
            else { reset(); client.setMarkedText("", cursorUTF16: 0) }
            return true
        case 49, 48:
            guard !composer.text.isEmpty else { return false }
            if composer.isLatin {
                if key == 48 { commitLiteral(client); return false }
                composer.insert(" "); updateMarked(client); return true
            }
            if suggesting { promoteSuggestions(); if candidates.isEmpty { requestConversion() }; render() }
            else if selecting {
                if key == 48 { panel.toggleLayout() }
                else { moveSelection(modifiers.contains(.shift) ? -1 : 1) }
            }
            else { leaveSelection(); activity = .selecting; requestConversion(); render() }
            return true
        case 125, 126:
            if suggesting { promoteSuggestions(); if candidates.isEmpty { requestConversion() }; render(); return true }
            guard selecting else { return false }
            moveSelection(key == 125 ? 1 : -1); return true
        case 123, 124:
            guard !composer.text.isEmpty else { return false }
            if resized { mode = .hiragana }
            leaveSelection(); composer.move(key == 123 ? -1 : 1); updateMarked(client); scheduleLive(); return true
        case 51:
            guard !composer.text.isEmpty else { return false }
            if selecting {
                confirmCandidate(client, deletingLastCharacter: true); return true
            }
            leaveSelection(keepPanel: automaticSuggestionsEnabled()); composer.deleteBackward(); suggestionsSuppressed = false; if composer.text.isEmpty { liveSuppressed = false }; updateMarked(client); scheduleLive(); return true
        default: break
        }
        guard let text = event.text, !text.isEmpty,
              text.unicodeScalars.allSatisfy({ !CharacterSet.controlCharacters.contains($0) && !(0xF700...0xF8FF).contains($0.value) }) else { return false }
        if modifiers.contains(.shift), text.utf8.allSatisfy({ (65...90).contains($0) || (97...122).contains($0) }) {
            if !composer.isLatin {
                if !composer.text.isEmpty { commitLiteral(client) }
                composer.beginLatin()
            }
            composer.insert(text); updateMarked(client); return true
        }
        if selecting, let number = Int(text), (1...8).contains(number), !candidates.isEmpty {
            if let index = panel.selectLineIndex(number - 1), candidates.indices.contains(index) {
                selected = index; render()
                // Keys typed before the asynchronous confirmation finishes
                // belong to the next composition.
                continuationInput = []
                confirmCandidate(client)
                if confirmationToken == nil { continuationInput = nil }
            }
            return true
        }
        if selecting, !candidates.isEmpty, !ruleChangePending, confirmationToken == nil {
            continuationInput = [event]
            confirmCandidate(client)
            if confirmationToken != nil { return true }
            continuationInput = nil
        }
        leaveSelection(keepPreview: liveConversion() == .always, keepPanel: automaticSuggestionsEnabled()); composer.insert(text); suggestionsSuppressed = false; updateMarked(client); scheduleLive(); return true
    }
    private static let shapes: [UInt16: Mode] = [97: .hiragana, 98: .katakana, 100: .halfKatakana, 101: .fullLatin, 109: .halfLatin]
    private var resized: Bool { [.halfKatakana, .fullLatin, .halfLatin].contains(mode) }
    private var literal: String { shaped(composer.text) }
    private func shaped(_ kana: String) -> String {
        func katakana() -> String { kana.applyingTransform(.hiraganaToKatakana, reverse: false) ?? kana }
        switch mode {
        case .hiragana, .direct: return kana
        case .katakana: return katakana()
        case .halfKatakana: return katakana().applyingTransform(.fullwidthToHalfwidth, reverse: false) ?? kana
        case .fullLatin: return composer.typedText.applyingTransform(.fullwidthToHalfwidth, reverse: true) ?? composer.typedText
        case .halfLatin: return composer.typedText
        }
    }
    private var canSuggest: Bool {
        automaticSuggestionsEnabled() && !suggestionsSuppressed && !composer.isLatin && mode == .hiragana && currentClient?.secureInput == false
            && composer.cursorUTF16 == composer.text.utf16.count && !composer.text.isEmpty
    }
    private var canPreview: Bool {
        liveConversion() != .off && !liveSuppressed && !composer.isLatin && mode == .hiragana && currentClient?.secureInput == false
            && composer.cursorUTF16 == composer.text.utf16.count
    }
    private var liveText: String? {
        guard canPreview, let candidate = liveCandidate, composer.committedText.hasPrefix(candidate.key.reading) else { return nil }
        return candidate.key.surface + String(composer.committedText.dropFirst(candidate.key.reading.count))
    }
    public var markedText: String {
        if currentClient?.secureInput == false, selecting, candidates.indices.contains(selected) { return candidates[selected].key.surface }
        return liveText ?? literal
    }
    public var markedCursorUTF16: Int { markedText == literal && !resized ? composer.cursorUTF16 : markedText.utf16.count }
    private func updateMarked(_ client: any SessionClient) { client.setMarkedText(markedText, cursorUTF16: markedCursorUTF16) }
    private func scheduleLive() {
        if canSuggest { activity = .suggesting; render() }
        else if !selecting { panel.hide() }
        guard canPreview || canSuggest, !composer.text.isEmpty else { return }
        // Incomplete roman syllables stay editable; convert only the settled prefix.
        let prefix = composer.text.hasSuffix("n") ? composer.committedText : String(composer.text.reversed().drop(while: { $0.isASCII && $0.isLetter }).reversed())
        guard !prefix.isEmpty, prefix.count <= 256, !prefix.allSatisfy(\.isASCII),
            canPreview && liveConversion() == .always || prefix == composer.committedText else { return }
        let revision = gate.revision
        liveTask = Task { @MainActor [weak self] in
            guard let self else { return }
            do { try await Task.sleep(for: self.liveDelay) } catch { return }
            guard self.gate.accepts(revision) else { return }
            self.liveTask = nil
            if self.suggesting, !self.canSuggest { self.panel.hide() }
            guard self.canPreview || self.canSuggest, !self.selecting else { return }
            self.requestConversion(live: true, reading: prefix)
            self.onActivityChanged?()
        }
    }
    /// The text stays kana while typing goes on; a settled word replaces it only
    /// once the user has stopped.
    private func previewAfterPause(_ candidate: Candidate, revision: UInt64) {
        liveTask = Task { @MainActor [weak self] in
            guard let self else { return }
            do { try await Task.sleep(for: self.liveDelay * 3) } catch { return }
            guard self.current(revision, live: true) else { return }
            self.liveTask = nil
            if self.canPreview, self.composer.committedText == candidate.key.reading, let client = self.currentClient {
                self.liveCandidate = candidate; self.updateMarked(client)
            }
            self.onActivityChanged?()
        }
    }
    /// Confirming the kana after declining a learned word is a choice as well: the
    /// reading then has two spellings and is no longer converted by itself.
    private func commitDeclining(_ client: any SessionClient) {
        let reading = composer.committedText
        let refused = declined?.reading == reading && mode == .hiragana
        let app = client.applicationIdentifier, secure = client.secureInput
        commitLiteral(client)
        guard refused, let store, let kana = try? CandidateKey(reading: reading, surface: reading) else { return }
        perform { _ in try? await store.recordConfirmation(kana, application: app, secure: secure) }
    }
    private func leaveSelection(keepPreview: Bool = false, keepPanel: Bool = false) {
        liveTask?.cancel(); liveTask = nil
        if !keepPreview { liveCandidate = nil }
        declined = nil
        gate.invalidate(); pending = nil; confirmationToken = nil; continuationInput = nil
        if active { activity = .editing }; candidates = []; selected = 0; message = nil; if !keepPanel { panel.hide() }
    }
    private func reset() {
        leaveSelection(); liveSuppressed = false; suggestionsSuppressed = false; composer.clear()
        if mode != .direct { mode = .hiragana }
    }
    private func commitLiteral(_ client: any SessionClient) {
        let text = selecting && candidates.indices.contains(selected) && client.secureInput == false ? candidates[selected].key.surface : liveText ?? shaped(composer.committedText)
        reset()
        if !text.isEmpty { client.insertText(text) }
    }
    private func moveSelection(_ delta: Int) {
        guard !candidates.isEmpty else { return }
        selected = (selected + delta + candidates.count) % candidates.count; render()
    }
    private func promoteSuggestions() {
        guard suggesting else { return }
        liveTask?.cancel(); liveTask = nil; pending = nil; gate.invalidate()
        activity = .selecting; panel.setSuggestionMode(false)
    }
    private func choose(_ index: Int) {
        guard active, (selecting || suggesting), currentClient != nil else { return }
        promoteSuggestions()
        if candidates.indices.contains(index) { selected = index; render() }
        else if candidates.isEmpty, index == 0 { render() }
    }
    private func page(_ delta: Int) {
        guard active, (selecting || suggesting), !candidates.isEmpty else { return }
        if suggesting { promoteSuggestions(); render() }
        panel.scrollPage(delta)
    }
    private func current(_ revision: UInt64, live: Bool = false) -> Bool { active && (live ? (canPreview || canSuggest) && !selecting : selecting) && gate.accepts(revision) }
    private func requestConversion(live: Bool = false, reading: String? = nil) {
        pending = (reading ?? composer.committedText, gate.invalidate(), live); pump()
    }
    private func pump() {
        guard !busy, let request = pending else { return }
        pending = nil
        conversionTask = Task { [weak self] in
            guard let self else { return }
            defer { conversionTask = nil; if suggesting && !canSuggest { panel.hide() }; pump(); onActivityChanged?() }
            guard let store else {
                if current(request.revision, live: request.live), !request.live { candidates = []; message = "ルールを読み込めません。Enterで読みを確定"; render() }
                return
            }
            do {
                // Without suggestions there is nothing to show for other readings.
                if request.live, !canSuggest, liveConversion() == .learned,
                   try await store.snapshot().settledChoice(for: request.reading) == nil { return }
                let result = try await ConversionService(engine: engine, store: store).convert(request.reading)
                guard current(request.revision, live: request.live) else { return }
                let policy = try await store.snapshot()
                // snapshot() suspends too: focus/edit may change during this await.
                guard current(request.revision, live: request.live) else { return }
                guard policy.revision == result.policyRevision else { requestConversion(live: request.live, reading: request.reading); return }
                if request.live {
                    if liveConversion() == .always {
                        liveCandidate = canPreview ? result.candidates.first : nil
                        if let client = currentClient { updateMarked(client) }
                    } else if let first = result.candidates.first, policy.settledChoice(for: request.reading) == first.key {
                        previewAfterPause(first, revision: request.revision)
                    }
                    if canSuggest, request.reading == composer.committedText {
                        candidates = result.candidates; selected = 0; activity = .suggesting; render()
                    }
                    return
                }
                let previous = candidates.indices.contains(selected) ? candidates[selected].id : nil
                candidates = result.candidates
                selected = previous.flatMap { id in candidates.firstIndex { $0.id == id } } ?? 0
                render()
            } catch {
                guard current(request.revision, live: request.live) else { return }
                if request.live { liveCandidate = nil; if let client = currentClient { updateMarked(client) }; return }
                candidates = []; message = "変換できません。Enterで読みを確定"; render()
            }
        }
    }
    private func render() {
        guard (selecting || suggesting), active else { panel.hide(); return }
        if suggesting, !canSuggest { panel.hide(); return }
        panel.setSuggestionMode(suggesting)
        panel.setShortcuts(shortcutSettings())
        if selecting, let client = currentClient { updateMarked(client) }
        panel.setUndoAvailable(ruleUndoRevision != nil && !ruleChangePending)
        panel.show(candidates: candidates, selected: selected, reading: literal, caret: currentClient?.caret, message: message)
    }
    private func perform(_ operation: @escaping @MainActor (InputSession) async -> Void) {
        let id = UUID()
        actions[id] = Task { [weak self] in
            guard let self else { return }
            defer { actions[id] = nil; onActivityChanged?() }
            await operation(self)
        }
        onActivityChanged?()
    }
    private func confirmLive(_ client: any SessionClient) {
        guard let candidate = liveCandidate, let text = liveText, let store, confirmationToken == nil else { return }
        let revision = gate.invalidate(), token = UUID(), source = composer.committedText
        let app = client.applicationIdentifier, secure = client.secureInput
        liveTask?.cancel(); liveTask = nil; pending = nil
        confirmationToken = token
        perform { session in
            defer { if session.confirmationToken == token { session.confirmationToken = nil } }
            do {
                let policy = try await store.snapshot()
                guard session.active, !session.selecting, session.gate.accepts(revision),
                    session.confirmationToken == token, session.liveText == text else { return }
                if policy.isBlocked(candidate.key) {
                    session.leaveSelection(); session.updateMarked(client); session.scheduleLive(); return
                }
                session.reset(); client.insertText(text)
                if source == candidate.key.reading { try? await store.recordConfirmation(candidate.key, application: app, secure: secure) }
            } catch {
                guard session.gate.accepts(revision) else { return }
                session.leaveSelection(); session.updateMarked(client)
            }
        }
    }
    private func confirmCandidate(_ client: any SessionClient, deletingLastCharacter: Bool = false) {
        guard !ruleChangePending else { return }
        guard candidates.indices.contains(selected), let store else { commitLiteral(client); return }
        guard confirmationToken == nil else { return }
        guard panel.selectionMatches(selected) else { render(); return }
        let candidate = candidates[selected], revision = gate.revision, token = UUID()
        let app = client.applicationIdentifier, secure = client.secureInput
        confirmationToken = token
        perform { session in
            // An abandoned confirmation must not keep queueing later keys.
            defer { if session.confirmationToken == token { session.confirmationToken = nil; session.continuationInput = nil } }
            do {
                let snapshot = try await store.snapshot()
                guard session.current(revision), session.confirmationToken == token else { return }
                guard session.candidates.indices.contains(session.selected), session.candidates[session.selected].id == candidate.id,
                      session.panel.selectionMatches(session.selected) else { return }
                if snapshot.isBlocked(candidate.key) {
                    if let queued = session.continuationInput, !queued.isEmpty {
                        session.leaveSelection(); session.updateMarked(client)
                        for event in queued { _ = session.handle(event, client: client) }
                    } else { session.requestConversion() }
                    return
                }
                let queued = session.continuationInput ?? []
                let passedOver = session.passedOver()
                if !deletingLastCharacter { session.panel.finish() }
                session.reset(); client.insertText(deletingLastCharacter ? String(candidate.key.surface.dropLast()) : candidate.key.surface)
                for event in queued { _ = session.handle(event, client: client) }
                // insertText has no acknowledgement in IMK; this is its API boundary.
                if !deletingLastCharacter { try? await store.recordConfirmation(candidate.key, passedOver: passedOver, application: app, secure: secure) }
            } catch {
                guard session.current(revision) else { return }
                if let queued = session.continuationInput, !queued.isEmpty {
                    session.leaveSelection(); session.updateMarked(client)
                    for event in queued { _ = session.handle(event, client: client) }
                }
                session.message = "ルールを読み込めません。Enterで読みを確定"; session.render()
            }
        }
    }
    /// Only what was offered above the choice counts as passed over: words below
    /// it may never have been seen. An emoji is an extra, not a correction.
    private func passedOver() -> [CandidateKey] {
        guard candidates.indices.contains(selected), !candidates[selected].key.surface.isEmoji else { return [] }
        return candidates.prefix(min(selected, 8)).map(\.key).filter { !$0.surface.isEmoji }
    }
    private func changeRule(_ kind: RuleKind) {
        guard active, selecting, !ruleChangePending, candidates.indices.contains(selected), panel.selectionMatches(selected), let store else { return }
        let key = candidates[selected].key, revision = gate.revision
        ruleChangePending = true; confirmationToken = nil
        perform { session in
            defer { session.ruleChangePending = false; session.render() }
            do {
                try await store.setRule(CandidateRule(key: key, kind: kind, weight: (kind == .boost || kind == .demote) ? 1 : 0))
                guard session.current(revision) else { return }
                let snapshot = try await store.snapshot()
                guard session.current(revision) else { return }
                session.ruleUndoRevision = snapshot.revision
                session.candidates = RankingPolicy.rank(session.candidates, snapshot: snapshot); session.selected = 0
                session.message = kind == .block ? nil : "「\(key.surface)」のルールを保存しました"
                session.render(); session.requestConversion()
            } catch {
                guard session.current(revision) else { return }
                session.message = "保存できませんでした。変更は反映されません"; session.render()
            }
        }
    }
    private func undoRule(expectedRevision: UInt64? = nil) {
        guard let store else { return }
        let revision = gate.revision
        let wasSuggesting = suggesting
        perform { session in
            do {
                if let expectedRevision { try await store.undoRule(expectedRevision: expectedRevision) }
                else { try await store.undoRule() }
                guard session.current(revision, live: wasSuggesting) else { return }
                session.ruleUndoRevision = nil
                session.message = nil; session.requestConversion(live: wasSuggesting)
            } catch {
                guard session.current(revision, live: wasSuggesting) else { return }
                session.ruleUndoRevision = nil
                session.message = "取り消せる変更がありません"; session.render()
            }
        }
    }
    // Used by deterministic tests to drain actual production tasks, not a timer.
    func waitForIdle() async {
        while liveTask != nil || conversionTask != nil || !actions.isEmpty {
            let live = liveTask
            await live?.value
            let conversion = conversionTask, running = Array(actions.values)
            await conversion?.value
            for action in running { await action.value }
        }
    }
}
