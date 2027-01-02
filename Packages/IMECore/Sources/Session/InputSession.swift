import Foundation
import Domain
import Application

public typealias KeyModifiers = ShortcutModifiers

public enum InputModeIndicator: String, Sendable { case hiragana, alphabetic }

/// A key of a physical keyboard. The codes are those of macOS, which the shortcut
/// settings store too; a host on another system translates its own to them, or
/// uses `SessionCommand` and never deals with codes.
public struct InputKey: Sendable {
    public let code: UInt16
    public let text: String?
    public let modifiers: KeyModifiers
    public let isKeyDown: Bool
    public init(_ code: UInt16, text: String? = nil, modifiers: KeyModifiers = [], isKeyDown: Bool = true) {
        self.code = code; self.text = text; self.modifiers = modifiers; self.isKeyDown = isKeyDown
    }
}

/// What the user wants, without saying which key or touch it came from.
public enum SessionCommand: Sendable {
    case type(String), deleteBackward, moveLeft, moveRight
    case action(InputAction)
}

/// The place that text goes to. Everything optional is what a system may not
/// tell; the session then leaves out what needs it and never guesses.
/// What may be read out of a client's document: the text confirmed last, to see
/// that it is still there, and a selection that the user wants converted again.
public enum ClientText {
    public static let maximumUTF16 = 1_000
    public static func allows(_ range: NSRange) -> Bool { range.location >= 0 && (1...maximumUTF16).contains(range.length) }
}
@MainActor public protocol SessionClient: AnyObject {
    /// Nothing is learned from an application that is not known.
    var applicationIdentifier: String? { get }
    /// In a protected field nothing is shown unasked, nothing is learned, and
    /// nothing personal is offered. It is asked again whenever something is about
    /// to be shown, confirmed or kept, so it has to be the state at that moment. A
    /// system that cannot tell for this field has to answer true.
    var secureInput: Bool { get }
    /// In the coordinates of the presenter, which finds a place itself without it.
    var caret: CGRect? { get }
    func setMarkedText(_ text: String, cursorUTF16: Int)
    /// Marked text divided into phrases, one of which may be being corrected.
    func setMarkedText(_ text: String, phrases: [NSRange], focus: Int?)
    func insertText(_ text: String)
    /// The caret or selection in the client's document, or nil when it cannot tell.
    var selectedRange: NSRange? { get }
    var markedRange: NSRange? { get }
    func text(in range: NSRange) -> String?
    /// Clients that do not support this leave the range as it is.
    func replace(_ range: NSRange, withMarkedText text: String, cursorUTF16: Int)
    /// Up to `limitUTF16` on each side of the composition, for words of the field
    /// (docs/field-words.md). Asked only when the user asks for them, never in a
    /// protected field; nil when the client cannot tell, which offers nothing.
    func surroundingText(limitUTF16: Int) -> SurroundingText?
}
public extension SessionClient {
    var selectedRange: NSRange? { nil }
    var markedRange: NSRange? { nil }
    func text(in range: NSRange) -> String? { nil }
    func replace(_ range: NSRange, withMarkedText text: String, cursorUTF16: Int) {}
    func surroundingText(limitUTF16: Int) -> SurroundingText? { nil }
    func setMarkedText(_ text: String, phrases: [NSRange], focus: Int?) {
        setMarkedText(text, cursorUTF16: focus.map { phrases[$0].location } ?? text.utf16.count)
    }
}

@MainActor public protocol CandidatePresenting: AnyObject {
    var onChoose: ((Int) -> Void)? { get set }
    var onPage: ((Int) -> Void)? { get set }
    var onRule: ((Candidate.ID, RuleKind) -> Void)? { get set }
    var onUndo: (() -> Void)? { get set }
    func setSuggestionMode(_ suggesting: Bool)
    /// The phrases of the text being converted, and the one its candidates
    /// replace unless they replace all of it.
    func setPhrases(_ phrases: [String], focus: Int?)
    func setUndoAvailable(_ available: Bool)
    func show(candidates: [Candidate], selected: Int, reading: String, caret: CGRect?, message: String?)
    func hide()
    /// Hide because the selected candidate was confirmed.
    func finish()
    func selectionMatches(_ index: Int) -> Bool
    func selectLineIndex(_ line: Int) -> Int?
    func scrollPage(_ delta: Int)
    func setShortcuts(_ value: CandidateShortcuts)
    /// Say that nothing of this is kept.
    func setPrivate(_ value: Bool)
}

public extension CandidatePresenting {
    func setSuggestionMode(_ suggesting: Bool) {}
    func setPhrases(_ phrases: [String], focus: Int?) {}
    func scrollPage(_ delta: Int) {}
    func finish() { hide() }
    func setShortcuts(_ value: CandidateShortcuts) {}
    func setPrivate(_ value: Bool) {}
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
    private let suggestsEverywhere: @MainActor () -> Bool
    private let profiles: @MainActor () -> ApplicationProfiles
    /// The settings for all hold unless the application has its own.
    private var profile: ApplicationProfile? {
        let profiles = profiles()
        return profiles.profiles.isEmpty ? nil : profiles[currentClient?.applicationIdentifier]
    }
    private func automaticSuggestionsEnabled() -> Bool { profile?.suggestions ?? suggestsEverywhere() }
    private func liveConversion() -> LiveConversionMode { profile?.liveConversion ?? convertsEverywhere() }
    private func correctsMistakes() -> Bool { profile?.corrections ?? correctsEverywhere() }
    /// The dictionary, order and extras of the application. Read for each request,
    /// so that an answer is always made for the application it is shown in.
    private var conversionOptions: ConversionOptions { profile?.conversion ?? .all }
    private var suggestionsSuppressed = false
    private let convertsEverywhere: @MainActor () -> LiveConversionMode
    private let liveDelay: Duration
    private let clock: LocalClock
    private let addresses: (any AddressLookup)?
    private let loanwords: (any LoanwordLookup)?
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
    /// What is being converted, for whichever request.
    private var converting: String?
    private let correctsEverywhere: @MainActor () -> Bool
    private let snippetUses: SnippetUsePreference?
    /// Failures that would otherwise only show as something not happening.
    private let report: FailureReporter
    private let snippets: @MainActor () -> SnippetLibrary
    private let privacy: @MainActor () -> PrivateInput
    private let clipboard: (any ClipboardReading)?
    /// While a command is typed: the copies once they are read, the request for
    /// them until then, and the snippet that one of them goes into.
    private var copies: ClipboardResult?
    private var copying: (revision: UInt64, selecting: Bool)?
    private var template: Snippet?
    /// The key chosen for it was pressed. The host keeps the setting.
    public var onTogglePrivateInput: (() -> Void)?
    private var correctionTask: Task<Void, Never>?
    /// The correction task has not started to look yet: typing may go on.
    private var correctionWaits = false
    /// What was found for the latest reading, which may be converted more than once.
    private var corrections: (reading: String, found: [Candidate])?
    /// Everything for the reading behind the suggestions, also what is only shown
    /// when asked for. Pressing a key to choose brings it back.
    private var asked: (reading: String, candidates: [Candidate])?
    private var ruleChangePending = false
    /// The candidates from before proofreading was asked for, which Escape brings
    /// back. While it is set, the candidates are the text and its fixes.
    private var proofreading: (candidates: [Candidate], selected: Int, phrases: PhraseSelection?)?
    private let proofreadsEverywhere: @MainActor () -> Bool
    private let fieldWordsEverywhere: @MainActor () -> Bool
    private let closingBracketsEverywhere: @MainActor () -> Bool
    /// Set while words of the field are listed: the keys they complete and where
    /// the composition was. The words are `candidates`, and gone with the list.
    private var fieldWordList: (keys: String, text: String, location: Int?)?
    private var ruleUndoRevision: UInt64?
    public var onActivityChanged: (() -> Void)?
    public var hasPendingWork: Bool { !composer.text.isEmpty || liveTask != nil || conversionTask != nil || !actions.isEmpty || confirmationPending }
    private var actions: [UUID: Task<Void, Never>] = [:]
    /// The latest confirmation, kept only until the next key so it can be taken back.
    private struct Confirmed {
        let id = UUID()
        let composer: SessionComposition
        let candidates: [Candidate], selected: Int, phrases: PhraseSelection?
        let application: String?
        let previous: String?
        var text = "", learned: [CandidateKey] = []
        var start: Int?
        var range: NSRange? { start.map { NSRange(location: $0, length: text.utf16.count) } }
    }
    private var confirmed: Confirmed?
    /// The phrase confirmed last, while the caret is known to stand behind it. It
    /// comes from here and is never read from the document.
    private var previous: String?
    /// What this session wrote last, in one run and within a limit, only to tell which
    /// bracket is open (#277). It is compared with the document before it is used,
    /// never read from it, and is not kept in protected or private input.
    private var written: String?
    /// Text of the client that is being converted again. It comes back unless
    /// something else is confirmed.
    private struct Reconversion { let text: String, readings: [String]; var index = 0 }
    private var reconversion: Reconversion?
    /// Keys typed while the client is replacing the confirmed text.
    private var restoring: (id: UUID, keys: [InputKey])?
    private static let undoConfirmation = CandidateShortcut(code: 51, modifiers: .control)
    private(set) var candidates: [Candidate] = []
    private(set) var selected = 0
    /// Set while the phrases of the selected candidate are corrected one by one;
    /// `candidates` then belong to the focused phrase.
    private(set) var phrases: PhraseSelection?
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
    /// Some of the text being converted was typed in a protected field. That stays
    /// so until it is gone, also when the protection ends before.
    private var typedProtected = false
    /// Like `typedProtected`, for private input: turning it off in the middle of a
    /// word does not release what was typed until then.
    private var typedPrivate = false
    /// The one place where the session tells whether input is protected, private or
    /// neither. Without a client nothing is known, which counts as protected.
    private func protection(of client: (any SessionClient)?) -> InputProtection {
        InputProtection.of(secureInput: client?.secureInput, typedWhileProtected: typedProtected, privacy: privacy(),
                           application: client?.applicationIdentifier, typedWhilePrivate: typedPrivate)
    }
    /// As it is for the current client at this moment.
    public var protection: InputProtection { protection(of: currentClient) }
    /// Whether what is personal has to stay out of it.
    private var protected: Bool { protection.isProtected }
    /// A field may become protected at any time, without a key and while an answer
    /// is awaited. What was found until then does not outlast that; the text does,
    /// as the kana that were typed. Returns whether it is protected.
    @discardableResult private func noticeProtection() -> Bool {
        let now = protection
        noticeShelter(now); noticePrivacy(now.isPrivateNow)
        guard active, now.isSecureNow, let client = currentClient else { return protected }
        ruleUndoRevision = nil; corrections = nil; previous = nil; written = nil
        if fieldWordList != nil { leaveSelection(); updateMarked(client) }
        guard !typedProtected, !composer.text.isEmpty else { return true }
        typedProtected = true
        let shown = selecting || liveText != nil || liveCandidate != nil
        leaveSelection(); panel.setPhrases([], focus: nil)
        if shown { updateMarked(client) }
        return true
    }
    /// Whether the field was protected or private when that was last looked at.
    private var sheltered = false
    private var forgetting: Task<Void, Never>?
    /// What was asked until the field became so had no mark, and the engine may have
    /// kept it. It is told to forget, once nothing without a mark can follow.
    private func noticeShelter(_ protection: InputProtection) {
        guard currentClient != nil else { return }
        let now = protection.isPrivateNow || protection.isSecureNow
        guard now != sheltered else { return }
        sheltered = now
        guard now else { return }
        let earlier = [conversionTask, correctionTask].compactMap { $0 } + actions.values, engine = engine
        forgetting = Task { for task in earlier { await task.value }; await engine.forgetRequests() }
    }
    private var wasPrivate = false
    private var privateNow: Bool { protection.isPrivateNow }
    public var isPrivateInput: Bool { protection.isPrivate }
    private var personal: PersonalData { protection.personal(usesDictionary: privacy().usesDictionary) }
    /// Goes with every request to the engine, as it is when that is made.
    private var requestPrivacy: RequestPrivacy { protection.request }
    private var offersSnippets: Bool { protection.offersSnippets(usesSnippets: privacy().usesSnippets) }
    private var offersClipboard: Bool { clipboard != nil && protection.offersClipboard }
    /// Whether this client's field takes secure input now, as `protection` tells it.
    private func secureNow(_ client: any SessionClient) -> Bool { protection(of: client).isSecureNow }
    /// What was found or remembered before the switch belongs to the other side.
    private func noticePrivacy(_ now: Bool) {
        if now != wasPrivate { wasPrivate = now; confirmed = nil; previous = nil; written = nil; corrections = nil; ruleUndoRevision = nil }
        if composer.text.isEmpty { typedPrivate = now; return }
        guard now, !typedPrivate else { return }
        typedPrivate = true
        guard active else { return }
        let shown = selecting || liveText != nil || liveCandidate != nil
        leaveSelection(); panel.setPhrases([], focus: nil)
        if shown, let client = currentClient { updateMarked(client) }
    }
    private func rememberProtection(_ client: any SessionClient) {
        if secureNow(client), !composer.text.isEmpty { typedProtected = true }
    }
    /// For a host that sees the change before the next key.
    public func protectionChanged() { noticeProtection(); onActivityChanged?() }
    private(set) var mode: Mode = .hiragana
    private(set) var message: String?
    var reading: String { composer.text }
    public var cursorUTF16: Int { composer.cursorUTF16 }
    var confirmationPending: Bool { confirmationToken != nil }

