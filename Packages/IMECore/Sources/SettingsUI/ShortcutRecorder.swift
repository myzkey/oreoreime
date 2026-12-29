import AppKit
import SwiftUI
import Domain

// Records only while this control is the key window's first responder.
// No event monitor, input tap, Accessibility grant, or global hotkey is used.
@MainActor final class ShortcutRecordButton: NSButton {
    var shortcut: CandidateShortcut?
    private var placeholder = ""
    private var idleTitle: String { shortcut?.display ?? placeholder }
    var onRecord: ((CandidateShortcut) -> Void)?
    var onBegin: (() -> Void)?
    private var recording = false
    override var acceptsFirstResponder: Bool { true }
    override func accessibilityValue() -> Any? { title }
    init() {
        super.init(frame: .zero)
        bezelStyle = .rounded; setButtonType(.momentaryPushIn)
        font = .monospacedSystemFont(ofSize: 12, weight: .medium)
        target = self; action = #selector(beginRecording)
        setAccessibilityElement(true); setAccessibilityRole(.button)
        setContentHuggingPriority(.required, for: .horizontal)
    }
    required init?(coder: NSCoder) { nil }
    func configure(_ value: CandidateShortcut?, placeholder: String = "") {
        shortcut = value; self.placeholder = placeholder
        if !recording { title = idleTitle }
        toolTip = "クリックして新しいキーを押します。Escでキャンセルできます。"
    }
    @objc private func beginRecording() {
        guard let window, window.makeFirstResponder(self) else { return }
        recording = true; title = "キーを入力…"; onBegin?()
    }
    private func cancel() { recording = false; title = idleTitle }
    override func resignFirstResponder() -> Bool { cancel(); return super.resignFirstResponder() }
    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window == nil { cancel() }
        NotificationCenter.default.removeObserver(self, name: NSWindow.didResignKeyNotification, object: nil)
        if let window { NotificationCenter.default.addObserver(self, selector: #selector(windowLostKey), name: NSWindow.didResignKeyNotification, object: window) }
    }
    @objc private func windowLostKey() { cancel() }
    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard recording, window?.isKeyWindow == true else { return super.performKeyEquivalent(with: event) }
        keyDown(with: event); return true
    }
    override func keyDown(with event: NSEvent) {
        guard recording, window?.isKeyWindow == true, window?.firstResponder === self else { super.keyDown(with: event); return }
        if event.keyCode == 53 { cancel(); return }
        if event.keyCode == 48 { cancel(); window?.selectNextKeyView(self); return }
        var modifiers: ShortcutModifiers = []
        if event.modifierFlags.contains(.control) { modifiers.insert(.control) }
        if event.modifierFlags.contains(.option) { modifiers.insert(.option) }
        if event.modifierFlags.contains(.command) { modifiers.insert(.command) }
        if event.modifierFlags.contains(.shift) { modifiers.insert(.shift) }
        let value = CandidateShortcut(code: event.keyCode, modifiers: modifiers)
        cancel(); onRecord?(value)
    }
}

struct ShortcutRecorder: NSViewRepresentable {
    let label: String
    let identifier: String
    let value: CandidateShortcut?
    var placeholder = ""
    let onBegin: () -> Void
    let onRecord: (CandidateShortcut) -> Void
    func makeNSView(context: Context) -> ShortcutRecordButton { ShortcutRecordButton() }
    func updateNSView(_ button: ShortcutRecordButton, context: Context) {
        button.configure(value, placeholder: placeholder); button.onBegin = onBegin; button.onRecord = onRecord
        button.setAccessibilityLabel(label + "のショートカット")
        button.setAccessibilityIdentifier(identifier)
    }
}
