import AppKit
import ApplicationServices

// Fixed, opt-in UI test. Uses only previously granted AX/PostEvent access.
// No keyboard tap, permission requests, clipboard writes, or TIS selection.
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
var observations: [String: Any] = [:]
func finish(_ success: Bool, _ reason: String) -> Never {
    observations["passed"] = success
    observations["reason"] = reason
    if let data = try? JSONSerialization.data(withJSONObject: observations, options: [.prettyPrinted, .sortedKeys]) {
        print(String(decoding: data, as: UTF8.self))
    }
    exit(success ? 0 : 1)
}
let live = CommandLine.arguments.contains("--live")
let args = CommandLine.arguments.filter { $0 != "--live" }
guard (2...3).contains(args.count), ["textedit", "chrome"].contains(args[1]),
      args.count == 2 || ["organization", "merge"].contains(args[2]) else {
    print("Usage: swift Tools/RealAppProbe.swift textedit|chrome [organization|merge] (see docs/e2e-2026-12-27.md)")
    exit(2)
}
let client = args[1]
let scenario = args.count == 3 ? args[2] : "organization"
let expectedReading = scenario == "merge" ? "まーじ" : "そしき"
let expectedSurface = scenario == "merge" ? "マージ" : "組織"
let readingKeys: [CGKeyCode] = scenario == "merge" ? [46, 0, 27, 38, 34] : [1, 31, 1, 4, 34, 40, 34]
observations["client"] = client
observations["scenario"] = scenario
guard AXIsProcessTrusted(), CGPreflightPostEventAccess() else { finish(false, "existing-access-unavailable") }
let bundleID = client == "chrome" ? "com.google.Chrome" : "com.apple.TextEdit"
let parity = ProcessInfo.processInfo.environment["OREOREIME_TEST_APPLE_PARITY"] == "1"
let fixtureTitle = client == "chrome" ? "OreoreIME 検証専用" : (parity ? "textedit-apple-parity.txt" : live ? "textedit-live-conversion.txt" : "textedit-ax-menu.txt")
let requestedPIDValue = ProcessInfo.processInfo.environment["OREOREIME_TEST_CLIENT_PID"]
let requestedPID = requestedPIDValue.flatMap(Int32.init)
guard requestedPIDValue == nil || requestedPID != nil else { finish(false, "invalid-client-pid") }
let apps = NSRunningApplication.runningApplications(withBundleIdentifier: bundleID).filter {
    requestedPID == nil || $0.processIdentifier == requestedPID
}
guard apps.count == 1 else { finish(false, "client-not-unique") }
let app = apps[0], application = AXUIElementCreateApplication(apps[0].processIdentifier)
app.activate(options: [])
pause(0.3)
if client == "chrome" {
    // Browser DOM focus does not necessarily raise its native macOS window.
    guard let bar = attribute(application, kAXMenuBarAttribute) else { finish(false, "window-menu-unavailable") }
    let menus = children(bar as! AXUIElement).filter { attribute($0, kAXTitleAttribute) as? String == "ウィンドウ" }
    guard menus.count == 1 else { finish(false, "window-menu-not-unique") }
    _ = AXUIElementPerformAction(menus[0], kAXPressAction as CFString)
    pause(0.3)
    let fixture = children(menus[0]).flatMap(children).filter {
        (attribute($0, kAXTitleAttribute) as? String ?? "").hasPrefix(fixtureTitle)
    }
    guard fixture.count == 1 else {
        _ = AXUIElementPerformAction(menus[0], kAXCancelAction as CFString)
        finish(false, "fixture-window-menu-not-unique")
    }
    _ = AXUIElementPerformAction(fixture[0], kAXPressAction as CFString)
    pause(0.4)
}
guard let rawWindow = attribute(application, kAXFocusedWindowAttribute),
      let rawField = attribute(application, kAXFocusedUIElementAttribute) else { finish(false, "fixture-not-focused") }
let window = rawWindow as! AXUIElement, field = rawField as! AXUIElement
guard (attribute(window, kAXTitleAttribute) as? String ?? "").hasPrefix(fixtureTitle),
      attribute(field, kAXRoleAttribute) as? String == kAXTextAreaRole else { finish(false, "wrong-fixture") }
