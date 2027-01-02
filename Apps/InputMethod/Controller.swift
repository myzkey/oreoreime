import AppKit
import InputMethodKit
import Carbon
import Domain
import Session

// IMK callbacks execute on the main thread but lack actor annotations.
private struct MainThreadValue<T>: @unchecked Sendable { let value: T }

private final class ModeObservation: @unchecked Sendable {
    let token: any NSObjectProtocol
    init(_ token: any NSObjectProtocol) { self.token = token }
    deinit { DistributedNotificationCenter.default().removeObserver(token) }
}

@MainActor private final class IMKClient: SessionClient {
    let value: any IMKTextInput
    init(_ value: any IMKTextInput) { self.value = value }
    var applicationIdentifier: String? { value.bundleIdentifier() }
    var secureInput: Bool { SecureInput.isEnabled }
    var caret: CGRect? {
        ClientCaret.read { index, rect in
            _ = value.attributes(forCharacterIndex: index, lineHeightRectangle: &rect)
        }
    }
    func setMarkedText(_ text: String, cursorUTF16: Int) {
        IMKDiagnostics.clientAction("client.marked", count: text.utf16.count)
        value.setMarkedText(text, selectionRange: NSRange(location: cursorUTF16, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
    }
    var selectedRange: NSRange? { known(value.selectedRange()) }
    var markedRange: NSRange? { known(value.markedRange()) }
    private func known(_ range: NSRange) -> NSRange? { range.location == NSNotFound || range.location < 0 ? nil : range }
    /// Only as much as the session asks for, and nothing once a field is protected.
    func text(in range: NSRange) -> String? {
        guard !secureInput, ClientText.allows(range) else { return nil }
        return value.attributedSubstring(from: range)?.string
    }
    /// Both sides of the composition, each within what `text(in:)` allows. A side
    /// asked for with 0 is not read.
    func surroundingText(beforeUTF16: Int, afterUTF16: Int) -> SurroundingText? {
        guard !secureInput, let anchor = markedRange ?? selectedRange else { return nil }
        let length = value.length(), end = NSMaxRange(anchor)
        guard end <= length else { return nil }
        let first = max(0, anchor.location - max(0, beforeUTF16)), last = min(length, end + max(0, afterUTF16))
        func read(_ from: Int, _ to: Int) -> String? { from == to ? "" : text(in: NSRange(location: from, length: to - from)) }
        guard let before = read(first, anchor.location), let after = read(end, last) else { return nil }
        return SurroundingText(before: before, after: after, beforeIsCut: first > 0, afterIsCut: last < length)
    }
    func replace(_ range: NSRange, withMarkedText text: String, cursorUTF16: Int) {
        IMKDiagnostics.clientAction("client.marked", count: text.utf16.count)
        value.setMarkedText(text, selectionRange: NSRange(location: cursorUTF16, length: 0), replacementRange: range)
    }
    func setMarkedText(_ text: String, phrases: [NSRange], focus: Int?) {
        IMKDiagnostics.clientAction("client.marked", count: text.utf16.count)
        let marked = NSMutableAttributedString(string: text)
        // The attributes travel to another process, so no colour may depend on this one.
        let accent = NSColor.controlAccentColor.usingColorSpace(.sRGB) ?? NSColor(srgbRed: 0, green: 0.48, blue: 1, alpha: 1)
        for (index, range) in phrases.enumerated() {
            // Without a colour the underline is black, even on a dark background.
            marked.addAttributes([
                .underlineStyle: (index == focus ? NSUnderlineStyle.thick : .single).rawValue,
                // Alternating colours keep neighbours apart while none is chosen.
                .underlineColor: index == focus || focus == nil && index.isMultiple(of: 2) ? accent : NSColor(srgbRed: 0.5, green: 0.5, blue: 0.5, alpha: 1),
                .markedClauseSegment: index
            ], range: range)
        }
        if let focus { marked.addAttribute(.backgroundColor, value: accent.withAlphaComponent(0.35), range: phrases[focus]) }
        // Clients that ignore the colour still draw the phrase as selected.
        value.setMarkedText(marked, selectionRange: focus.map { phrases[$0] } ?? NSRange(location: text.utf16.count, length: 0),
            replacementRange: NSRange(location: NSNotFound, length: 0))
    }
    func insertText(_ text: String) {
        IMKDiagnostics.clientAction("client.insert", count: text.utf16.count)
        value.insertText(text, replacementRange: NSRange(location: NSNotFound, length: 0))
    }
}

@MainActor private final class IMKCandidatePresenter: CandidatePresenting {
    private let panel = CandidatePanel()
    var clientProvider: (() -> (any IMKTextInput)?)?
    var cursorProvider: (() -> Int)?
    var markedTextProvider: (() -> String)?
    var onProtectionChange: (() -> Void)?
    private var positionTask: Task<Void, Never>?
    private var anchor: AccessibleCaret.Anchor?
    private var anchorReading = ""
    private var anchorCursor = 0
    private var anchorBundle: String?
    var onChoose: ((Int) -> Void)? {
        get { panel.onChoose }
        set { panel.onChoose = newValue }
    }
    var onPage: ((Int) -> Void)? {
        get { panel.onPage }
        set { panel.onPage = newValue }
    }
    var onRule: ((Candidate.ID, RuleKind) -> Void)? {
        get { panel.onRule }
        set { panel.onRule = newValue }
    }
    var onUndo: (() -> Void)? {
        get { panel.onUndo }
        set { panel.onUndo = newValue }
    }
    init() { panel.onHelp = { Runtime.shared.showSettings(section: .input) } }
    func setSuggestionMode(_ suggesting: Bool) { panel.setSuggestionMode(suggesting) }
    func setPhrases(_ phrases: [String], focus: Int?) { panel.setPhrases(phrases, focus: focus) }
    func setUndoAvailable(_ available: Bool) { panel.setUndoAvailable(available) }
    func setShortcuts(_ value: CandidateShortcuts) { panel.setShortcuts(value) }
    func setPrivate(_ value: Bool) { panel.setPrivate(value) }
    func show(candidates: [Candidate], selected: Int, reading: String, caret: CGRect?, message: String?) {
        let bundleID = clientProvider?()?.bundleIdentifier()
        let cursor = cursorProvider?() ?? reading.utf16.count
        let anchorText = markedTextProvider?() ?? reading
        if anchor == nil || anchorReading != anchorText || anchorCursor != cursor || anchorBundle != bundleID {
            anchor = AccessibleCaret.capture(bundleIdentifier: bundleID, reading: anchorText, cursorUTF16: cursor)
        }
        anchorReading = anchorText; anchorCursor = cursor; anchorBundle = bundleID
        panel.show(
            candidates: candidates, selected: selected, reading: reading, caret: anchor?.currentRect() ?? caret,
            message: message)
        positionTask?.cancel(); positionTask = nil
        let follows = AccessibleCaret.isGranted, protected = SecureInput.isEnabled
        // No key or notification says that a field became protected.
        if follows || !protected {
            var retries = ClientCaret.retries
            positionTask = Task { @MainActor [weak self] in
                while !Task.isCancelled {
                    do { try await Task.sleep(for: .milliseconds(120)) } catch { return }
                    guard let self, !Task.isCancelled else { return }
                    if !protected, SecureInput.isEnabled { self.onProtectionChange?(); return }
                    guard follows else { continue }
                    if self.anchor == nil {
                        guard retries > 0 else { if protected { return }; continue }
                        retries -= 1
                        self.anchor = AccessibleCaret.capture(
                            bundleIdentifier: bundleID, reading: anchorText, cursorUTF16: cursor)
                    }
                    if let anchor = self.anchor { self.panel.updateCaret(anchor.currentRect()) }
                }
            }
        }
    }
    func hide() { forgetPosition(); panel.hide() }
    func finish() { forgetPosition(); panel.finish() }
    private func forgetPosition() {
        positionTask?.cancel(); positionTask = nil; anchor = nil; anchorReading = ""; anchorBundle = nil
    }
    func selectionMatches(_ index: Int) -> Bool { panel.selectionMatches(index) }
    func selectLineIndex(_ line: Int) -> Int? { panel.selectLineIndex(line) }
    func scrollPage(_ delta: Int) { panel.scrollPage(delta) }
}

@MainActor @objc(OreoreInputController) final class OreoreInputController: IMKInputController, @unchecked Sendable {
    private let session: InputSession
    private let candidatePresenter: IMKCandidatePresenter
    private nonisolated let diagnosticSession = UUID().uuidString
    private var reportedEventPath = false
    private var modeObservation: ModeObservation?
    /// Decides how the session, the client's mode and the shown mode stay in
    /// step; this controller only forwards what IMK says.
    private var modeCoordinator: ModeCoordinator!
    private var activationEpoch: UInt64 = 0
    deinit {
        let owner = diagnosticSession
        IMKDiagnostics.trace("controller.released", session: owner)
        Task { @MainActor in Runtime.shared.inputModes.forget(owner: owner) }
    }

    override init!(server: IMKServer!, delegate: Any!, client inputClient: Any!) {
        guard let server else { return nil }
        IMKDiagnostics.trace("controller.begin")
        let presenter = MainActor.assumeIsolated { IMKCandidatePresenter() }
        candidatePresenter = presenter
        session = MainActor.assumeIsolated {
            Runtime.shared.makeInputSession(presenter: presenter)
        }
        super.init(server: server, delegate: delegate, client: inputClient)
        MainActor.assumeIsolated {
            let owner = diagnosticSession
            modeCoordinator = ModeCoordinator(session: session, synchronization: Runtime.shared.inputModes, owner: owner, host: ModeCoordinator.Host(
                isSecureInput: { SecureInput.isEnabled },
                hasClient: { [weak self] in self?.client() != nil },
                selectMode: { [weak self] mode in self?.client()?.selectMode(Self.identifier(mode)) },
                startingMode: { Runtime.shared.startingMode(for: $0, now: $1) },
                prepareEngine: { Runtime.shared.prepareEngine() },
                trace: { [weak self] phase, mode in self?.traceMode(phase, argument: mode.map(Self.identifier)) },
                event: { IMKDiagnostics.trace($0, session: owner) }))
            presenter.clientProvider = { [weak self] in self?.client() as? any IMKTextInput }
            presenter.onProtectionChange = { [weak self] in self?.session.protectionChanged() }
            presenter.markedTextProvider = { [weak self] in self?.session.markedText ?? "" }
            presenter.cursorProvider = { [weak self] in self?.session.markedCursorUTF16 ?? 0 }
            let activityChanged = session.onActivityChanged
            session.onActivityChanged = { [weak self] in
                activityChanged?()
                self?.modeCoordinator.sessionChanged()
            }
            modeObservation = ModeObservation(DistributedNotificationCenter.default().addObserver(
                forName: Notification.Name(kTISNotifySelectedKeyboardInputSourceChanged as String),
                object: nil, queue: .main) { [weak self] _ in
                    MainActor.assumeIsolated { self?.modeCoordinator.inputSourceChanged() }
                })
        }
        IMKDiagnostics.trace("controller.end", session: diagnosticSession)
    }
    private static func identifier(_ mode: InputModeIndicator) -> String { mode == .alphabetic ? IMKModeID.roman : IMKModeID.hiragana }
    nonisolated override func activateServer(_ sender: Any!) {
        IMKDiagnostics.trace("activate.begin", session: diagnosticSession)
        let argument = MainThreadValue(value: sender)
        MainActor.assumeIsolated {
            activationEpoch &+= 1
            if let client = argument.value as? any IMKTextInput { modeCoordinator.willActivate(client: clientIdentifier(client)) }
            traceMode("activate.before-super")
        }
        super.activateServer(sender)
        MainActor.assumeIsolated { traceMode("activate.after-super") }
        MainActor.assumeIsolated {
            let client = argument.value as? any IMKTextInput
            AccessibleCaret.lastClientBundleIdentifier = client?.bundleIdentifier()
            client?.overrideKeyboard(withKeyboardNamed: "com.apple.keylayout.ABC")
            reportedEventPath = false
            modeCoordinator.didActivate(client.map(IMKClient.init), application: client?.bundleIdentifier())
        }
        IMKDiagnostics.trace("activate.end", session: diagnosticSession)
    }
    private func clientIdentifier(_ client: any IMKTextInput) -> String {
        // uniqueClientIdentifierString wraps globallyUniqueString and is not a
        // stable token across calls. The IMK controller owns the input session;
        // the bundle check additionally rejects a proxy from another app.
        client.bundleIdentifier() ?? diagnosticSession
    }
    nonisolated override func setValue(_ value: Any!, forTag tag: Int, client sender: Any!) {
        IMKDiagnostics.trace("mode.set.begin", session: diagnosticSession)
        let modeValue = MainThreadValue(value: value as? String)
        MainActor.assumeIsolated { traceMode("mode.set.before-super", argument: modeValue.value) }
        super.setValue(value, forTag: tag, client: sender)
        let arguments = MainThreadValue(value: (value, sender))
        MainActor.assumeIsolated {
            traceMode("mode.set.after-super", argument: modeValue.value)
            guard tag == Int(kTextServiceInputModePropertyTag), let identifier = arguments.value.0 as? String,
                  identifier == IMKModeID.hiragana || identifier == IMKModeID.roman else { return }
            let indicator: InputModeIndicator = identifier == IMKModeID.roman ? .alphabetic : .hiragana
            guard let client = arguments.value.1 as? any IMKTextInput else { return }
            modeCoordinator.systemSetMode(indicator, client: clientIdentifier(client), sessionClient: IMKClient(client))
        }
    }
    nonisolated override func deactivateServer(_ sender: Any!) {
        MainActor.assumeIsolated { modeCoordinator.deactivate() }
        super.deactivateServer(sender)
        IMKDiagnostics.trace("deactivate.end", session: diagnosticSession)
    }
    nonisolated override func commitComposition(_ sender: Any!) {
        MainActor.assumeIsolated { modeCoordinator.commitComposition() }
    }
    nonisolated override func value(forTag tag: Int, client sender: Any!) -> Any! {
        let result = super.value(forTag: tag, client: sender)
        let modeValue = MainThreadValue(value: result as? String)
        MainActor.assumeIsolated { traceMode("mode.value", argument: modeValue.value) }
        return result
    }
    nonisolated override func modes(_ sender: Any!) -> [AnyHashable: Any]! {
        let result = super.modes(sender)
        IMKDiagnostics.trace("modes.queried", session: diagnosticSession)
        return result
    }
    private func traceMode(_ phase: StaticString, argument: String? = nil) {
        IMKDiagnostics.state(phase, controller: diagnosticSession, epoch: activationEpoch,
                             input: session, tracked: modeCoordinator.requested.map { Self.identifier($0.mode) },
                             reported: modeCoordinator.reportedMode.map(Self.identifier), argument: argument)
    }
    nonisolated override func hidePalettes() { MainActor.assumeIsolated { session.hidePalettes() } }
    nonisolated override func menu() -> NSMenu! {
        MainActor.assumeIsolated {
            let menu = NSMenu()
            // Kept flat: input menus do not reliably deliver actions from submenus.
            menu.autoenablesItems = false
            // What the application has of its own is changed in the settings.
            let profile = Runtime.shared.profile(for: self.client()?.bundleIdentifier()), own = "（このアプリの設定）"
            menu.addItem(withTitle: "ライブ変換" + (profile?.liveConversion == nil ? "" : own), action: nil, keyEquivalent: "").isEnabled = false
            let live = profile?.liveConversion ?? LiveConversionMode(preferences: .standard)
            for (title, mode, action) in [
                ("オフ", LiveConversionMode.off, #selector(liveConversionOff(_:))),
                ("学習した語だけ", .learned, #selector(liveConversionLearned(_:))),
                ("常に", .always, #selector(liveConversionAlways(_:)))
            ] {
                let item = menu.addItem(withTitle: title, action: action, keyEquivalent: "")
                item.target = self; item.indentationLevel = 1; item.state = mode == live ? .on : .off
                item.isEnabled = profile?.liveConversion == nil
            }
            menu.addItem(.separator())
            let suggestions = menu.addItem(withTitle: "入力中に候補を表示" + (profile?.suggestions == nil ? "" : own), action: #selector(toggleSuggestions(_:)), keyEquivalent: "")
            suggestions.target = self; suggestions.state = profile?.suggestions ?? InputPreference.automaticSuggestions.isOn ? .on : .off
            suggestions.isEnabled = profile?.suggestions == nil
            let privacy = PrivateInput(preferences: .standard)
            let chosen = !privacy.enabled && session.isPrivateInput
            let item = menu.addItem(withTitle: chosen ? "プライベート入力（このアプリでは常にオン）" : "プライベート入力", action: #selector(togglePrivateInput(_:)), keyEquivalent: "")
            item.target = self; item.state = privacy.enabled || chosen ? .on : .off; item.isEnabled = !chosen
            menu.addItem(.separator())
            menu.addItem(withTitle: "単語を登録…", action: #selector(openDictionary(_:)), keyEquivalent: "").target = self
            menu.addItem(withTitle: "OreoreIME 設定…", action: #selector(openSettings(_:)), keyEquivalent: "").target = self
            return MainThreadValue(value: menu)
        }.value
    }
    @objc private func liveConversionOff(_ sender: Any?) { choose(.off) }
    @objc private func liveConversionLearned(_ sender: Any?) { choose(.learned) }
    @objc private func liveConversionAlways(_ sender: Any?) { choose(.always) }
    private func choose(_ mode: LiveConversionMode) { UserDefaults.standard.set(mode.rawValue, forKey: LiveConversionMode.key) }
    @objc private func toggleSuggestions(_ sender: Any?) { InputPreference.automaticSuggestions.toggle() }
    @objc private func togglePrivateInput(_ sender: Any?) { Runtime.shared.togglePrivateInput() }
    @objc private func openDictionary(_ sender: Any?) { Runtime.shared.showSettings(section: .dictionary) }
    @objc private func openSettings(_ sender: Any?) { Runtime.shared.showSettings() }
    nonisolated override func handle(_ event: NSEvent!, client sender: Any!) -> Bool {
        let arguments = MainThreadValue(value: (event, sender))
        return MainActor.assumeIsolated {
            guard let event = arguments.value.0,
                  let client = arguments.value.1 as? any IMKTextInput else { return false }
            guard event.type == .keyDown else { return false }
            if !reportedEventPath {
                IMKDiagnostics.trace("eventPath.reached", session: diagnosticSession); reportedEventPath = true
            }
            var modifiers: KeyModifiers = []
            if event.modifierFlags.contains(.control) { modifiers.insert(.control) }
            if event.modifierFlags.contains(.option) { modifiers.insert(.option) }
            if event.modifierFlags.contains(.command) { modifiers.insert(.command) }
            if event.modifierFlags.contains(.shift) { modifiers.insert(.shift) }
            modeCoordinator.protectIfSecure(IMKClient(client))
            traceMode("handle.begin")
            let handled = session.handle(InputKey(event.keyCode, text: event.characters, modifiers: modifiers, isKeyDown: event.type == .keyDown), client: IMKClient(client))
            traceMode("handle.end")
            return handled
        }
    }
}
