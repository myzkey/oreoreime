import AppKit
import ApplicationServices

// Explicitly authorized native Accessibility diagnostic. Operates only the
// named TextEdit fixture and the system input menu; never records key events.
func attribute(_ element: AXUIElement, _ key: String) -> CFTypeRef? {
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(element, key as CFString, &value) == .success else { return nil }
    return value
}
func children(_ element: AXUIElement) -> [AXUIElement] {
    attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? []
}
func actions(_ element: AXUIElement) -> [String] {
    var value: CFArray?
    guard AXUIElementCopyActionNames(element, &value) == .success else { return [] }
    return value as? [String] ?? []
}
func pause(_ seconds: Double) { RunLoop.current.run(until: Date().addingTimeInterval(seconds)) }
func finish(_ report: [String: Any], _ code: Int32) -> Never {
    if let data = try? JSONSerialization.data(withJSONObject: report, options: [.prettyPrinted, .sortedKeys]) {
        print(String(decoding: data, as: UTF8.self))
    }
    exit(code)
}
func fail(_ reason: String) -> Never { finish(["passed": false, "reason": reason], 1) }
guard CommandLine.arguments.count == 2, ["inspect", "choose", "roundtrip"].contains(CommandLine.arguments[1]) else {
    print("Usage: swift Tools/MenuProbe.swift inspect|choose|roundtrip (requires textedit-ax-menu.txt open in TextEdit)")
    exit(2)
}
guard AXIsProcessTrusted() else { fail("existing-accessibility-unavailable") }
let textEditApps = NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.TextEdit")
guard textEditApps.count == 1 else { fail("textedit-instance-not-unique") }
// This OS can return an empty AXWindows list while TextEdit is inactive.
textEditApps[0].activate(options: [.activateAllWindows])
pause(0.5)
let fixtures = textEditApps.flatMap { app in
    (attribute(AXUIElementCreateApplication(app.processIdentifier), kAXWindowsAttribute) as? [AXUIElement] ?? []).compactMap { window -> (NSRunningApplication, AXUIElement)? in
        attribute(window, kAXTitleAttribute) as? String == "textedit-ax-menu.txt" ? (app, window) : nil
    }
}
guard fixtures.count == 1 else { fail("fixture-window-missing-or-duplicated") }
let (app, window) = fixtures[0]
func textArea(_ element: AXUIElement, depth: Int = 0) -> AXUIElement? {
    if attribute(element, kAXRoleAttribute) as? String == kAXTextAreaRole { return element }
    guard depth < 5 else { return nil }
    for child in children(element) { if let field = textArea(child, depth: depth + 1) { return field } }
    return nil
}
guard let field = textArea(window) else { fail("fixture-field-missing") }
app.activate(options: [.activateAllWindows])
if actions(window).contains(kAXRaiseAction) { _ = AXUIElementPerformAction(window, kAXRaiseAction as CFString) }
var settable: DarwinBoolean = false
guard AXUIElementIsAttributeSettable(field, kAXFocusedAttribute as CFString, &settable) == .success,
      settable.boolValue else { fail("fixture-not-focusable") }
_ = AXUIElementSetAttributeValue(field, kAXFocusedAttribute as CFString, kCFBooleanTrue)
pause(0.3)
guard NSWorkspace.shared.frontmostApplication?.processIdentifier == app.processIdentifier,
      attribute(field, kAXFocusedAttribute) as? Bool == true else { fail("fixture-not-focused") }
guard let agent = NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.TextInputMenuAgent").first else {
    fail("input-menu-agent-unavailable")
}
let bars = children(AXUIElementCreateApplication(agent.processIdentifier)).filter {
    attribute($0, kAXRoleAttribute) as? String == kAXMenuBarRole && children($0).count == 1
}
guard bars.count == 1, let statusItem = children(bars[0]).first,
      actions(statusItem).contains(kAXPressAction) else { fail("input-menu-not-unique") }
func items() -> [AXUIElement] {
    children(statusItem).flatMap(children).filter { attribute($0, kAXRoleAttribute) as? String == kAXMenuItemRole }
}
func snapshot() -> [[String: Any]] {
    items().compactMap { item in
        guard let title = attribute(item, kAXTitleAttribute) as? String,
              ["OreoreIME", "ひらがな", "英字"].contains(title) else { return nil }
        return ["title": title, "checked": !(attribute(item, kAXMenuItemMarkCharAttribute) as? String ?? "").isEmpty,
                "enabled": attribute(item, kAXEnabledAttribute) as? Bool ?? false]
    }
}
func openMenu() {
    if items().isEmpty {
        // AXPress sometimes returns cannotComplete although the menu opens.
        // Judge the observed menu rather than treating that status as success.
        _ = AXUIElementPerformAction(statusItem, kAXPressAction as CFString)
    }
    let deadline = Date().addingTimeInterval(2)
    while snapshot().isEmpty, Date() < deadline { pause(0.1) }
}
func closeMenu() {
    if actions(statusItem).contains(kAXCancelAction) {
        _ = AXUIElementPerformAction(statusItem, kAXCancelAction as CFString)
    }
}
func chooseItem(_ item: AXUIElement) -> AXError {
    let action = actions(item).contains(kAXPickAction) ? kAXPickAction : kAXPressAction
    return AXUIElementPerformAction(item, action as CFString)
}
openMenu()
var before = snapshot()
if CommandLine.arguments[1] == "roundtrip" {
    let baseline = items().filter { attribute($0, kAXTitleAttribute) as? String == "ひらがな" }
    guard baseline.count == 1, attribute(baseline[0], kAXEnabledAttribute) as? Bool == true else {
        closeMenu(); fail("baseline-source-not-unique")
    }
    _ = chooseItem(baseline[0])
    pause(0.5)
    openMenu()
    before = snapshot()
    guard before.contains(where: { $0["title"] as? String == "ひらがな" && $0["checked"] as? Bool == true }) else {
        closeMenu(); finish(["passed": false, "reason": "baseline-selection-rejected", "before": before], 1)
    }
}
let own = items().filter { attribute($0, kAXTitleAttribute) as? String == "OreoreIME" }
guard own.count == 1, attribute(own[0], kAXEnabledAttribute) as? Bool == true else {
    closeMenu(); finish(["passed": false, "reason": "own-menu-item-missing-or-disabled", "before": before], 1)
}
if CommandLine.arguments[1] == "inspect" {
    closeMenu(); finish(["passed": true, "scope": "menu visibility only", "before": before], 0)
}
guard actions(own[0]).contains(kAXPressAction) else { closeMenu(); fail("own-menu-item-not-pressable") }
let pressStatus = chooseItem(own[0]).rawValue
pause(0.8)
openMenu()
pause(0.4)
let after = snapshot()
let selected = after.contains { $0["title"] as? String == "OreoreIME" && $0["checked"] as? Bool == true }
closeMenu()
finish(["passed": selected, "scope": "actual input menu selection, not composition", "pressStatus": pressStatus,
        "before": before, "after": after], selected ? 0 : 1)
