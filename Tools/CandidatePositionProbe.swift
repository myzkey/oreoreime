import AppKit
import ApplicationServices
import Carbon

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
var cleanup: (() -> Void)?
func finish(_ success: Bool, _ reason: String) -> Never {
    observations["passed"] = success
    observations["reason"] = reason
    if let data = try? JSONSerialization.data(withJSONObject: observations, options: [.prettyPrinted, .sortedKeys]) {
        print(String(decoding: data, as: UTF8.self))
    }
    cleanup?()
    exit(success ? 0 : 1)
}
struct CaseSpec: Decodable {
    let title: String
    let kind: String
    let position: String
    let prefix: String
    let transition: String?
    let rtl: Bool?
}
let catalogURL = URL(fileURLWithPath: FileManager.default.currentDirectoryPath).appendingPathComponent("Tools/candidate-position-cases.json")
let catalog = try JSONDecoder().decode([String: CaseSpec].self, from: Data(contentsOf: catalogURL))
let options = Array(CommandLine.arguments.dropFirst(2))
guard CommandLine.arguments.count >= 2, let spec = catalog[CommandLine.arguments[1]],
      options.allSatisfy({ $0 == "--current" || $0 == "--keep-panel" || $0 == "--reuse-source" || $0.hasPrefix("--screen=") || $0.hasPrefix("--move-screen=") || $0 == "--resize" || $0 == "--straddle" || $0.hasPrefix("--zoom=") }) else {
    print("Usage: OREOREIME_TEST_CLIENT_PID=<Chrome PID> swift Tools/CandidatePositionProbe.swift <case> [--current] [--screen=N] [--move-screen=N] [--resize] [--straddle] [--zoom=80|125|200] [--reuse-source] [--keep-panel]")
    exit(2)
}
let caseTitle = spec.title
observations["case"] = CommandLine.arguments[1]
let bundleID = "com.google.Chrome"
let fixtureTitle = "OreoreIME 候補位置検証"
let requestedPIDValue = ProcessInfo.processInfo.environment["OREOREIME_TEST_CLIENT_PID"]
let requestedPID = requestedPIDValue.flatMap(Int32.init)
guard requestedPIDValue == nil || requestedPID != nil else { finish(false, "invalid-client-pid") }
let apps = NSRunningApplication.runningApplications(withBundleIdentifier: bundleID).filter {
    requestedPID == nil || $0.processIdentifier == requestedPID
}
guard apps.count == 1 else { finish(false, "client-not-unique") }
let app = apps[0], application = AXUIElementCreateApplication(apps[0].processIdentifier)
// Enable this test browser's native accessibility tree; no OS permission is changed.
_ = AXUIElementSetAttributeValue(application, "AXManualAccessibility" as CFString, kCFBooleanTrue)
_ = AXUIElementSetAttributeValue(application, "AXEnhancedUserInterface" as CFString, kCFBooleanTrue)
app.activate(options: [])
pause(0.3)
do {
    // Browser DOM focus does not necessarily raise its native macOS window.
    guard let bar = attribute(application, kAXMenuBarAttribute) else { finish(false, "window-menu-unavailable") }
    let menus = children(bar as! AXUIElement).filter { attribute($0, kAXTitleAttribute) as? String == "ウィンドウ" }
    guard menus.count == 1 else { finish(false, "window-menu-not-unique") }
    _ = AXUIElementPerformAction(menus[0], kAXPressAction as CFString)
    pause(0.3)
    func fixtureEntries() -> [AXUIElement] {
        children(menus[0]).flatMap(children).filter {
            (attribute($0, kAXTitleAttribute) as? String ?? "").hasPrefix(fixtureTitle)
        }
    }
    let menuDeadline = Date().addingTimeInterval(2)
    while fixtureEntries().isEmpty && Date() < menuDeadline { pause(0.05) }
    let fixture = fixtureEntries()
    guard fixture.count == 1 else {
        _ = AXUIElementPerformAction(menus[0], kAXCancelAction as CFString)
        observations["fixtureMenuMatches"] = fixture.count; observations["clientPID"] = app.processIdentifier; finish(false, "fixture-window-menu-not-unique")
    }
    _ = AXUIElementPerformAction(fixture[0], kAXPressAction as CFString)
    pause(0.4)
}
guard let fixtureWindow = attribute(application, kAXFocusedWindowAttribute) else { finish(false, "fixture-not-focused") }
func find(_ element: AXUIElement, depth: Int = 0, matching: (AXUIElement) -> Bool) -> AXUIElement? {
    if matching(element) { return element }
    guard depth < 22 else { return nil }
    for child in children(element) { if let result = find(child, depth: depth + 1, matching: matching) { return result } }
    return nil
}
guard let page = find(fixtureWindow as! AXUIElement, matching: {
    guard attribute($0,kAXRoleAttribute) as? String == "AXWebArea", let raw = attribute($0, kAXURLAttribute) else { return false }
    let url = (raw as? URL)?.absoluteString ?? (raw as? String ?? "")
    return url == "http://127.0.0.1:18761/candidate-position"
}) else { finish(false, "local-fixture-page-unavailable") }
let fixtureAX = fixtureWindow as! AXUIElement
func frame(_ element: AXUIElement) -> CGRect? {
    guard let p = attribute(element, kAXPositionAttribute), let s = attribute(element, kAXSizeAttribute) else { return nil }
    var point = CGPoint.zero, size = CGSize.zero
    guard AXValueGetValue(p as! AXValue, .cgPoint, &point), AXValueGetValue(s as! AXValue, .cgSize, &size) else { return nil }
    return CGRect(origin: point, size: size)
}
func setWindow(_ rect: CGRect) -> Bool {
    var size = rect.size, point = rect.origin
    guard let s = AXValueCreate(.cgSize, &size), let p = AXValueCreate(.cgPoint, &point) else { return false }
    // Move before enlarging: the OS constrains resizing to the current screen.
    _ = AXUIElementSetAttributeValue(fixtureAX, kAXPositionAttribute as CFString, p)
    _ = AXUIElementSetAttributeValue(fixtureAX, kAXSizeAttribute as CFString, s)
    _ = AXUIElementSetAttributeValue(fixtureAX, kAXPositionAttribute as CFString, p)
    pause(0.2)
    guard let actual = frame(fixtureAX) else { return false }
    observations["actualWindowFrame"] = [actual.minX,actual.minY,actual.width,actual.height]
    observations["requestedWindowFrame"] = [rect.minX,rect.minY,rect.width,rect.height]
    return abs(actual.minX - rect.minX) < 40 && abs(actual.minY - rect.minY) < 40 && abs(actual.width - rect.width) < 40 && abs(actual.height - rect.height) < 40
}
func optionIndex(_ prefix: String) -> Int? { options.first(where: { $0.hasPrefix(prefix) }).flatMap { Int($0.dropFirst(prefix.count)) } }
let displays = NSScreen.screens
let primaryTop = displays.first?.frame.maxY ?? 982
func quartz(_ r: CGRect) -> CGRect { CGRect(x: r.minX, y: primaryTop - r.maxY, width: r.width, height: r.height) }
func displayWindow(_ index: Int) -> CGRect? {
    guard displays.indices.contains(index) else { return nil }
    return quartz(displays[index].visibleFrame).insetBy(dx: 8, dy: 8)
}
if options.contains(where: { $0.hasPrefix("--screen=") || $0.hasPrefix("--move-screen=") || $0 == "--resize" || $0 == "--straddle" }) {
    guard let original = frame(fixtureAX) else { finish(false, "window-frame-unavailable") }
    cleanup = { _ = setWindow(original) }
}
if let index = optionIndex("--screen=") {
    guard let rect = displayWindow(index), setWindow(rect) else { finish(false, "window-move-rejected") }
    observations["screenIndex"] = index; observations["screenName"] = displays[index].localizedName
}
if options.contains("--straddle") {
    guard setWindow(CGRect(x: -450, y: 150, width: 900, height: 650)) else { finish(false, "window-straddle-rejected") }
}
if !options.contains("--current") {
    guard let button = find(page, matching: {
        attribute($0, kAXRoleAttribute) as? String == kAXButtonRole && attribute($0, kAXTitleAttribute) as? String == caseTitle
    }) else { finish(false, "case-button-unavailable") }
    if actions(button).contains("AXScrollToVisible") { _ = AXUIElementPerformAction(button, "AXScrollToVisible" as CFString); pause(0.1) }
    guard actions(button).contains(kAXPressAction) else { finish(false, "case-button-not-visible") }
    _ = AXUIElementPerformAction(button, kAXPressAction as CFString)
}
pause(spec.kind == "iframe" ? 0.6 : 0.2)
guard let rawWindow = attribute(application, kAXFocusedWindowAttribute),
      let field = find(page, matching: {
          [kAXTextAreaRole, kAXTextFieldRole, kAXComboBoxRole].contains(attribute($0,kAXRoleAttribute) as? String ?? "") &&
          attribute($0,kAXDescriptionAttribute) as? String == "候補位置検証欄"
      }) else { finish(false, "fixture-not-focused") }