if client == "textedit" {
    let expected = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
        .appendingPathComponent(parity ? "build/qa/apple-parity/textedit-apple-parity.txt" : live ? "build/qa/live-conversion/textedit-live-conversion.txt" : "build/qa/textedit-ax-menu.txt").absoluteString
    guard attribute(window, kAXDocumentAttribute) as? String == expected else { finish(false, "wrong-fixture-document") }
} else {
    guard attribute(field, kAXDescriptionAttribute) as? String == "IME検証欄" else { finish(false, "wrong-fixture-field") }
    // Verify the local fixture URL through the focused field's AX ancestry.
    var element = field
    var localFixture = false
    for _ in 0..<20 {
        if let url = attribute(element, kAXURLAttribute) {
            let value = (url as? URL)?.absoluteString ?? (url as? String ?? "")
            if value == "http://127.0.0.1:18761/ime-probe" { localFixture = true; break }
        }
        guard let parent = attribute(element, kAXParentAttribute) else { break }
        element = parent as! AXUIElement
    }
    guard localFixture else { finish(false, "local-fixture-url-not-verified") }
}
func focused() -> Bool {
    NSWorkspace.shared.frontmostApplication?.processIdentifier == app.processIdentifier &&
    (attribute(window, kAXTitleAttribute) as? String ?? "").hasPrefix(fixtureTitle) &&
    attribute(application, kAXFocusedUIElementAttribute).map { CFEqual($0, field) } == true
}
let focusDeadline = Date().addingTimeInterval(2)
while !focused(), Date() < focusDeadline { pause(0.05) }
guard focused() else {
    observations["frontMatches"] = NSWorkspace.shared.frontmostApplication?.processIdentifier == app.processIdentifier
    observations["fieldMatches"] = attribute(application, kAXFocusedUIElementAttribute).map { CFEqual($0, field) } == true
    observations["windowMatches"] = (attribute(window, kAXTitleAttribute) as? String ?? "").hasPrefix(fixtureTitle)
    finish(false, "fixture-focus-changed")
}
guard attribute(field, kAXValueAttribute) as? String == "" else { finish(false, "fixture-not-empty") }
guard let agent = NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.TextInputMenuAgent").first else {
    finish(false, "input-menu-agent-unavailable")
}
let bars = children(AXUIElementCreateApplication(agent.processIdentifier)).filter {
    attribute($0, kAXRoleAttribute) as? String == kAXMenuBarRole && children($0).count == 1
}
guard let bar = bars.first, let status = children(bar).first else { finish(false, "input-menu-not-unique") }
func menuItems() -> [AXUIElement] { children(status).flatMap(children) }
func closeMenu() {
    if actions(status).contains(kAXCancelAction) { _ = AXUIElementPerformAction(status, kAXCancelAction as CFString) }
}
func openMenu() {
    if !actions(status).contains(kAXCancelAction) { _ = AXUIElementPerformAction(status, kAXPressAction as CFString) }
    let deadline = Date().addingTimeInterval(2)
    while !menuItems().contains(where: { attribute($0, kAXTitleAttribute) as? String == "OreoreIME" }), Date() < deadline { pause(0.1) }
}
func pick(_ name: String) {
    openMenu()
    let matches = menuItems().filter { attribute($0, kAXTitleAttribute) as? String == name }
    guard matches.count == 1, attribute(matches[0], kAXEnabledAttribute) as? Bool == true,
          actions(matches[0]).contains(kAXPickAction) else { observations["menuTitles"] = menuItems().compactMap { attribute($0, kAXTitleAttribute) as? String }; observations["matchingMenuItems"] = matches.count; closeMenu(); finish(false, "input-menu-item-unavailable") }
    _ = AXUIElementPerformAction(matches[0], kAXPickAction as CFString)
    pause(0.5)
    openMenu()
    let checked = menuItems().contains {
        attribute($0, kAXTitleAttribute) as? String == name &&
        !(attribute($0, kAXMenuItemMarkCharAttribute) as? String ?? "").isEmpty
    }
    closeMenu()
    guard checked else { finish(false, "input-menu-selection-rejected") }
}
pick("ひらがな")
observations["baselineMenuChecked"] = true
pick("OreoreIME")
observations["ownMenuChecked"] = true
func post(_ key: CGKeyCode) {
    guard focused() else { finish(false, "fixture-focus-changed") }
    for down in [true, false] {
        guard let event = CGEvent(keyboardEventSource: CGEventSource(stateID: .privateState), virtualKey: key, keyDown: down) else {
            finish(false, "event-creation-failed")
        }
        event.flags = []
        event.postToPid(app.processIdentifier)
    }
    pause(0.09)
}
for key in readingKeys { post(key) }
if live {
    let deadline = Date().addingTimeInterval(5)
    while attribute(field, kAXValueAttribute) as? String != expectedSurface, Date() < deadline { pause(0.02) }
    guard attribute(field, kAXValueAttribute) as? String == expectedSurface else { finish(false, "live-preview-mismatch") }
    observations["livePreview"] = expectedSurface
    let action = ProcessInfo.processInfo.environment["OREOREIME_LIVE_ACTION"] ?? "confirm"
    guard ["confirm", "escape", "candidates"].contains(action) else { finish(false, "unsupported-live-action") }
    if action != "candidates" {
        if action == "escape" {
            post(53)
            guard attribute(field, kAXValueAttribute) as? String == expectedReading else { finish(false, "escape-reading-mismatch") }
            observations["restoredReading"] = expectedReading
        }
        post(36)
        let expected = action == "escape" ? expectedReading : expectedSurface
        let confirmed = Date().addingTimeInterval(2)
        while attribute(field, kAXValueAttribute) as? String != expected, Date() < confirmed { pause(0.02) }
        guard attribute(field, kAXValueAttribute) as? String == expected else { finish(false, "live-confirmation-mismatch") }
        // A new native input must append; this verifies the preview was committed.
        post(18)
        let text = attribute(field, kAXValueAttribute) as? String
        guard text == expected + "1" else { finish(false, "live-commit-replacement") }
        observations["confirmed"] = expected; observations["appendAfterCommit"] = true
        post(53)
        finish(true, "live-" + action)
    }
}
guard [expectedReading, live ? expectedSurface : expectedReading].contains(attribute(field, kAXValueAttribute) as? String ?? "") else { finish(false, "reading-mismatch") }
observations["reading"] = expectedReading
post(49)
guard let ime = NSRunningApplication.runningApplications(withBundleIdentifier: "io.github.myzkey.inputmethod.oreoreime").first else {
    finish(false, "own-ime-not-running")
}
func nativeCandidate(_ element: AXUIElement, depth: Int = 0) -> (index: Int, button: AXUIElement)? {
    guard depth < 10 else { return nil }
    if attribute(element, kAXRoleAttribute) as? String == kAXButtonRole,
       attribute(element, kAXTitleAttribute) as? String == expectedSurface,
       let identifier = attribute(element, kAXIdentifierAttribute) as? String,
       identifier.hasPrefix("OreoreIME.candidate."), let index = Int(identifier.split(separator: ".").last ?? "") {
        return (index, element)
    }
    for child in children(element) {
        if let candidate = nativeCandidate(child, depth: depth + 1) { return candidate }
    }
    return nil
}
let imeApplication = AXUIElementCreateApplication(ime.processIdentifier)
let deadline = Date().addingTimeInterval(5)
while nativeCandidate(imeApplication) == nil, Date() < deadline { pause(0.05) }
guard let candidate = nativeCandidate(imeApplication), !(attribute(field, kAXValueAttribute) as? String ?? "").isEmpty else {
    finish(false, "own-candidate-panel-missing")
}
observations["ownCandidatePanel"] = true
observations["candidateUI"] = "AppKit candidate table"
observations["selectedCandidateIndex"] = candidate.index
let confirmation = ProcessInfo.processInfo.environment["OREOREIME_TEST_CONFIRMATION"] ?? "arrow"
guard ["click", "number", "arrow"].contains(confirmation) else { finish(false, "unsupported-confirmation-method") }
if confirmation == "click" {
    guard focused(), actions(candidate.button).contains(kAXPressAction) else { finish(false, "candidate-not-pressable") }
    _ = AXUIElementPerformAction(candidate.button, kAXPressAction as CFString)
} else if confirmation == "number" {
    let numberKeys: [CGKeyCode] = [18, 19, 20, 21, 23, 22, 26, 28]
    guard numberKeys.indices.contains(candidate.index - 1) else { finish(false, "candidate-number-not-visible") }
    post(numberKeys[candidate.index - 1])
} else {
    for _ in 1..<candidate.index { post(125) }
    guard let refreshed = nativeCandidate(imeApplication) else { finish(false, "candidate-selection-missing") }
    var element = refreshed.button
    var highlighted = false
    for _ in 0..<4 {
        if attribute(element, kAXSelectedAttribute) as? Bool == true { highlighted = true; break }
        guard let parent = attribute(element, kAXParentAttribute) else { break }
        element = parent as! AXUIElement
    }
    guard highlighted else { finish(false, "candidate-highlight-mismatch") }
    observations["selectedCandidateHighlighted"] = true
}
let selectionDeadline = Date().addingTimeInterval(1)
while attribute(field, kAXValueAttribute) as? String != expectedSurface, Date() < selectionDeadline {
    guard focused() else { finish(false, "fixture-focus-changed") }
    pause(0.02)
}
guard attribute(field, kAXValueAttribute) as? String == expectedSurface else { finish(false, "selection-preview-mismatch") }
observations["selectedPreview"] = expectedSurface
post(36)
observations["confirmationMethod"] = confirmation == "click" ? "native-candidate-click" : confirmation == "number" ? "number-key" : "arrow-and-return"
pause(0.8)
guard attribute(field, kAXValueAttribute) as? String == expectedSurface else { finish(false, "confirmation-mismatch") }
observations["confirmed"] = expectedSurface
finish(true, "menu-selection-and-composition")
