import AppKit
import Carbon

/// Types into its own window and measures when the installed input method answers.
/// Only its own text is typed, and only while its own window has the keyboard.
@MainActor final class ProbeTextView: NSTextView {
    var changed: (() -> Void)?
    override func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        super.setMarkedText(string, selectedRange: selectedRange, replacementRange: replacementRange); changed?()
    }
    override func insertText(_ string: Any, replacementRange: NSRange) {
        super.insertText(string, replacementRange: replacementRange); changed?()
    }
}
@MainActor func pump(_ seconds: TimeInterval, until done: () -> Bool) -> Bool {
    let end = ProcessInfo.processInfo.systemUptime + seconds
    while !done() {
        guard ProcessInfo.processInfo.systemUptime < end else { return false }
        if let event = NSApp.nextEvent(matching: .any, until: Date().addingTimeInterval(0.001), inMode: .default, dequeue: true) { NSApp.sendEvent(event) }
    }
    return true
}
@MainActor func panelIsShown() -> Bool {
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
    return windows.contains { ($0[kCGWindowOwnerName as String] as? String) == "OreoreIME" && ($0[kCGWindowAlpha as String] as? Double ?? 0) > 0 }
}
let app = NSApplication.shared
app.setActivationPolicy(.regular)
let source = TISCopyCurrentKeyboardInputSource().takeRetainedValue()
let sourceID = Unmanaged<CFString>.fromOpaque(TISGetInputSourceProperty(source, kTISPropertyInputSourceID)).takeUnretainedValue() as String
guard sourceID == "io.github.myzkey.inputmethod.oreoreime.Japanese" else { print("Select OreoreIME (hiragana) first"); exit(2) }
guard CGPreflightPostEventAccess() else { print("The terminal needs the Accessibility permission to type"); exit(2) }
let window = NSWindow(contentRect: NSRect(x: 200, y: 400, width: 500, height: 160), styleMask: [.titled], backing: .buffered, defer: false)
window.title = "OreoreIME latency"
let field = ProbeTextView(frame: NSRect(x: 0, y: 0, width: 500, height: 160)); window.contentView = field
window.makeKeyAndOrderFront(nil); window.makeFirstResponder(field); app.activate()
var focused: Bool { app.isActive && window.isKeyWindow && NSWorkspace.shared.frontmostApplication?.processIdentifier == getpid() }
guard pump(3, until: { focused }) else { print("The window did not become active"); exit(2) }
_ = pump(0.5) { false }

var times: [String: [Double]] = [:], missed = 0
@MainActor func press(_ key: CGKeyCode, _ kind: String, until done: @escaping () -> Bool) {
    guard focused else { print("Stopped: another window is active"); exit(2) }
    let start = ProcessInfo.processInfo.systemUptime
    CGEvent(keyboardEventSource: nil, virtualKey: key, keyDown: true)?.post(tap: .cghidEventTap)
    CGEvent(keyboardEventSource: nil, virtualKey: key, keyDown: false)?.post(tap: .cghidEventTap)
    if pump(2, until: done) { times[kind, default: []].append((ProcessInfo.processInfo.systemUptime - start) * 1000) } else { missed += 1 }
}
let keys: [CGKeyCode] = [1, 31, 1, 4, 34, 40, 34]  // s o s h i k i
for _ in 0..<20 {
    field.string = ""
    for (index, key) in keys.enumerated() {
        var answered = false; field.changed = { answered = true }
        press(key, "key-to-text") { answered }
        if index == 1 {
            let start = ProcessInfo.processInfo.systemUptime
            if pump(1, until: panelIsShown) { times["key-to-panel", default: []].append((ProcessInfo.processInfo.systemUptime - start) * 1000) }
        }
        _ = pump(0.04) { false }
    }
    let kana = field.string
    press(49, "space-to-conversion") { field.string != kana }
    press(36, "return-to-confirmed") { !field.hasMarkedText() }
    _ = pump(0.15) { !panelIsShown() }
}
field.changed = nil
var report: [String: [String: Double]] = [:]
for (kind, values) in times {
    let sorted = values.sorted()
    func at(_ share: Double) -> Double { sorted[max(0, Int(ceil(Double(sorted.count) * share)) - 1)] }
    report[kind] = ["samples": Double(sorted.count), "p50": at(0.5), "p95": at(0.95), "p99": at(0.99), "max": sorted.last!]
    print("\(kind): p50 \(String(format: "%.1f", at(0.5))) p95 \(String(format: "%.1f", at(0.95))) max \(String(format: "%.1f", sorted.last!)) ms n=\(sorted.count)")
}
print("No answer: \(missed)")
try JSONSerialization.data(withJSONObject: ["milliseconds": report, "missed": missed, "os": ProcessInfo.processInfo.operatingSystemVersionString], options: [.prettyPrinted, .sortedKeys]).write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
exit(missed == 0 ? 0 : 1)
