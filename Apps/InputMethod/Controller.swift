import AppKit
import InputMethodKit
import Carbon
import Domain
import Session

// IMK callbacks execute on the main thread but lack actor annotations.
private struct MainThreadValue<T>: @unchecked Sendable { let value: T }

@MainActor private final class IMKClient: SessionClient {
    let value: any IMKTextInput
    init(_ value: any IMKTextInput) { self.value = value }
    var applicationIdentifier: String? { value.bundleIdentifier() }
    var secureInput: Bool { IsSecureEventInputEnabled() }
    var caret: CGRect? {
        ClientCaret.read { index, rect in
            _ = value.attributes(forCharacterIndex: index, lineHeightRectangle: &rect)
        }
    }
    func setMarkedText(_ text: String, cursorUTF16: Int) {
        value.setMarkedText(text, selectionRange: NSRange(location: cursorUTF16, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
    }
    func insertText(_ text: String) { value.insertText(text, replacementRange: NSRange(location: NSNotFound, length: 0)) }
}

@MainActor private final class IMKCandidatePresenter: CandidatePresenting {
    private let panel = CandidatePanel()
    var clientProvider: (() -> (any IMKTextInput)?)?
    var cursorProvider: (() -> Int)?
    var markedTextProvider: (() -> String)?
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
    init() { panel.onHelp = { Runtime.shared.showSettings(section: .privacy) } }
    func setSuggestionMode(_ suggesting: Bool) { panel.setSuggestionMode(suggesting) }
    func setUndoAvailable(_ available: Bool) { panel.setUndoAvailable(available) }
    func setShortcuts(_ value: CandidateShortcuts) { panel.setShortcuts(value) }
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
        if AccessibleCaret.isGranted {
            positionTask = Task { @MainActor [weak self] in
                while !Task.isCancelled {
                    do { try await Task.sleep(for: .milliseconds(120)) } catch { return }
                    guard let self, !Task.isCancelled else { return }
                    if self.anchor == nil {
                        self.anchor = AccessibleCaret.capture(
                            bundleIdentifier: bundleID, reading: anchorText, cursorUTF16: cursor)
                    }
                    if let anchor = self.anchor { self.panel.updateCaret(anchor.currentRect()) }
                }
            }
        }
    }
    func hide() {
        positionTask?.cancel(); positionTask = nil; anchor = nil; anchorReading = ""; anchorBundle = nil; panel.hide()
    }
    func selectionMatches(_ index: Int) -> Bool { panel.selectionMatches(index) }
    func selectLineIndex(_ line: Int) -> Int? { panel.selectLineIndex(line) }
    func scrollPage(_ delta: Int) { panel.scrollPage(delta) }
    func toggleLayout() { panel.toggleLayout() }
}

@MainActor @objc(OreoreInputController) final class OreoreInputController: IMKInputController, @unchecked Sendable {
    private let session: InputSession
    private let candidatePresenter: IMKCandidatePresenter
    private nonisolated let diagnosticSession = UUID().uuidString
    private var reportedEventPath = false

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
            presenter.clientProvider = { [weak self] in self?.client() as? any IMKTextInput }
            presenter.markedTextProvider = { [weak self] in self?.session.markedText ?? "" }
            presenter.cursorProvider = { [weak self] in self?.session.markedCursorUTF16 ?? 0 }
        }
        IMKDiagnostics.trace("controller.end", session: diagnosticSession)
    }
    nonisolated override func activateServer(_ sender: Any!) {
        IMKDiagnostics.trace("activate.begin", session: diagnosticSession)
        super.activateServer(sender)
        let argument = MainThreadValue(value: sender)
        MainActor.assumeIsolated {
            let client = argument.value as? any IMKTextInput
            AccessibleCaret.lastClientBundleIdentifier = client?.bundleIdentifier()
            client?.overrideKeyboard(withKeyboardNamed: "com.apple.keylayout.ABC")
            session.activate(client.map(IMKClient.init)); reportedEventPath = false
        }
        IMKDiagnostics.trace("activate.end", session: diagnosticSession)
    }
    nonisolated override func setValue(_ value: Any!, forTag tag: Int, client sender: Any!) {
        super.setValue(value, forTag: tag, client: sender)
    }
    nonisolated override func deactivateServer(_ sender: Any!) {
        MainActor.assumeIsolated { session.deactivate() }
        super.deactivateServer(sender)
        IMKDiagnostics.trace("deactivate.end", session: diagnosticSession)
    }
    nonisolated override func commitComposition(_ sender: Any!) {
        MainActor.assumeIsolated { session.commitComposition() }
    }
    nonisolated override func modes(_ sender: Any!) -> [AnyHashable: Any]! { super.modes(sender) }
    nonisolated override func hidePalettes() { MainActor.assumeIsolated { session.hidePalettes() } }
    nonisolated override func menu() -> NSMenu! {
        MainActor.assumeIsolated {
            let menu = NSMenu()
            menu.addItem(withTitle: "OreoreIME 設定…", action: #selector(openSettings(_:)), keyEquivalent: "").target = self
            return MainThreadValue(value: menu)
        }.value
    }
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
            return session.handle(InputKey(event.keyCode, text: event.characters, modifiers: modifiers, isKeyDown: event.type == .keyDown), client: IMKClient(client))
        }
    }
}