    public init(composer: any CompositionEditing, engine: any ConversionEngine, store: (any SessionPolicyStore)?, presenter: any CandidatePresenting, automaticSuggestionsEnabled: @escaping @MainActor () -> Bool = { true }, liveConversion: @escaping @MainActor () -> LiveConversionMode = { .off }, liveDelay: Duration = .milliseconds(100), shortcutSettings: @escaping @MainActor () -> CandidateShortcuts = { .defaults }, clock: LocalClock = .system, addresses: (any AddressLookup)? = nil, loanwords: (any LoanwordLookup)? = nil, correctsMistakes: @escaping @MainActor () -> Bool = { false }, snippets: @escaping @MainActor () -> SnippetLibrary = { SnippetLibrary() }, privacy: @escaping @MainActor () -> PrivateInput = { PrivateInput() }, clipboard: (any ClipboardReading)? = nil, profiles: @escaping @MainActor () -> ApplicationProfiles = { ApplicationProfiles() }, snippetUses: SnippetUsePreference? = nil, proofreads: @escaping @MainActor () -> Bool = { false }, fieldWords: @escaping @MainActor () -> Bool = { false }, closingBrackets: @escaping @MainActor () -> Bool = { false }, report: @escaping FailureReporter = FailureReport.ignore) {
        self.report = report
        self.profiles = profiles; self.snippetUses = snippetUses; proofreadsEverywhere = proofreads; fieldWordsEverywhere = fieldWords; closingBracketsEverywhere = closingBrackets
        self.clipboard = clipboard
        self.privacy = privacy
        self.snippets = snippets
        self.clock = clock; self.addresses = addresses; self.loanwords = loanwords; correctsEverywhere = correctsMistakes
        self.composer = SessionComposition(kana: composer); self.engine = engine; self.store = store; self.panel = presenter
        suggestsEverywhere = automaticSuggestionsEnabled
        convertsEverywhere = liveConversion; self.liveDelay = liveDelay
        self.shortcutSettings = shortcutSettings
        panel.onChoose = { [weak self] index in self?.choose(index) }
        panel.onPage = { [weak self] delta in self?.page(delta) }
        panel.onRule = { [weak self] id, kind in
            guard let self, active, fieldWordList == nil, (selecting || suggesting), let index = candidates.firstIndex(where: { $0.id == id }), panel.selectionMatches(index) else { return }
            promoteSuggestions(); selected = candidates.firstIndex { $0.id == id } ?? index; changeRule(kind)
        }
        panel.onUndo = { [weak self] in
            guard let self, active, fieldWordList == nil, (selecting || suggesting), !ruleChangePending, let revision = ruleUndoRevision else { return }
            undoRule(expectedRevision: revision)
        }
    }
    public func activate(_ client: (any SessionClient)?) {
        defer { onActivityChanged?() }
        // Activation is an explicit session boundary. Remote proxy replacement
        // during handle() is not: IMK may create a fresh proxy for each event.
        if active, let previous = currentClient, !composer.text.isEmpty { settle(previous) }
        reset(); forgetApplication(); restoring = nil; currentClient = client; activity = .editing; sheltered = false
    }
    public func deactivate() {
        defer { onActivityChanged?() }
        noticeShelter(protection); sheltered = false
        if let client = currentClient, !composer.text.isEmpty { settle(client) }
        reset(); forgetApplication(); restoring = nil; activity = .inactive; currentClient = nil
    }
    public func commitComposition() {
        defer { onActivityChanged?() }
        if let client = currentClient, !composer.text.isEmpty { settle(client) }
        // The system asks for this when the user goes elsewhere.
        previous = nil; written = nil
    }
    public func selectInputMode(_ value: InputBehaviorMode, client: (any SessionClient)? = nil) {
        defer { onActivityChanged?() }
        if let client { currentClient = client }
        if let client = currentClient, !composer.text.isEmpty { settle(client) }
        else { reset() }
        confirmed = nil; previous = nil; written = nil
        mode = value == .direct ? .direct : .hiragana
    }
    public func hidePalettes() {
        if fieldWordList != nil { leaveSelection(); if let client = currentClient { updateMarked(client) } }
        if suggesting { suggestionsSuppressed = true; activity = .editing }
        panel.hide()
    }
    /// Text begun in one application is never finished in another, even when
    /// nobody said that the first was left.
    private func enter(_ client: any SessionClient) {
        if let last = currentClient, last !== client,
           let old = last.applicationIdentifier, let new = client.applicationIdentifier, old != new {
            if !composer.text.isEmpty { settle(last); restoring = nil }
            // Nothing that was asked for or found there is shown here.
            leaveSelection(); forgetApplication()
        }
        currentClient = client; if !active { activity = .editing }
        if composer.text.isEmpty { typedPrivate = privateNow }
        noticeProtection()
    }
    /// What was found for one application, with its settings, and what tells
    /// what was written there.
    private func forgetApplication() { confirmed = nil; previous = nil; written = nil; corrections = nil; asked = nil }
    /// The same as the key that stands for it, whatever keys the user has chosen.
    @discardableResult public func perform(_ command: SessionCommand, client: any SessionClient) -> Bool {
        defer { rememberProtection(client); onActivityChanged?() }
        enter(client)
        if case .action(.privateInput) = command { onTogglePrivateInput?(); noticeProtection(); return true }
        let key = switch command {
        // Text is not looked at by its key, so this is one that no keyboard has.
        case .type(let text): InputKey(.max, text: text)
        case .deleteBackward: InputKey(51)
        case .moveLeft: InputKey(123)
        case .moveRight: InputKey(124)
        case .action(let action): action.standardKeys.first.map { InputKey($0.code, modifiers: $0.modifiers) } ?? InputKey(.max)
        }
        if restoring != nil { restoring?.keys.append(key); return true }
        return remaining(handle(key, typed: key, client: client))
    }
    /// A key that goes to the application may move the caret or change the text.
    private func remaining(_ handled: Bool) -> Bool {
        if !handled, composer.text.isEmpty { previous = nil; written = nil }
        return handled
    }
    public func handle(_ event: InputKey?, client: (any SessionClient)?) -> Bool {
        guard let event, event.isKeyDown, let client else { onActivityChanged?(); return false }
        defer { rememberProtection(client); onActivityChanged?() }
        enter(client)
        if restoring != nil { restoring?.keys.append(event); return true }
        if chosenAction(for: event) == .privateInput { onTogglePrivateInput?(); noticeProtection(); return true }
        guard let action = chosenAction(for: event), let key = action.standardKeys.first else { return remaining(handle(event, typed: event, client: client)) }
        let handled = handle(InputKey(key.code, modifiers: key.modifiers), typed: event, client: client)
        // While text is being converted, the key must not reach the application.
        return remaining(handled) || action.scope == .composing || action.scope == .selecting
    }
    /// The action that the user has chosen this key for, if it means something now.
    private func chosenAction(for event: InputKey) -> InputAction? {
        guard let action = shortcutSettings().action(for: CandidateShortcut(code: event.code, modifiers: event.modifiers)) else { return nil }
        let applies = switch action.scope {
        // In English a space is a space.
        case .composing: !composer.text.isEmpty && !(composer.isLatin && action == .convert)
        case .selecting: selecting
        case .justConfirmed: confirmed != nil && composer.text.isEmpty
        case .always: action != .reconvert || mode == .hiragana
        }
        return applies ? action : nil
    }
    /// `typed` is the key itself, for when it has to wait: what it is chosen for
    /// may not apply any more by then.
    private func handle(_ event: InputKey, typed: InputKey, client: any SessionClient) -> Bool {
        if let last = confirmed {
            confirmed = nil
            // A click moves the caret without a key.
            if previous != nil, !secureNow(client), let range = last.range, let caret = client.selectedRange, caret != NSRange(location: NSMaxRange(range), length: 0) { previous = nil }
            if composer.text.isEmpty, KeyIntent.matches(event, Self.undoConfirmation) {
                restore(last, client: client)
                // Even when nothing can be taken back, the key must not delete text.
                return true
            }
        }
        let shortcuts = shortcutSettings()
        panel.setShortcuts(shortcuts)
        let (key, modifiers) = KeyIntent.normalized(event)
        if continuationInput != nil {
            if key == 53 || !modifiers.intersection([.command, .option]).isEmpty {
                continuationInput = nil; confirmationToken = nil
            } else {
                continuationInput?.append(typed); return true
            }
        }
        if composer.command != nil, let handled = handleCommand(event, key: key, modifiers: modifiers, shortcuts: shortcuts, client: client) { return handled }
        if fieldWordList != nil, let handled = handleFieldWords(event, key: key, modifiers: modifiers, client: client) { return handled }
        if key == 48, modifiers.isEmpty, openFieldWords(client) { return true }
        let state = KeyIntent.State(composing: !composer.text.isEmpty, latin: composer.isLatin, selecting: selecting, suggesting: suggesting,
                                    hasCandidates: !candidates.isEmpty, choosingPhrases: phrases != nil, mode: mode)
        return carryOut(KeyIntent.decode(event, state: state, shortcuts: shortcuts), event: event, shortcuts: shortcuts, client: client)
    }
    /// Do what a key means. Returns whether the key was used here.
    private func carryOut(_ intent: KeyIntent, event: InputKey, shortcuts: CandidateShortcuts, client: any SessionClient) -> Bool {
        switch intent {
        case .passThrough: return false
        case .undoRule:
            guard !ruleChangePending else { return true }
            if let revision = ruleUndoRevision {
                undoRule(expectedRevision: revision)
            } else {
                message = "取り消せる変更がありません"; render()
            }
        case .blockCandidate:
            if suggesting { message = "↓で候補を選び、\(shortcuts.block.display)で除外できます"; render() }
            else if candidates.isEmpty { message = "除外する候補がありません"; render() }
            else { changeRule(.block) }
        case .changeRule(let kind): changeRule(kind)
        case .proofread: proofread()
        case .scrollPage(let delta): panel.scrollPage(delta)
        case .reconvert:
            if reconversion != nil { readDifferently(); return true }
            if composer.text.isEmpty { return reconvertSelection(client) }
            return false
        case .confirmThroughFocus:
            // Keys typed before this finishes belong to what remains.
            continuationInput = []
            confirmCandidate(client, onlyThroughFocus: phrases?.isLast == false)
            if confirmationToken == nil { continuationInput = nil }
        case .switchInputMode(let direct): commitComposition(); mode = direct ? .direct : .hiragana
        case .reshape(let shape):
            mode = shape
            // These spellings differ in length from the kana being edited.
            if resized { composer.move(composer.text.count) }
            leaveSelection(); liveSuppressed = true; suggestionsSuppressed = true; updateMarked(client); return !composer.text.isEmpty
        case .confirm:
            if selecting, candidates.indices.contains(selected) { confirmCandidate(client) }
            else if liveText != nil { confirmLive(client) }
            else { commitDeclining(client) }
        case .cancel:
            if composer.isLatin { reset(); client.setMarkedText("", cursorUTF16: 0); return true }
            if selecting, proofreading != nil { endProofreading(); return true }
            if selecting, let origin = phrases?.origin {
                outdate(); pending = nil; confirmationToken = nil; phrases = nil
                candidates = origin.candidates; selected = origin.selected; message = nil; render(); return true
            }
            if reconversion != nil { settle(client); return true }
            if selecting || suggesting || (liveConversion() == .always && !liveSuppressed && (liveCandidate != nil || liveTask != nil || busy)) || (liveConversion() == .learned && liveText != nil) {
                let shown = liveConversion() == .learned && !selecting && liveText != nil ? liveCandidate?.key : nil
                leaveSelection(); declined = shown; liveSuppressed = true; suggestionsSuppressed = true; updateMarked(client) }
            else { reset(); client.setMarkedText("", cursorUTF16: 0) }
        case .latinTab: commitLiteral(client); return false
        case .latinSpace: composer.insert(" "); updateMarked(client)
        case .openCandidates: promoteSuggestions(); if candidates.isEmpty { requestConversion() }; render()
        case .moveSelection(let delta): moveSelection(delta)
        case .convert: leaveSelection(asking: true); activity = .selecting; requestConversion(); render()
        case .moveCaret(let delta, let resizing):
            if selecting, moveAcrossPhrases(delta, resizing: resizing) { return true }
            if resized { mode = .hiragana }
            leaveSelection(); composer.move(delta); updateMarked(client); scheduleLive()
        case .deleteBackward:
            if selecting {
                confirmCandidate(client, deletingLastCharacter: true); return true
            }
            leaveSelection(keepPanel: automaticSuggestionsEnabled(), asking: true); composer.deleteBackward(); suggestionsSuppressed = false; if composer.text.isEmpty { liveSuppressed = false; reconversion = nil }; updateMarked(client); scheduleLive()
        case .latinLetters(let text):
            if !composer.isLatin {
                if !composer.text.isEmpty { commitLiteral(client) }
                composer.beginLatin()
            }
            composer.insert(text); updateMarked(client)
        case .pickCandidate(let line):
            guard let index = panel.selectLineIndex(line), candidates.indices.contains(index) else { return true }
            selected = index
            if let phrases {
                chooseForPhrase()
                if phrases.isLast { render() } else { self.phrases?.move(1); showPhrase() }
                return true
            }
            render()
            // Keys typed before the asynchronous confirmation finishes
            // belong to the next composition.
            continuationInput = []
            confirmCandidate(client)
            if confirmationToken == nil { continuationInput = nil }
        case .insert(let text):
            if text == ";" || text == "；", composer.text.isEmpty, mode == .hiragana, offersClipboard || offersSnippets && !snippets().snippets.isEmpty, composer.beginCommand() {
                updateMarked(client); showCommand(); return true
            }
            if selecting, !candidates.isEmpty, !ruleChangePending, confirmationToken == nil {
                continuationInput = [event]
                confirmCandidate(client)
                if confirmationToken != nil { return true }
                continuationInput = nil
            }
            leaveSelection(keepPreview: liveConversion() == .always, keepPanel: automaticSuggestionsEnabled(), asking: true); composer.insert(text); suggestionsSuppressed = false; updateMarked(client); scheduleLive()
        }
        return true
    }
    /// Keys while a command is typed; nil when it became ordinary text, which the
    /// key then goes to. A snippet is only ever put in by choosing it.
    private func handleCommand(_ event: InputKey, key: UInt16, modifiers: KeyModifiers, shortcuts: CandidateShortcuts, client: any SessionClient) -> Bool? {
        func leave() -> Bool? { composer.leaveCommand(); leaveSelection(); updateMarked(client); return nil }
        guard offersSnippets || offersClipboard else { return leave() }
        if [shortcuts.block, shortcuts.undo].contains(where: { KeyIntent.matches(event, $0) }) { return true }
        if selecting, let delta = KeyIntent.page(code: key, modifiers: modifiers) { panel.scrollPage(delta); return true }
        if !modifiers.intersection([.command, .control, .option]).isEmpty {
            if modifiers == [.control, .option] || KeyIntent.matches(event, KeyIntent.reconvertShortcut) { return true }
            return false
        }
        // Without any snippets the mark alone is nothing special.
        if composer.command == ";", snippets().snippets.isEmpty || !offersSnippets, event.text.map(SnippetLibrary.continues) != true { return leave() }
        switch key {
        case 36, 76:
            // It was asked for, but is not there yet.
            if copying?.selecting == true { return true }
            if selecting, !candidates.isEmpty { insertSnippet(client) } else { commitLiteral(client) }
            return true
        case 53:
            if selecting || template != nil { template = nil; showCommand() } else { _ = leave(); suggestionsSuppressed = true; liveSuppressed = true }
            return true
        case 49, 48, 125, 126:
            if copying != nil { copying?.selecting = true; return true }
            if selecting { moveSelection(key == 126 || modifiers.contains(.shift) ? -1 : 1); return true }
            if candidates.isEmpty { showCommand(selecting: true) }
            guard copying == nil else { return true }
            guard !candidates.isEmpty else { return message == nil ? leave() : true }
            activity = .selecting; selected = 0; render(); return true
        case 51:
            template = nil; composer.deleteBackward()
            if composer.command == nil { reset(); updateMarked(client) } else { updateMarked(client); showCommand() }
            return true
        case 123, 124: return leave()
        default: break
        }
        guard let text = event.text, !text.isEmpty else { return leave() }
        if selecting, let number = Int(text), (1...8).contains(number) {
            if let index = panel.selectLineIndex(number - 1), candidates.indices.contains(index) { selected = index; insertSnippet(client) }
            return true
        }
        guard SnippetLibrary.continues(text), let keys = composer.command, isCommand(keys.dropFirst() + text) else { return leave() }
        template = nil; composer.insert(text); updateMarked(client); showCommand(); return true
    }
    private func isCommand(_ typed: String) -> Bool {
        let word = SnippetLibrary.clipboardCommand, typed = typed.lowercased()
        return offersClipboard && (word.hasPrefix(typed) || typed.hasPrefix(word)) || offersSnippets && snippets().matches(typed, kana: composer.spelled) != nil
    }
    /// What the keys so far may mean. Nothing here is asked of the engine.
    private func showCommand(selecting asked: Bool = false) {
        guard !noticeProtection(), let keys = composer.command?.dropFirst().lowercased() else { return }
        if offersClipboard, keys.hasPrefix(SnippetLibrary.clipboardCommand) { showCopies(selecting: asked); return }
        let found = offersSnippets ? snippets().matches(keys, kana: composer.spelled, uses: isPrivateInput ? SnippetUses() : snippetUses?.current() ?? SnippetUses()) : nil
        candidates = (found ?? []).compactMap { Self.candidate($0) }
        selected = 0; phrases = nil; message = found?.isEmpty == true ? "一致する定型文がありません" : nil
        // Part of a command that has nothing to list yet.
        guard found != nil else { activity = .editing; panel.hide(); return }
        activity = .suggesting; render()
    }
    private static func candidate(_ snippet: Snippet, detail: String? = nil) -> Candidate? {
        (try? CandidateKey(reading: snippet.id.uuidString, surface: snippet.name)).map { Candidate(key: $0, span: TextSpan(count: 1), engineRank: 0, snippet: snippet, detail: detail) }
    }
    /// Copies are read once for each command, and only when they will be shown.
    private func showCopies(selecting asked: Bool) {
        guard let clipboard else { return }
        if let copies { present(copies, selecting: asked); return }
        candidates = []; selected = 0; phrases = nil; message = nil
        guard asked || canSuggest else { activity = .editing; panel.hide(); return }
        let revision = gate.invalidate(); copying = (revision, asked)
        perform { session in
            let found = await clipboard.read()
            guard session.copying?.revision == revision, session.gate.accepts(revision) else { return }
            let selecting = session.copying?.selecting == true
            session.copying = nil
            guard !session.noticeProtection(), session.offersClipboard, session.active, session.composer.command != nil else { return }
            session.copies = found; session.present(found, selecting: selecting)
        }
    }
    private func present(_ copies: ClipboardResult, selecting asked: Bool) {
        var items = copies.items
        if let template {
            // Without a choice it is always what is there now, never something older.
            if !template.choosesCopy { if case .text = copies.current { items = Array(items.prefix(1)) } else { items = [] } }
        } else if let query = composer.command?.dropFirst(1 + SnippetLibrary.clipboardCommand.count).lowercased(), !query.isEmpty {
            var sound = composer.spelled(query) ?? ""
            while let last = sound.last, last.isASCII { sound.removeLast() }
            items = items.filter { ClipboardHistory.matches($0.text, query: query, kana: sound) }
        }
        let hidden = clipboard?.hidesPreview == true, now = Date()
        candidates = items.compactMap { item in
            var copy = Snippet(id: item.id, name: "", command: SnippetLibrary.clipboardCommand, text: item.text)
            copy.name = hidden ? "コピーした内容（\(item.text.count)文字）" : copy.preview()
            return Self.candidate(copy, detail: item.age(at: now))
        }
        selected = 0; phrases = nil
        message = !candidates.isEmpty ? template.map { "「\($0.name)」に入れるコピーを選び、Returnで確定" }
            : copies.items.isEmpty || template != nil ? copies.current.explanation : "一致するコピーがありません"
        activity = asked ? .selecting : .suggesting; render()
    }
    private func insertSnippet(_ client: any SessionClient) {
        guard candidates.indices.contains(selected), let snippet = candidates[selected].snippet, panel.selectionMatches(selected) else { render(); return }
        // It is asked at the last moment, as the list may have been open for long.
        guard !noticeProtection(), snippet.isCopy ? offersClipboard : offersSnippets, selecting else { return }
        if snippet.usesClipboard {
            // Seen before it goes in: what is copied may not be what one thinks.
            guard offersClipboard else { message = "今はコピーした内容を使えません"; render(); return }
            template = snippet; copies = nil; showCopies(selecting: true); return
        }
        let used = template ?? snippet, counts = !used.isCopy && !isPrivateInput
        let expansion = used.expanded(with: template == nil ? nil : snippet.text)
        panel.finish(); reset(); previous = nil; written = nil
        let start = expansion.caretUTF16 == nil ? nil : Self.insertionStart(client)
        client.insertText(expansion.text)
        if let start, let caret = expansion.caretUTF16 { placeCaret(client, at: caret, of: expansion.text, from: start) }
        guard counts, let snippetUses, let store else { return }
        let application = client.applicationIdentifier, library = snippets()
        perform { session in
            do { if try await store.learns(from: application) { snippetUses.record(used.id, in: library) } }
            catch { session.report(.learningPermission, error) }
        }
    }
    /// Where the text that replaces the marked text begins, or nil when the client
    /// cannot tell.
    private static func insertionStart(_ client: any SessionClient) -> Int? {
        if let marked = client.markedRange, marked.length > 0 { return marked.location }
        return client.selectedRange?.location
    }
    /// Moves the caret back into a snippet only when the field shows that all of it
    /// went in just there, and the caret is right after it. Anywhere else, the caret
    /// stays at the end and nothing more is sent: no key, and no other edit.
    private func placeCaret(_ client: any SessionClient, at caret: Int, of text: String, from start: Int) {
        let length = text.utf16.count
        guard caret < length, !protection(of: client).isSecureNow, client.selectedRange == NSRange(location: start + length, length: 0) else { return }
        client.replace(NSRange(location: start + caret, length: 0), withMarkedText: "", cursorUTF16: 0)
    }
    /// Whether words of the field may be read and offered now. See docs/field-words.md.
    private func offersFieldWords(_ client: any SessionClient) -> Bool {
        fieldWordsEverywhere() && profile?.fieldWords != false && protection(of: client).offersFieldWords
    }
    /// Tab after letters: list the words of the field that they complete. The field
    /// is read only here. False leaves Tab to what it always does.
    private func openFieldWords(_ client: any SessionClient) -> Bool {
        guard fieldWordsEverywhere(), profile?.fieldWords != false, !composer.text.isEmpty, !composer.isLatin, composer.command == nil,
              mode == .hiragana, !selecting, phrases == nil, reconversion == nil, confirmationToken == nil, !noticeProtection(), offersFieldWords(client),
              let keys = composer.typedText(in: 0..<composer.text.count), FieldWords.isQuery(keys),
              let around = client.surroundingText(limitUTF16: FieldWords.readLimitUTF16) else { return false }
        let reading = composer.committedText, span = TextSpan(count: composer.text.count)
        let found = FieldWords.matches(keys, in: around).enumerated().compactMap { index, word in
            (try? CandidateKey(reading: reading, surface: word)).map { Candidate(key: $0, span: span, engineRank: index, detail: "入力欄の語") }
        }
        // It may have become protected while it was read.
        guard !found.isEmpty, !noticeProtection(), offersFieldWords(client) else { return false }
        leaveSelection()
        fieldWordList = (keys, composer.text, client.markedRange?.location)
        candidates = found; selected = 0; activity = .selecting
        message = "入力欄にある語です（保存しません）。Returnで入力、Escで戻ります"
        render(); return true
    }
    /// Keys while words of the field are listed; nil when that closed the list and
    /// the key does what it always does.
    private func handleFieldWords(_ event: InputKey, key: UInt16, modifiers: KeyModifiers, client: any SessionClient) -> Bool? {
        func close() { leaveSelection(); updateMarked(client) }
        guard let list = fieldWordList, !noticeProtection(), offersFieldWords(client), composer.text == list.text,
              client.markedRange?.location == list.location else { close(); return nil }
        let plain = modifiers.isEmpty
        if plain, key == 48 || key == 125 { moveSelection(1); return true }
        if key == 48 && modifiers == .shift || plain && key == 126 { moveSelection(-1); return true }
        if plain, key == 36 || key == 76 { insertFieldWord(client); return true }
        if plain, key == 53 { close(); return true }
        if plain, let text = event.text, let number = Int(text), (1...8).contains(number) {
            if let index = panel.selectLineIndex(number - 1), candidates.indices.contains(index) { selected = index; insertFieldWord(client) }
            return true
        }
        close(); return nil
    }
    /// Goes in as it is, and nothing learns from it.
    private func insertFieldWord(_ client: any SessionClient) {
        guard fieldWordList != nil, candidates.indices.contains(selected), panel.selectionMatches(selected), !noticeProtection(), offersFieldWords(client) else {
            leaveSelection(); updateMarked(client); return
        }
        let word = candidates[selected].key.surface
        panel.finish(); reset(); previous = nil; confirmed = nil; written = nil
        client.insertText(word)
    }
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
    /// The keys behind the text being converted, when they hold letters.
    private func typedLetters(for reading: String) -> String? {
        guard !protected, !composer.isLatin else { return nil }
        let start = phrases.map { $0.phrases[..<$0.focus].map(\.key.reading.count).reduce(0, +) } ?? 0
        let range = start..<(start + reading.count), text = Array(composer.committedText)
        guard range.upperBound <= text.count, String(text[range]) == reading, phrases != nil || range.count == text.count,
              let typed = composer.typedText(in: range), typed != reading, typed.allSatisfy(\.isASCII), typed.contains(where: \.isLetter) else { return nil }
        return typed
    }
    private var canSuggest: Bool {
        automaticSuggestionsEnabled() && !suggestionsSuppressed && !composer.isLatin && mode == .hiragana && !protected
            && composer.cursorUTF16 == composer.text.utf16.count && !composer.text.isEmpty
    }
    private var canPreview: Bool {
        liveConversion() != .off && !liveSuppressed && !composer.isLatin && mode == .hiragana && !protected
            && composer.cursorUTF16 == composer.text.utf16.count
    }
    private var liveText: String? {
        guard canPreview, let candidate = liveCandidate, composer.committedText.hasPrefix(candidate.key.reading) else { return nil }
        return candidate.key.surface + String(composer.committedText.dropFirst(candidate.key.reading.count))
    }
    private var chosenText: String? {
        guard selecting, composer.command == nil, candidates.indices.contains(selected) else { return nil }
        return phrases?.text ?? candidates[selected].key.surface
    }
    public var markedText: String {
        if !protected, let chosenText { return chosenText }
        return liveText ?? literal
    }
    private var markedPhrases: PhraseSelection? { !protected && chosenText != nil ? phrases : nil }
    /// Boundaries show as soon as a sentence is converted, not only while they
    /// are being moved.
    private var shownPhrases: (texts: [String], focus: Int?)? {
        if let phrases = markedPhrases { return (phrases.phrases.map(\.key.surface), phrases.focus) }
        guard !protected, selecting, candidates.indices.contains(selected),
              candidates.contains(where: { $0.phrases.count > 1 }) else { return nil }
        let candidate = candidates[selected]
        return (candidate.phrases.isEmpty ? [candidate.key.surface] : candidate.phrases.map(\.surface), nil)
    }
    public var markedCursorUTF16: Int { markedPhrases.map { $0.ranges[$0.focus].location } ?? literalCursorUTF16 }
    private var literalCursorUTF16: Int { markedText == literal && !resized ? composer.cursorUTF16 : markedText.utf16.count }
    private func updateMarked(_ client: any SessionClient) {
        if let shown = shownPhrases, shown.texts.count > 1 || shown.focus != nil {
            var start = 0
            let ranges = shown.texts.map { text in
                defer { start += text.utf16.count }
                return NSRange(location: start, length: text.utf16.count)
            }
            client.setMarkedText(shown.texts.joined(), phrases: ranges, focus: shown.focus)
        }
        else { client.setMarkedText(markedText, cursorUTF16: markedCursorUTF16) }
    }
    private func scheduleLive() {
        if canSuggest { activity = .suggesting; render() }
        else if !selecting { panel.hide() }
        guard canPreview || canSuggest, !composer.text.isEmpty else { return }
        // Incomplete roman syllables stay editable; convert only the settled prefix.
        let prefix = composer.text.hasSuffix("n") ? composer.committedText : String(composer.text.reversed().drop(while: { $0.isASCII && $0.isLetter }).reversed())
        guard !prefix.isEmpty, prefix.count <= 256, !prefix.allSatisfy(\.isASCII) || Calculation.result(of: prefix) != nil,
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
        let app = client.applicationIdentifier, secure = protected || isPrivateInput
        let kana = refused ? try? CandidateKey(reading: reading, surface: reading) : nil
        commitLiteral(client, learning: kana.map { [$0] } ?? [])
        guard let kana else { return }
        perform { session in await session.learn(kana, application: app, secure: secure) }
    }
    private func confirmable(_ client: any SessionClient) -> Confirmed? {
        guard !protected, !composer.isLatin, composer.command == nil, !composer.text.isEmpty else { return nil }
        let chosen = selecting && !candidates.isEmpty
        // Taking back a fix returns to the candidates it was made from.
        if chosen, let origin = proofreading {
            return Confirmed(composer: composer, candidates: origin.candidates, selected: origin.selected, phrases: origin.phrases,
                             application: client.applicationIdentifier, previous: previous)
        }
        return Confirmed(composer: composer, candidates: chosen ? candidates : [], selected: chosen ? selected : 0,
                         phrases: chosen ? phrases : nil, application: client.applicationIdentifier, previous: previous)
    }
    private func insert(_ text: String, confirming state: Confirmed?, learning keys: [CandidateKey] = [], client: any SessionClient) {
        client.insertText(text)
        noteWritten(text, client: client)
        guard var state else { return }
        state.text = text; state.learned = keys.filter { !$0.isMomentary }; confirmed = state
        // Clients apply the insertion in their own time. Without knowing where
        // the text went, it is never replaced.
        let id = state.id
        perform { session in
            await session.poll {
                guard let last = session.confirmed, last.id == id else { return true }
                // The caret may be in a protected field by now.
                guard !session.secureNow(client) else { session.confirmed = nil; return true }
                let length = last.text.utf16.count
                guard (1...ClientText.maximumUTF16).contains(length), session.currentClient?.applicationIdentifier == last.application else { return true }
                guard let caret = client.selectedRange, caret.length == 0, caret.location >= length,
                      client.text(in: NSRange(location: caret.location - length, length: length)) == last.text else { return false }
                session.confirmed?.start = caret.location - length
                return true
            }
        }
    }
    /// Keeps what went in for telling which bracket is open, while that may be used.
    private func noteWritten(_ text: String, client: any SessionClient) {
        guard closingBracketsEverywhere(), !protected, !isPrivateInput, !secureNow(client) else { written = nil; return }
        written = ClosingBrackets.recent((written ?? "") + text)
    }
    /// The closing bracket for the one opened last comes first (#277), when the
    /// setting is on and the reading is one closing bracket. What is open is told
    /// from what this session wrote, when the document still has just that before
    /// the composition, and from the phrases before it. Otherwise nothing moves.
    private func bracketed(_ list: [Candidate], reading: String, before phrases: String = "") -> [Candidate] {
        guard closingBracketsEverywhere(), ClosingBrackets.isClosing(reading), reconversion == nil, mode == .hiragana, !composer.isLatin,
              !protected, !isPrivateInput, let client = currentClient, !secureNow(client) else { return list }
        var before = ""
        if let written, let start = client.markedRange?.location {
            let range = NSRange(location: start - written.utf16.count, length: written.utf16.count)
            if ClientText.allows(range), client.text(in: range) == written { before = written } else { self.written = nil }
        } else { written = nil }
        return ClosingBrackets.preferring(list, reading: reading, after: before + phrases)
    }
    /// Look at once, then at growing intervals for about half a second.
    @discardableResult private func poll(_ done: () -> Bool) async -> Bool {
        for pause in [0, 1, 2, 6, 14, 28] {
            if pause > 0 { try? await Task.sleep(for: liveDelay * pause / 10) }
            if done() { return true }
        }
        return false
    }
    /// Return the confirmed text to its reading and candidates, if it is still
    /// exactly where it was put.
    private func restore(_ last: Confirmed, client: any SessionClient) {
        guard !secureNow(client), client.applicationIdentifier == last.application, let range = last.range,
              client.selectedRange == NSRange(location: NSMaxRange(range), length: 0), client.text(in: range) == last.text else { return }
        reset()
        composer = last.composer; candidates = last.candidates; selected = last.selected; phrases = last.phrases; previous = last.previous; written = nil
        activity = .selecting
        let earlier = Array(actions.values)
        restoring = (UUID(), [])
        take(range, of: last.text, client: client) { session in
            session.render()
            if session.candidates.isEmpty { session.requestConversion() }
            for action in earlier { await action.value }
            do { try await session.store?.withdrawConfirmations(last.learned) } catch { session.report(.learningWithdraw, error) }
        }
    }
    /// Turn part of the client's text into the composition set up here. Keys wait
    /// until it is there; when the client does not do it, its text stays.
    private func take(_ range: NSRange, of text: String, client: any SessionClient, then: @escaping @MainActor (InputSession) async -> Void) {
        guard let id = restoring?.id else { return }
        let shown = markedText
        client.replace(range, withMarkedText: shown, cursorUTF16: markedCursorUTF16)
        perform { session in
            var replaced: Bool?
            await session.poll {
                guard session.restoring?.id == id else { return true }
                if let marked = client.markedRange, marked.location == range.location || marked.location == NSMaxRange(range) {
                    replaced = marked.location == range.location
                }
                return replaced != nil
            }
            guard let keys = session.restoring?.keys, session.restoring?.id == id else { return }
            session.restoring = nil
            if replaced ?? (shown == text || session.secureNow(client) || client.text(in: range) != text) {
                await then(session)
            } else {
                // The client put the reading beside the text instead: take it out.
                session.reset(); client.setMarkedText("", cursorUTF16: 0)
            }
            for key in keys { _ = session.handle(key, client: client) }
        }
    }
    /// Convert the client's selected text again. Without a usable selection the
    /// key is left to the client.
    private func reconvertSelection(_ client: any SessionClient) -> Bool {
        guard let store, !secureNow(client), let range = client.selectedRange, range.length > 0, range.length <= 200,
              let text = client.text(in: range), text.utf16.count == range.length, text.unicodeScalars.count <= 100,
              !text.unicodeScalars.contains(where: { CharacterSet.controlCharacters.union(.newlines).contains($0) }) else { return false }
        let id = UUID(), application = client.applicationIdentifier
        restoring = (id, []); previous = nil; written = nil
        perform { session in
            let service = ConversionService(engine: session.engine, store: store, privacy: session.requestPrivacy, personal: session.personal, options: session.conversionOptions)
            let readings = (try? await service.readings(of: text)) ?? []
            guard session.restoring?.id == id else { return }
            guard let first = readings.first, let original = Self.original(text, reading: first),
                  !session.secureNow(client), client.applicationIdentifier == application, client.selectedRange == range, client.text(in: range) == text else {
                let keys = session.restoring?.keys ?? []
                session.restoring = nil
                for key in keys { _ = session.handle(key, client: client) }
                return
            }
            session.reconversion = Reconversion(text: text, readings: readings)
            session.composer.load(first); session.candidates = [original]; session.activity = .selecting
            session.take(range, of: text, client: client) { $0.render(); $0.requestConversion() }
        }
        return true
    }
    private static func original(_ text: String, reading: String) -> Candidate? {
        (try? CandidateKey(reading: reading, surface: text)).map { Candidate(key: $0, span: TextSpan(count: $0.reading.count), engineRank: 0) }
    }
    /// 「方」 may be 「かた」 or 「ほう」: go on to the next reading.
    private func readDifferently() {
        guard var again = reconversion else { return }
        again.index = (again.index + 1) % again.readings.count
        let reading = again.readings[again.index]
        guard let original = Self.original(again.text, reading: reading) else { return }
        leaveSelection(); reconversion = again
        composer.load(reading); candidates = [original]; activity = .selecting
        render(); requestConversion()
    }
    /// What was not confirmed by the user is committed as it stands, except that
    /// text being converted again goes back to what it was.
    private func settle(_ client: any SessionClient) {
        guard let original = reconversion?.text else { commitLiteral(client); return }
        reset(); client.insertText(original)
    }
    /// With `asking`, a request may follow and decides what becomes of the running
    /// one. Until then that goes on: what it looks up makes the next one faster.
    private func leaveSelection(keepPreview: Bool = false, keepPanel: Bool = false, asking: Bool = false) {
        liveTask?.cancel(); liveTask = nil
        if !keepPreview { liveCandidate = nil }
        declined = nil; copies = nil; copying = nil; template = nil
        correctionTask?.cancel(); correctionTask = nil; correctionWaits = false
        if asking { gate.invalidate() } else { outdate() }
        pending = nil; confirmationToken = nil; continuationInput = nil
        fieldWordList = nil
        if active { activity = .editing }; candidates = []; selected = 0; phrases = nil; proofreading = nil; message = nil; asked = nil; if !keepPanel { panel.hide() }
    }
    private func reset() {
        leaveSelection()
        // Both would otherwise stay until the next word.
        if protected || isPrivateInput { corrections = nil; panel.setPhrases([], focus: nil) }
        liveSuppressed = false; suggestionsSuppressed = false; composer.clear(); reconversion = nil; typedProtected = false; typedPrivate = privateNow
        if mode != .direct { mode = .hiragana }
    }
    private func commitLiteral(_ client: any SessionClient, learning keys: [CandidateKey] = []) {
        // A word of the field is only ever put in by choosing it.
        if fieldWordList != nil { leaveSelection() }
        let text = (protected ? nil : chosenText) ?? liveText ?? shaped(composer.committedText)
        let state = confirmable(client)
        let last = protected || isPrivateInput || composer.isLatin || composer.command != nil ? nil : selecting ? chosenUnits.last?.surface : text
        reset()
        if !text.isEmpty { insert(text, confirming: state, learning: keys, client: client) }
        previous = last.flatMap(PhrasePair.context)
    }
    /// The phrases of what is selected now.
    private var chosenUnits: [CandidateKey] {
        if let phrases { return phrases.phrases.map(\.key) }
        guard candidates.indices.contains(selected) else { return [] }
        let candidate = candidates[selected]
        return candidate.phrases.count > 1 ? candidate.phrases : [candidate.corrected ?? candidate.key]
    }
    /// The first word always tells what follows the previous phrase. Inside a
    /// sentence only a choice does; the engine divided and spelled the rest.
    private func pairs(_ units: [CandidateKey], chosen: (Int) -> Bool) -> [PhrasePair] {
        var before = previous, result: [PhrasePair] = []
        for (index, unit) in units.enumerated() {
            if let before, index == 0 || chosen(index) { result.append(PhrasePair(previous: before, key: unit)) }
            before = PhrasePair.context(unit.surface)
        }
        return result
    }
    private func moveSelection(_ delta: Int) {
        guard !candidates.isEmpty else { return }
        selected = (selected + delta + candidates.count) % candidates.count; chooseForPhrase(); render()
    }
    /// Returns false where the arrow keys still edit the reading: a single word
    /// has nothing to move across.
    private func moveAcrossPhrases(_ delta: Int, resizing: Bool) -> Bool {
        guard candidates.indices.contains(selected) else { return false }
        guard !ruleChangePending, confirmationToken == nil, proofreading == nil else { return true }
        let entering = phrases == nil
        if entering {
            let candidate = candidates[selected]
            guard resizing || candidate.phrases.count > 1 else { return false }
            phrases = PhraseSelection(candidate, origin: (candidates, selected), atEnd: !resizing && delta < 0)
        }
        if resizing {
            if phrases?.resize(delta) != true, !entering { return true }
        } else if !entering { phrases?.move(delta) }
        showPhrase(); return true
    }
    /// Until the engine answers, the panel shows the phrase as it stands.
    private func showPhrase() {
        guard let key = phrases?.focused.key else { return }
        candidates = [Candidate(key: key, span: TextSpan(count: key.reading.count), engineRank: 0)]
        selected = 0; message = nil
        render(); requestConversion()
    }
    private func chooseForPhrase() {
        guard phrases != nil, candidates.indices.contains(selected) else { return }
        // Looks at the phrases itself, so it comes before they are changed.
        let passedOver = passedOver()
        phrases?.choose(candidates[selected].key, passedOver: passedOver)
    }
    /// Fit the engine's answer to the focused phrase, then convert what follows a
    /// moved boundary.
    private func present(_ result: ConversionResult, policy: PolicySnapshot, service: ConversionService, revision: UInt64) async throws {
        guard let phrase = phrases?.focused else { return }
        candidates = bracketed(result.candidates, reading: phrase.key.reading, before: phrases.map { $0.phrases[..<$0.focus].map(\.key.surface).joined() } ?? "")
        if phrase.state == .settled, !policy.isBlocked(phrase.key) {
            if let index = candidates.firstIndex(where: { $0.key == phrase.key }) { selected = index }
            else {
                candidates.insert(Candidate(key: phrase.key, span: TextSpan(count: phrase.key.reading.count), engineRank: 0), at: 0)
                selected = 0
            }
        } else {
            if candidates.isEmpty { candidates = [Candidate(key: try CandidateKey(reading: phrase.key.reading, surface: phrase.key.reading), span: TextSpan(count: phrase.key.reading.count), engineRank: 0)] }
            selected = 0; phrases?.propose(candidates[0].key)
        }
        render()
        // The focus may have left a phrase before its new boundary was converted.
        while let left = phrases?.unconverted {
            let spelling = try? await service.convert(left.reading).candidates.first?.key
            guard current(revision), phrases?.unconverted == left else { return }
            phrases?.convert(to: spelling ?? left); render()
        }
        guard let rest = phrases?.undivided else { return }
        let following = try? await service.convert(rest.reading).candidates.first
        guard current(revision), phrases?.undivided == rest else { return }
        phrases?.divide(into: following); render()
    }
    private func promoteSuggestions() {
        guard suggesting else { return }
        liveTask?.cancel(); liveTask = nil; pending = nil; gate.invalidate()
        activity = .selecting; panel.setSuggestionMode(false)
        if let all = asked, all.reading == composer.committedText, phrases == nil {
            let chosen = candidates.indices.contains(selected) ? candidates[selected].id : nil
            candidates = all.candidates + candidates.filter { shown in !all.candidates.contains { $0.id == shown.id } }
            selected = chosen.flatMap { id in candidates.firstIndex { $0.id == id } } ?? 0
        }
        asked = nil
        if correctionWaits { seekCorrections(for: composer.committedText) }
    }
    private func choose(_ index: Int) {
        guard active, (selecting || suggesting), currentClient != nil else { return }
        // The index is of the list that was shown, which may grow now.
        let id = candidates.indices.contains(index) ? candidates[index].id : nil
        promoteSuggestions()
        let index = id.flatMap { id in candidates.firstIndex { $0.id == id } } ?? index
        if candidates.indices.contains(index) { selected = index; chooseForPhrase(); render() }
        else if candidates.isEmpty, index == 0 { render() }
    }
    private func page(_ delta: Int) {
        guard active, (selecting || suggesting), !candidates.isEmpty else { return }
        if suggesting { promoteSuggestions(); render() }
        panel.scrollPage(delta)
    }
    private func current(_ revision: UInt64, live: Bool = false) -> Bool { noticeProtection(); return active && (live ? (canPreview || canSuggest) && !selecting : selecting) && gate.accepts(revision) }
    /// What was asked for before does not matter any more. The engine is told as
    /// well, so that the next request does not wait for an answer nobody needs.
    @discardableResult private func outdate() -> UInt64 {
        conversionTask?.cancel(); return gate.invalidate()
    }
    private func requestConversion(live: Bool = false, reading: String? = nil) {
        // In a protected field nothing is converted unless it was asked for.
        if noticeProtection(), live || !selecting { return }
        let reading = reading ?? phrases?.focused.key.reading ?? composer.committedText
        // Asked for ahead of time: the answer is on its way and will be ready at
        // once, where starting again would take all of the time again.
        if converting != reading { conversionTask?.cancel() }
        // Possible mistakes are looked for again once there are candidates.
        correctionTask?.cancel(); correctionTask = nil; correctionWaits = false
        pending = (reading, gate.invalidate(), live); pump()
    }
    /// What stands before the text to convert: a phrase of the same sentence, or
    /// the one confirmed last.
    private var precedingPhrase: String? {
        guard let phrases, phrases.focus > 0 else { return previous }
        return PhrasePair.context(phrases.phrases[phrases.focus - 1].key.surface)
    }
    private func pump() {
        guard !busy, let request = pending else { return }
        pending = nil; converting = request.reading
        conversionTask = Task { [weak self] in
            guard let self else { return }
            defer { conversionTask = nil; converting = nil; if suggesting && !canSuggest { panel.hide() }; pump(); onActivityChanged?() }
            guard let store else {
                if current(request.revision, live: request.live), !request.live { candidates = []; message = "ルールを読み込めません。Enterで読みを確定"; render() }
                return
            }
            do {
                // Without suggestions there is nothing to show for other readings.
                if request.live, !canSuggest, liveConversion() == .learned,
                   try await store.snapshot().limited(to: personal).limited(by: conversionOptions).settledChoice(for: request.reading) == nil { return }
                let service = ConversionService(engine: engine, store: store, privacy: requestPrivacy, clock: clock, addresses: addresses, loanwords: loanwords, personal: personal, options: conversionOptions)
                if !request.live, let rest = phrases?.undivided, phrases?.isLast == true {
                    // The focus moved on before the rest had been divided.
                    let following = try? await service.convert(rest.reading).candidates.first
                    guard current(request.revision), phrases?.undivided == rest else { return }
                    phrases?.divide(into: following); showPhrase(); return
                }
                let typed = typedLetters(for: request.reading)
                var context = precedingPhrase
                if context != nil, try await !store.learns(from: currentClient?.applicationIdentifier) { context = nil; self.previous = nil }
                let result = try await service.convert(request.reading, typed: typed, after: context)
                guard current(request.revision, live: request.live) else { return }
                let policy = try await service.policy()
                // policy() suspends too: focus/edit may change during this await.
                guard current(request.revision, live: request.live) else { return }
                guard policy.revision == result.policyRevision else { requestConversion(live: request.live, reading: request.reading); return }
                if request.live {
                    // Letters are only ever chosen, however often that has been.
                    if liveConversion() == .always {
                        liveCandidate = canPreview ? result.candidates.first { $0.key.surface != typed && !policy.hidesWhileTyping($0.key) } : nil
                        if let client = currentClient { updateMarked(client) }
                    } else if let first = result.candidates.first, first.key.surface != typed, policy.settledChoice(for: request.reading) == first.key {
                        previewAfterPause(first, revision: request.revision)
                    }
                    if canSuggest, request.reading == composer.committedText {
                        let all = corrected(result.candidates, reading: request.reading, policy: policy)
                        asked = (request.reading, all); selected = 0
                        // What the engine doubts is left out until conversion is asked for.
                        candidates = ConversionService.suggestions(all.filter { !policy.hidesWhileTyping($0.key) }, snapshot: policy)
                        // Only what is hidden here: nothing at all still shows, as it did.
                        if candidates.isEmpty, !all.isEmpty { if suggesting { activity = .editing }; panel.hide() } else { activity = .suggesting; render() }
                        seekCorrections(for: request.reading, waiting: true)
                    }
                    return
                }
                if phrases != nil {
                    try await present(result, policy: policy, service: service, revision: request.revision); return
                }
                let chosen = candidates.indices.contains(selected) ? candidates[selected].id : nil
                asked = nil
                candidates = bracketed(corrected(result.candidates, reading: request.reading, policy: policy), reading: request.reading)
                // The text as it was stays first, whatever its usual place is.
                if let original = reconversion.flatMap({ Self.original($0.text, reading: request.reading) }), !policy.isBlocked(original.key) {
                    let known = candidates.first { $0.key == original.key }
                    candidates.removeAll { $0.key == original.key }; candidates.insert(known ?? original, at: 0)
                }
                selected = chosen.flatMap { id in candidates.firstIndex { $0.id == id } } ?? 0
                render(); seekCorrections(for: request.reading)
            } catch {
                if !(error is CancellationError) { report(.conversion, error) }
                guard current(request.revision, live: request.live) else { return }
                if request.live { liveCandidate = nil; if let client = currentClient { updateMarked(client) }; return }
                if phrases == nil { candidates = []; message = "変換できません。Enterで読みを確定" }
                else { message = "この文節の候補を読み込めません" }
                render()
            }
        }
    }
    private func corrected(_ list: [Candidate], reading: String, policy: PolicySnapshot) -> [Candidate] {
        guard correctsMistakes(), reconversion == nil, let corrections, corrections.reading == reading else { return list }
        return ConversionService.adding(corrections.found, to: list, snapshot: policy)
    }
    /// Look for what may have been meant once the ordinary candidates are shown,
    /// so that they never wait for it. While typing, only after a pause.
    private func seekCorrections(for reading: String, waiting: Bool = false) {
        guard correctsMistakes(), let store, reconversion == nil, phrases == nil, corrections?.reading != reading,
              !protected, !composer.isLatin else { return }
        func shown() -> Bool { (selecting || suggesting) && phrases == nil && composer.committedText == reading }
        guard shown() else { return }
        correctionTask?.cancel(); correctionWaits = waiting
        let typed = typedLetters(for: reading), editor = composer
        correctionTask = Task { [weak self] in
            guard let self else { return }
            defer { if !Task.isCancelled { correctionTask = nil } }
            if waiting {
                do { try await Task.sleep(for: liveDelay * 3) } catch { return }
                correctionWaits = false
            }
            guard !Task.isCancelled, shown() else { return }
            let service = ConversionService(engine: engine, store: store, privacy: requestPrivacy, personal: personal, options: conversionOptions)
            // Without corrections the ordinary candidates still stand.
            guard let found = try? await service.corrections(of: reading, among: Misreading.corrections(of: reading, typed: typed) { editor.spelled($0) }),
                  let policy = try? await store.snapshot() else { return }
            // The field may have become protected meanwhile, which nobody has noticed yet.
            noticeProtection()
            guard !Task.isCancelled, shown() else { return }
            corrections = (reading, found)
            guard !found.isEmpty, !candidates.isEmpty, !ruleChangePending, confirmationToken == nil else { return }
            candidates = ConversionService.adding(found, to: candidates, after: selected, snapshot: policy)
            if suggesting, let all = asked, all.reading == reading { asked?.candidates = ConversionService.adding(found, to: all.candidates, snapshot: policy) }
            render()
        }
    }
    private func render() {
        noticeProtection()
        guard (selecting || suggesting), active else { panel.hide(); return }
        if suggesting, !canSuggest { panel.hide(); return }
        panel.setSuggestionMode(suggesting)
        panel.setShortcuts(shortcutSettings()); panel.setPrivate(isPrivateInput)
        if selecting, let client = currentClient { updateMarked(client) }
        panel.setUndoAvailable(ruleUndoRevision != nil && !ruleChangePending)
        panel.setPhrases(shownPhrases?.texts ?? [], focus: shownPhrases?.focus)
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
        let revision = outdate(), token = UUID(), source = composer.committedText
        let app = client.applicationIdentifier, secure = protected || isPrivateInput
        liveTask?.cancel(); liveTask = nil; pending = nil
        confirmationToken = token
        perform { session in
            defer { if session.confirmationToken == token { session.confirmationToken = nil } }
            do {
                let policy = try await store.snapshot()
                guard !session.noticeProtection(), session.active, !session.selecting, session.gate.accepts(revision),
                    session.confirmationToken == token, session.liveText == text else { return }
                if policy.isBlocked(candidate.key) {
                    session.leaveSelection(); session.updateMarked(client); session.scheduleLive(); return
                }
                let state = session.confirmable(client), whole = source == candidate.key.reading
                let units = candidate.phrases.count > 1 ? candidate.phrases : [candidate.key], pairs = session.pairs(units) { _ in false }
                session.reset()
                session.insert(text, confirming: state, learning: whole ? [candidate.key] : [], client: client)
                session.previous = whole && !secure ? units.last.flatMap { PhrasePair.context($0.surface) } : nil
                if whole { await session.learn(candidate.key, pairs: pairs, application: app, secure: secure) }
            } catch {
                guard session.gate.accepts(revision) else { return }
                session.leaveSelection(); session.updateMarked(client)
            }
        }
    }
    /// What to learn from confirming `phrases`: the corrected ones, and the whole
    /// reading when all of it was confirmed at once.
    private func confirmations(_ confirmed: [PhraseSelection.Phrase], whole: PhraseSelection?) -> [(CandidateKey, [CandidateKey])] {
        var result: [(CandidateKey, [CandidateKey])] = []
        if let whole, whole.origin != nil, !confirmed.contains(where: \.key.isMomentary), let key = try? CandidateKey(reading: whole.reading, surface: whole.text) { result.append((key, [])) }
        if confirmed.count > 1 || whole?.origin == nil {
            result += confirmed.filter(\.corrected).map { ($0.key, $0.passedOver) }
        }
        return result
    }
    private func confirmCandidate(_ client: any SessionClient, deletingLastCharacter: Bool = false, onlyThroughFocus: Bool = false) {
        guard !ruleChangePending else { return }
        guard candidates.indices.contains(selected), let store else { commitLiteral(client); return }
        guard confirmationToken == nil else { return }
        guard panel.selectionMatches(selected) else { render(); return }
        let candidate = candidates[selected], revision = gate.revision, token = UUID()
        let app = client.applicationIdentifier, secure = protected || isPrivateInput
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
                if onlyThroughFocus, let confirmed = session.phrases?.removeConfirmed() {
                    let learned = session.confirmations(confirmed, whole: nil)
                    let pairs = session.pairs(confirmed.map(\.key)) { confirmed[$0].corrected }
                    let queued = session.continuationInput ?? []
                    session.confirmationToken = nil; session.continuationInput = nil; session.reconversion = nil
                    session.composer.removeFirst(confirmed.map(\.key.reading.count).reduce(0, +))
                    client.insertText(confirmed.map(\.key.surface).joined())
                    session.noteWritten(confirmed.map(\.key.surface).joined(), client: client)
                    session.previous = secure ? nil : confirmed.last.flatMap { PhrasePair.context($0.key.surface) }
                    session.showPhrase()
                    for event in queued { _ = session.handle(event, client: client) }
                    for (index, (key, passedOver)) in learned.enumerated() { await session.learn(key, passedOver: passedOver, pairs: index == 0 ? pairs : [], application: app, secure: secure) }
                    return
                }
                let queued = session.continuationInput ?? []
                let text = session.chosenText ?? candidate.key.surface
                // Leaving the text as it was says nothing about it.
                let unchanged = session.reconversion?.text == text
                // A fix is not a spelling of the reading: nothing is learned from it.
                let learned = unchanged || session.proofreading != nil ? [] : session.phrases.map { session.confirmations($0.phrases, whole: $0) } ?? [(candidate.corrected ?? candidate.key, session.passedOver())]
                let units = session.chosenUnits, picked = session.selected > 0, corrected = session.phrases?.phrases.map(\.corrected)
                let pairs = session.pairs(units) { corrected?[$0] ?? picked }
                if !deletingLastCharacter { session.panel.finish() }
                let state = deletingLastCharacter ? nil : session.confirmable(client)
                session.reset()
                session.insert(deletingLastCharacter ? String(text.dropLast()) : text, confirming: state, learning: learned.map(\.0), client: client)
                session.previous = deletingLastCharacter || secure ? nil : units.last.flatMap { PhrasePair.context($0.surface) }
                for event in queued { _ = session.handle(event, client: client) }
                // insertText has no acknowledgement in IMK; this is its API boundary.
                if !deletingLastCharacter {
                    for (index, (key, passedOver)) in learned.enumerated() { await session.learn(key, passedOver: passedOver, pairs: index == 0 ? pairs : [], application: app, secure: secure) }
                }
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
    private func learn(_ key: CandidateKey, passedOver: [CandidateKey] = [], pairs: [PhrasePair] = [], application: String?, secure: Bool) async {
        guard !key.isMomentary else { return }
        // Asked again here: a protected field may have come up since.
        do { try await store?.recordConfirmation(key, passedOver: passedOver, pairs: pairs, application: application, secure: secure || protection.isSecureNow || protection.isPrivateNow) }
        catch { report(.learningRecord, error) }
    }
    /// Only what was offered above the choice counts as passed over: words below
    /// it may never have been seen. A picture, the typed letters or the English
    /// spelling are an extra, not a correction: 「make」 says nothing against 「負け」.
    private func passedOver() -> [CandidateKey] {
        guard candidates.indices.contains(selected) else { return [] }
        let chosen = candidates[selected].key, typed = typedLetters(for: chosen.reading)
        let english = loanwords?.spellings(reading: chosen.reading) ?? []
        func extra(_ key: CandidateKey) -> Bool { key.surface.isPicture || key.surface == typed || english.contains(key.surface) }
        // After a slip, the words above belong to a reading that was not meant.
        guard !extra(chosen), candidates[selected].corrected == nil else { return [] }
        return candidates.prefix(min(selected, 8)).filter { $0.corrected == nil }.map(\.key).filter { !extra($0) }
    }
    /// Show the text being converted with the fixes that the proofreader offers,
    /// the text itself first. Nothing changes until one is chosen and confirmed.
    private func proofread() {
        guard selecting, proofreading == nil, !ruleChangePending, confirmationToken == nil, composer.command == nil,
              candidates.indices.contains(selected), let text = chosenText else { return }
        guard proofreadsEverywhere() else { message = "校正は設定でオンにできます"; render(); return }
        guard !protected else { message = "保護された入力欄では校正しません"; render(); return }
        let found = Proofreader.suggestions(in: text), reading = composer.committedText
        func candidate(_ surface: String, _ detail: String) -> Candidate? {
            (try? CandidateKey(reading: reading, surface: surface)).map { Candidate(key: $0, span: TextSpan(count: $0.reading.count), engineRank: 0, detail: detail) }
        }
        var list = candidate(text, "そのまま").map { [$0] } ?? []
        for suggestion in found {
            let fixed = suggestion.applied(to: text)
            if !list.contains(where: { $0.key.surface == fixed }), let fix = candidate(fixed, suggestion.reason) { list.append(fix) }
        }
        let all = Proofreader.applying(found, to: text)
        if list.count > 2, !list.contains(where: { $0.key.surface == all }), let fix = candidate(all, "すべて直す") { list.append(fix) }
        guard list.count > 1 else { message = "校正の候補はありません"; render(); return }
        // What the engine still answers belongs to the candidates from before.
        outdate(); pending = nil
        correctionTask?.cancel(); correctionTask = nil; correctionWaits = false
        proofreading = (candidates, selected, phrases)
        phrases = nil; candidates = list; selected = 0
        message = "校正の候補です。Escで戻ります"; render()
    }
    private func endProofreading() {
        guard let origin = proofreading else { return }
        outdate(); pending = nil; confirmationToken = nil; proofreading = nil
        candidates = origin.candidates; selected = origin.selected; phrases = origin.phrases; message = nil; render()
    }
    private func changeRule(_ kind: RuleKind) {
        guard active, selecting, !ruleChangePending, candidates.indices.contains(selected), panel.selectionMatches(selected), let store else { return }
        guard candidates[selected].snippet == nil else { return }
        guard proofreading == nil else { message = "校正の候補にはルールを付けません"; render(); return }
        // A rule keeps the word.
        guard !noticeProtection() else { message = "保護された入力欄ではルールを保存しません"; render(); return }
        guard !isPrivateInput else { message = "プライベート入力中はルールを保存しません"; render(); return }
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
                if kind == .block {
                    // Excluding one after another goes down the list: the rest stay
                    // where they are, and what takes the excluded place is selected.
                    let position = session.candidates.firstIndex { $0.key == key } ?? session.selected
                    session.candidates.removeAll { snapshot.isBlocked($0.key) }
                    session.selected = min(position, max(0, session.candidates.count - 1))
                } else {
                    // Any other rule moves its candidate, and the selection follows it.
                    session.candidates = RankingPolicy.rank(session.candidates, snapshot: snapshot)
                    session.selected = session.candidates.firstIndex { $0.key == key } ?? 0
                }
                if kind == .block, !session.candidates.isEmpty { session.chooseForPhrase() }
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
    package func waitForIdle() async {
        while liveTask != nil || conversionTask != nil || correctionTask != nil || !actions.isEmpty {
            let live = liveTask, correction = correctionTask
            await live?.value; await correction?.value
            let conversion = conversionTask, running = Array(actions.values)
            await conversion?.value
            for action in running { await action.value }
        }
        await forgetting?.value
    }
}