let window = rawWindow as! AXUIElement
guard (attribute(window, kAXTitleAttribute) as? String ?? "").hasPrefix(fixtureTitle),
      [kAXTextAreaRole, kAXTextFieldRole, kAXComboBoxRole].contains(attribute(field, kAXRoleAttribute) as? String ?? "") else { finish(false, "wrong-fixture") }
guard attribute(field, kAXDescriptionAttribute) as? String == "候補位置検証欄" else {
    observations["focusedRole"] = attribute(field, kAXRoleAttribute) as? String
    observations["focusedDescription"] = attribute(field, kAXDescriptionAttribute) as? String
    observations["focusedTitle"] = attribute(field, kAXTitleAttribute) as? String
    finish(false, "wrong-fixture-field")
}
var ancestor = field
var localFixture = false
for _ in 0..<40 {
    if let raw = attribute(ancestor, kAXURLAttribute) {
        let url = (raw as? URL)?.absoluteString ?? (raw as? String ?? "")
        if url == "http://127.0.0.1:18761/candidate-position" { localFixture = true; break }
    }
    guard let parent = attribute(ancestor, kAXParentAttribute) else { break }
    ancestor = parent as! AXUIElement
}
guard localFixture else { finish(false, "local-fixture-url-not-verified") }
func focused() -> Bool {
    NSWorkspace.shared.frontmostApplication?.processIdentifier == app.processIdentifier &&
    (attribute(window, kAXTitleAttribute) as? String ?? "").hasPrefix(fixtureTitle) &&
    attribute(application, kAXFocusedUIElementAttribute).map { CFEqual($0, field) } == true
}
app.activate(options: [.activateAllWindows])
if actions(window).contains(kAXRaiseAction) { _ = AXUIElementPerformAction(window, kAXRaiseAction as CFString) }
_ = AXUIElementSetAttributeValue(field, kAXFocusedAttribute as CFString, kCFBooleanTrue)
let focusDeadline = Date().addingTimeInterval(2)
while !focused(), Date() < focusDeadline { pause(0.05) }
guard focused() else {
    observations["frontPID"] = NSWorkspace.shared.frontmostApplication?.processIdentifier
    observations["frontMatches"] = NSWorkspace.shared.frontmostApplication?.processIdentifier == app.processIdentifier
    observations["fieldMatches"] = attribute(application, kAXFocusedUIElementAttribute).map { CFEqual($0, field) } == true
    observations["windowMatches"] = (attribute(window, kAXTitleAttribute) as? String ?? "").hasPrefix(fixtureTitle)
    finish(false, "fixture-focus-changed")
}
guard let prefix = attribute(field, kAXValueAttribute) as? String else { finish(false, "fixture-text-unavailable") }
func fixtureTextMatches(_ actual:String,_ expected:String)->Bool {
    actual==expected || (spec.rtl==true && actual.unicodeScalars.map(\.value).sorted()==expected.unicodeScalars.map(\.value).sorted())
}
guard fixtureTextMatches(prefix,spec.prefix) else { observations["actualPrefixLength"] = prefix.utf16.count; finish(false, "unexpected-fixture-content") }
guard let metadata = find(page, matching: { attribute($0,kAXDescriptionAttribute) as? String == "検証用幾何情報" }),
      let rawMetadata = attribute(metadata,kAXValueAttribute) as? String,
      let metadataData = rawMetadata.data(using:.utf8),
      let metadataObject = try? JSONSerialization.jsonObject(with:metadataData) as? [String:Any],
      metadataObject["case"] as? String == CommandLine.arguments[1] else { finish(false,"fixture-case-not-selected") }
observations["fixtureCaseVerified"] = true
observations["prefixUTF16Count"] = prefix.utf16.count
guard let agent = NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.TextInputMenuAgent").first else {
    finish(false, "input-menu-agent-unavailable")
}
let bars = children(AXUIElementCreateApplication(agent.processIdentifier)).filter {
    attribute($0, kAXRoleAttribute) as? String == kAXMenuBarRole && children($0).count == 1
}
let menuItemsForScreens = bars.compactMap { children($0).first }.filter { actions($0).contains(kAXPressAction) }
guard let status = menuItemsForScreens.first else { finish(false, "input-menu-unavailable") }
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
          actions(matches[0]).contains(kAXPickAction) else { closeMenu(); finish(false, "input-menu-item-unavailable") }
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
func currentSourceID() -> String {
    let source = TISCopyCurrentKeyboardInputSource().takeRetainedValue()
    guard let raw = TISGetInputSourceProperty(source, kTISPropertyInputSourceID) else { return "" }
    return String(describing: Unmanaged<AnyObject>.fromOpaque(raw).takeUnretainedValue())
}
if !options.contains("--reuse-source") || currentSourceID() != "io.github.myzkey.inputmethod.oreoreime.Japanese" {
    pick("ひらがな"); pick("OreoreIME"); observations["ownMenuChecked"] = true
} else { observations["sourceCheck"] = "selected source identity" }
func post(_ key: CGKeyCode, flags: CGEventFlags = []) {
    guard focused() else {
        observations["focusLostBeforeKey"] = Int(key)
        observations["frontPID"] = NSWorkspace.shared.frontmostApplication?.processIdentifier
        if let focused = attribute(application,kAXFocusedUIElementAttribute) { observations["focusedRoleAtFailure"] = attribute(focused as! AXUIElement,kAXRoleAttribute) as? String }
        finish(false, "fixture-focus-changed")
    }
    for down in [true, false] {
        guard let event = CGEvent(keyboardEventSource: CGEventSource(stateID: .privateState), virtualKey: key, keyDown: down) else { finish(false, "event-creation-failed") }
        event.flags = flags; event.postToPid(app.processIdentifier)
    }
    pause(0.09)
}
if let zoom = optionIndex("--zoom=") {
    guard [80,125,200].contains(zoom) else { finish(false, "unsupported-zoom") }
    post(29,flags:.maskCommand)
    for _ in 0..<(zoom == 200 ? 5 : 2) { post(zoom == 80 ? 27 : 24,flags:.maskCommand) }
    pause(0.2); observations["browserZoomPercent"] = zoom
}
for key: CGKeyCode in [38, 34, 1, 4, 31] { post(key) }
guard let composed=attribute(field,kAXValueAttribute) as? String, fixtureTextMatches(composed,spec.prefix + "じしょ") else { finish(false,"reading-mismatch") }
post(49)
let imes = NSRunningApplication.runningApplications(withBundleIdentifier: "io.github.myzkey.inputmethod.oreoreime")
guard imes.count == 1 else { finish(false, "own-ime-not-unique") }
let imeAX = AXUIElementCreateApplication(imes[0].processIdentifier)
func containsList(_ element: AXUIElement, depth: Int = 0) -> Bool {
    if attribute(element, kAXIdentifierAttribute) as? String == "OreoreIME.CandidateList" { return true }
    return depth < 12 && children(element).contains { containsList($0, depth: depth + 1) }
}
func candidateWindow() -> AXUIElement? {
    (attribute(imeAX, kAXWindowsAttribute) as? [AXUIElement] ?? []).first { containsList($0) }
}
let deadline = Date().addingTimeInterval(5)
while candidateWindow() == nil && Date() < deadline { pause(0.05) }
guard let panel = candidateWindow() else { finish(false, "own-candidate-panel-missing") }
if let index = optionIndex("--move-screen=") {
    observations["beforeTransitionFrame"] = frame(panel).map { [$0.minX, $0.minY, $0.width, $0.height] }
    guard let rect = displayWindow(index), setWindow(rect) else { finish(false, "window-move-rejected") }
    observations["movedToScreenIndex"] = index
    pause(0.5)
}
if options.contains("--resize") {
    guard var rect = frame(fixtureAX) else { finish(false, "window-frame-unavailable") }
    rect.size = CGSize(width: 700, height: 520)
    guard setWindow(rect) else { finish(false, "window-resize-rejected") }; pause(0.5)
}
if spec.transition != nil { pause(1.5) }
if candidateWindow() == nil {
    observations["transitionOutcome"] = "candidate hidden"
    observations["focusRetained"] = focused()
    if focused() { post(53); post(53) }
    finish(spec.transition != nil || optionIndex("--move-screen=") != nil || options.contains("--resize"), "candidate-hidden-after-layout-change")
}
guard let panelFrame = frame(panel), let fieldFrame = frame(field) else { finish(false, "frame-unavailable") }
func array(_ r: CGRect) -> [Double] { [r.minX, r.minY, r.width, r.height] }
observations["panelFrame"] = array(panelFrame); observations["fieldFrame"] = array(fieldFrame)
var target = fieldFrame
var range = CFRange(location: prefix.utf16.count, length: 1)
if let parameter = AXValueCreate(.cfRange, &range) {
    var raw: CFTypeRef?
    if AXUIElementCopyParameterizedAttributeValue(field, kAXBoundsForRangeParameterizedAttribute as CFString, parameter, &raw) == .success, let raw {
        var rect = CGRect.zero
        if CFGetTypeID(raw) == AXValueGetTypeID(), AXValueGetValue(raw as! AXValue, .cgRect, &rect), rect.height > 0 {
            target = rect; observations["markedCharacterFrame"] = array(rect)
        }
    }
}
if let metrics = find(page, matching: { attribute($0, kAXDescriptionAttribute) as? String == "検証用幾何情報" }),
   let raw = attribute(metrics, kAXValueAttribute) as? String, let data = raw.data(using: .utf8),
   let info = try? JSONSerialization.jsonObject(with: data) as? [String: Any], info["case"] as? String == CommandLine.arguments[1] {
    observations["layoutTransition"] = info["transition"]
    observations["browserDevicePixelRatio"] = info["pixelRatio"]
    if let r = info["normalized"] as? [Double], r.count == 4 {
        target = CGRect(x: fieldFrame.minX + r[0] * fieldFrame.width, y: fieldFrame.minY + r[1] * fieldFrame.height, width: max(1, r[2] * fieldFrame.width), height: r[3] * fieldFrame.height)
        observations["domMarkedCharacterFrame"] = array(target)
    }
}
let gap = max(0, max(target.minY - panelFrame.maxY, panelFrame.minY - target.maxY))
let targetPoint = CGPoint(x: target.midX, y: target.midY)
let screen = displays.first(where: { quartz($0.frame).contains(targetPoint) })
let visible = screen.map { quartz($0.visibleFrame) }
let panelOnScreen = visible?.insetBy(dx: -2, dy: -2).contains(panelFrame) ?? false
let expectedX = visible.map { min(max(target.minX, $0.minX), $0.maxX - panelFrame.width) }
let xError = expectedX.map { abs(panelFrame.minX - $0) }
let hasCharacter = observations["markedCharacterFrame"] != nil || observations["domMarkedCharacterFrame"] != nil
let xNearby = hasCharacter ? (xError ?? 1e6) <= (spec.rtl == true ? 30 : 8) : panelFrame.maxX >= fieldFrame.minX - 8 && panelFrame.minX <= fieldFrame.maxX + 8
let overlapsText = hasCharacter && panelFrame.intersection(target).width > 1 && panelFrame.intersection(target).height > 1
observations["verticalGap"] = gap; observations["horizontalError"] = xError
observations["panelOnCaretScreen"] = panelOnScreen; observations["overlapsMarkedText"] = overlapsText
observations["anchorSource"] = observations["domMarkedCharacterFrame"] != nil ? "DOM glyph via AX field mapping" : observations["markedCharacterFrame"] != nil ? "AX character bounds" : "field bounds"
observations["screenScale"] = screen?.backingScaleFactor
let measuredZoom = (observations["browserDevicePixelRatio"] as? Double).map { $0 / (screen?.backingScaleFactor ?? 1) * 100 }
observations["measuredBrowserZoomPercent"] = measuredZoom
let zoomApplied = optionIndex("--zoom=").map { requested in measuredZoom.map { abs($0 - Double(requested)) < 1 } ?? false } ?? true
let passed = gap <= 16 && xNearby && panelOnScreen && !overlapsText && zoomApplied
// Two Escapes close candidates and cancel the fixed test composition. No form
// is submitted. The original prefix remains for inspection or another case.
if !CommandLine.arguments.contains("--keep-panel") {
    post(53); post(53)
    if optionIndex("--zoom=") != nil { post(29,flags:.maskCommand) }
    if spec.kind == "dialog" { post(53) }
}
finish(passed, passed ? "candidate-near-composition" : zoomApplied ? "candidate-position-detached" : "browser-zoom-not-applied")
