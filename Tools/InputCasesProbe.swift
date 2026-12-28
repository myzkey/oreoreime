import AppKit
import ApplicationServices

// Fixed-input acceptance corpus; shares the fixture/focus/menu guards of RealAppProbe.
// Uses only the explicitly authorized AX and CGEvent access. Stops on first failure.
// Clears only previously verified test output between cases; never initial nonempty content.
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
guard CommandLine.arguments.count == 2, ["textedit", "chrome"].contains(CommandLine.arguments[1]) else {
    print("Usage: swift Tools/InputCasesProbe.swift textedit|chrome")
    exit(2)
}
let client = CommandLine.arguments[1]
observations["client"] = client
observations["suite"] = "fixed-input-cases"
observations["startedAt"] = ISO8601DateFormatter().string(from: Date())
guard AXIsProcessTrusted(), CGPreflightPostEventAccess() else { finish(false, "existing-access-unavailable") }
let bundleID = client == "chrome" ? "com.google.Chrome" : "com.apple.TextEdit"
let fixtureTitle = client == "chrome" ? "OreoreIME 検証専用" : "textedit-ax-menu.txt"
let requestedPIDValue = ProcessInfo.processInfo.environment["OREOREIME_TEST_CLIENT_PID"]
let requestedPID = requestedPIDValue.flatMap(Int32.init)
guard requestedPIDValue == nil || requestedPID != nil else { finish(false, "invalid-client-pid") }
let apps = NSRunningApplication.runningApplications(withBundleIdentifier: bundleID).filter {
    requestedPID == nil || $0.processIdentifier == requestedPID
}
guard apps.count == 1 else { finish(false, "client-not-unique") }
let app = apps[0], application = AXUIElementCreateApplication(apps[0].processIdentifier)
observations["clientVersion"] = app.bundleURL.flatMap(Bundle.init(url:))?.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "unknown"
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
        .appendingPathComponent("build/qa/textedit-ax-menu.txt").absoluteString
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
guard bars.count == 1, let status = children(bars[0]).first else { finish(false, "input-menu-not-unique") }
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
pick("ひらがな")
observations["baselineMenuChecked"] = true
pick("OreoreIME")
observations["ownMenuChecked"] = true
func post(_ key: CGKeyCode, flags: CGEventFlags = [], delay: Double = 0.025) {
    guard focused() else { finish(false, "fixture-focus-changed") }
    for down in [true, false] {
        guard let event = CGEvent(keyboardEventSource: CGEventSource(stateID: .privateState), virtualKey: key, keyDown: down) else {
            finish(false, "event-creation-failed")
        }
        event.flags = flags
        event.postToPid(app.processIdentifier)
    }
    pause(delay)
}

enum Confirmation { case enter, number, click, space, reverseSpace }
enum Step {
    case type(String), burst(String), key(CGKeyCode), chord(CGKeyCode, CGEventFlags)
    case value(String), panel(Bool), convert(String, Confirmation)
}
struct InputCase {
    let id: String
    let title: String
    let steps: [Step]
}
func literal(_ id: String, _ roman: String, _ marked: String, _ committed: String? = nil) -> InputCase {
    InputCase(id: id, title: roman, steps: [.type(roman), .value(marked), .key(36), .value(committed ?? marked), .panel(false)])
}
let corpus: [InputCase] = [
    literal("IN01", "aiueo", "あいうえお"),
    literal("IN02", "ma-ji", "まーじ"),
    literal("IN03", "su-pa-", "すーぱー"),
    literal("IN04", "ko-hi-", "こーひー"),
    literal("IN05", "gakkou", "がっこう"),
    literal("IN06", "kitte", "きって"),
    literal("IN07", "zasshi", "ざっし"),
    literal("IN08", "kyashucho", "きゃしゅちょ"),
    literal("IN09", "xtsuxya", "っゃ"),
    literal("IN10", "konnichiha", "こんにちは"),
    literal("IN11", "konnya", "こんにゃ"),
    literal("IN12", "nna", "んな"),
    literal("IN13", "nihon", "にほn", "にほん"),
    literal("IN14", "n", "n", "ん"),
    literal("IN15", "nn", "ん"),
    literal("IN16", "k", "k"),
    literal("IN17", "2026", "2026"),
    InputCase(id: "IN18", title: "末尾削除と再入力", steps: [.type("soshiki"), .value("そしき"), .key(51), .value("そし"), .type("ka"), .value("そしか"), .key(36), .value("そしか")]),
    InputCase(id: "IN19", title: "未完成子音の削除", steps: [.type("ky"), .value("ky"), .key(51), .value("k"), .type("a"), .value("か"), .key(36), .value("か")]),
    InputCase(id: "IN20", title: "長音の途中編集とカーソル", steps: [.type("ma-ji"), .key(123), .key(51), .value("まじ"), .type("-"), .value("まーじ"), .key(124), .key(36), .value("まーじ")]),
    InputCase(id: "IN21", title: "先頭でのDeleteと左右端", steps: [.type("ai"), .key(123), .key(123), .key(123), .key(51), .value("あい"), .type("u"), .value("うあい"), .key(124), .key(124), .key(124), .key(36), .value("うあい")]),
    InputCase(id: "IN22", title: "Escで未確定取消後に再入力", steps: [.type("soshiki"), .key(53), .value(""), .panel(false), .type("a"), .key(36), .value("あ")]),
    InputCase(id: "IN23", title: "Escで既存本文を保持", steps: [.type("a"), .key(36), .type("soshiki"), .value("あそしき"), .key(53), .value("あ")]),
    InputCase(id: "IN24", title: "F7カタカナ確定", steps: [.type("ma-ji"), .key(98), .value("マージ"), .key(36), .value("マージ")]),
    InputCase(id: "IN25", title: "F7→F6ひらがなへ戻す", steps: [.type("ma-ji"), .key(98), .value("マージ"), .key(97), .value("まーじ"), .key(36), .value("まーじ")]),
    InputCase(id: "IN26", title: "英数切替で末尾n確定・直接入力・かな復帰", steps: [.type("nihon"), .key(102), .value("にほん"), .type("ma-ji"), .value("にほんma-ji"), .key(104), .type("a"), .key(36), .value("にほんma-jiあ")]),
    InputCase(id: "IN27", title: "確定済み本文のDelete・改行・空白", steps: [.type("ai"), .key(36), .key(51), .value("あ"), .key(36), .value("あ\n"), .key(49), .value("あ\n ")]),
    InputCase(id: "IN28", title: "変換候補からEscを2回", steps: [.type("soshiki"), .key(49), .panel(true), .key(53), .value("そしき"), .panel(false), .key(53), .value(""), .type("i"), .key(36), .value("い")]),
    InputCase(id: "IN29", title: "通常変換・Enter", steps: [.type("soshiki"), .convert("組織", .enter), .value("組織")]),
    InputCase(id: "IN30", title: "長音変換・候補番号", steps: [.type("ma-ji"), .convert("マージ", .number), .value("マージ")]),
    InputCase(id: "IN31", title: "候補から編集して読み確定", steps: [.type("ma-ji"), .key(49), .panel(true), .key(123), .panel(false), .key(51), .value("まじ"), .type("-"), .value("まーじ"), .key(36), .value("まーじ")]),
    InputCase(id: "IN32", title: "候補を閉じF7で確定", steps: [.type("ma-ji"), .key(49), .panel(true), .key(98), .panel(false), .value("マージ"), .key(36), .value("マージ")]),
    InputCase(id: "IN33", title: "Spaceの候補移動と循環", steps: [.type("soshiki"), .convert("組織", .space), .value("組織")]),
    InputCase(id: "IN34", title: "Shift+Spaceの逆移動と循環", steps: [.type("soshiki"), .convert("組織", .reverseSpace), .value("組織")]),
    InputCase(id: "IN35", title: "候補クリック選択とReturn確定", steps: [.type("ma-ji"), .convert("マージ", .click), .value("マージ")]),
    literal("IN36", "konnichihasekaikyoumoyoroshiku", "こんにちはせかいきょうもよろしく"),
    literal("IN37", "kan'i", "かんい"),
    literal("IN38", "soshiki,nihon.", "そしき、にほん。"),
    literal("IN39", "KYA", "KYA"),
    literal("IN40", "nni", "んに"),
    literal("IN41", "nnu", "んぬ"),
    literal("IN42", "nne", "んね"),
    literal("IN43", "nno", "んの"),
    literal("IN44", "shin'you", "しんよう"),
    literal("IN45", "n,", "ん、"),
    InputCase(id: "IN46", title: "直接入力でASCII句読点を保持", steps: [.key(102), .type("kan'i,ma-ji."), .value("kan'i,ma-ji."), .key(104)]),
    InputCase(id: "IN47", title: "んの区切りを途中で挿入・削除", steps: [.type("kai"), .key(123), .type("n'"), .value("かんい"), .key(51), .value("かい"), .type("n'a"), .value("かんあい"), .key(36), .value("かんあい")]),
    InputCase(id: "IN48", title: "128文字の連続入力", steps: [.burst(String(repeating: "a", count: 128)), .value(String(repeating: "あ", count: 128)), .key(36), .value(String(repeating: "あ", count: 128))]),
    InputCase(id: "IN49", title: "変換上限超過でも257文字を失わず読み確定", steps: [.burst(String(repeating: "a", count: 257)), .value(String(repeating: "あ", count: 257)), .key(49), .panel(true), .key(36), .value(String(repeating: "あ", count: 257)), .panel(false)]),
    InputCase(id: "IN50", title: "末尾nから日本へ変換", steps: [.type("nihon"), .value("にほn"), .convert("日本", .enter)]),
    InputCase(id: "IN51", title: "拗音から東京へ変換", steps: [.type("toukyou"), .value("とうきょう"), .convert("東京", .enter)]),
    InputCase(id: "IN52", title: "促音から学校へ変換", steps: [.type("gakkou"), .value("がっこう"), .convert("学校", .number)]),
    InputCase(id: "IN53", title: "濁音から会議へ変換", steps: [.type("kaigi"), .value("かいぎ"), .convert("会議", .enter)]),
    InputCase(id: "IN54", title: "日本語の変換", steps: [.type("nihongo"), .value("にほんご"), .convert("日本語", .enter)]),
    InputCase(id: "IN55", title: "コーヒーの変換", steps: [.type("ko-hi-"), .value("こーひー"), .convert("コーヒー", .number)]),
    InputCase(id: "IN56", title: "スーパーの変換", steps: [.type("su-pa-"), .value("すーぱー"), .convert("スーパー", .click)]),
    InputCase(id: "IN57", title: "コンピューターの変換", steps: [.type("konpyu-ta-"), .value("こんぴゅーたー"), .convert("コンピューター", .enter)]),
    InputCase(id: "IN58", title: "かんいから簡易へ変換", steps: [.type("kan'i"), .value("かんい"), .convert("簡易", .enter)]),
    InputCase(id: "IN59", title: "しんようから信用へ変換", steps: [.type("shin'you"), .value("しんよう"), .convert("信用", .enter)])
]
let keyMap: [Character: CGKeyCode] = [
    "a":0,"s":1,"d":2,"f":3,"h":4,"g":5,"z":6,"x":7,"c":8,"v":9,"b":11,
    "q":12,"w":13,"e":14,"r":15,"y":16,"t":17,"1":18,"2":19,"3":20,"4":21,
    "6":22,"5":23,"=":24,"9":25,"7":26,"-":27,"8":28,"0":29,
    "o":31,"u":32,"i":34,"p":35,"l":37,"j":38,"'":39,"k":40,";":41,
    ",":43,"/":44,"n":45,"m":46,".":47
]
guard let ime = NSRunningApplication.runningApplications(withBundleIdentifier: "io.github.myzkey.inputmethod.oreoreime").first else { finish(false, "own-ime-not-running") }
let imeApplication = AXUIElementCreateApplication(ime.processIdentifier)
observations["imeBuild"] = ime.bundleURL.flatMap(Bundle.init(url:))?.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "unknown"
func candidates(_ element: AXUIElement, depth: Int = 0) -> [AXUIElement] {
    guard depth < 12 else { return [] }
    if attribute(element, kAXRoleAttribute) as? String == kAXButtonRole,
       let identifier = attribute(element, kAXIdentifierAttribute) as? String,
       identifier.hasPrefix("OreoreIME.candidate."),
       let index = Int(identifier.dropFirst("OreoreIME.candidate.".count)), (1...8).contains(index) { return [element] }
    return children(element).flatMap { candidates($0, depth: depth + 1) }
}
func selected(_ element: AXUIElement) -> Bool {
    var current = element
    for _ in 0..<4 {
        if attribute(current, kAXSelectedAttribute) as? Bool == true { return true }
        guard let parent = attribute(current, kAXParentAttribute) else { break }
        current = parent as! AXUIElement
    }
    return false
}
func waitFor(_ predicate: () -> Bool, timeout: Double = 1) -> Bool {
    let end = Date().addingTimeInterval(timeout)
    repeat { if predicate() { return true }; pause(0.025) } while Date() < end
    return predicate()
}
var completed: [[String: Any]] = []
var checks: [[String: Any]] = []
func require(_ result: Bool, _ reason: String, details: [String: Any] = [:]) {
    checks.append(["passed": result, "check": reason].merging(details) { _, new in new })
    if !result {
        observations["cases"] = completed
        observations["failedChecks"] = checks
        finish(false, reason)
    }
}
func expectValue(_ expected: String) {
    let ok = waitFor { attribute(field, kAXValueAttribute) as? String == expected }
    require(ok, "field-value", details: ["expected": expected, "actual": attribute(field, kAXValueAttribute) as? String ?? "<unavailable>"])
}
func convert(_ surface: String, _ confirmation: Confirmation) {
    post(49)
    require(waitFor({ candidates(imeApplication).contains { attribute($0, kAXTitleAttribute) as? String == surface } }, timeout: 5), "candidate-surface", details: ["expected": surface])
    var target = candidates(imeApplication).first { attribute($0, kAXTitleAttribute) as? String == surface }!
    if confirmation == .space || confirmation == .reverseSpace {
        // Exercise a real selection change, then return to the requested surface.
        post(49, flags: confirmation == .reverseSpace ? .maskShift : [])
        var count = 0
        while !candidates(imeApplication).contains(where: { attribute($0, kAXTitleAttribute) as? String == surface && selected($0) }), count < 110 {
            post(49, flags: confirmation == .reverseSpace ? .maskShift : [])
            count += 1
        }
        require(count < 110, "candidate-cycle", details: ["steps": count + 1])
    } else if confirmation == .enter {
        let index = Int((attribute(target, kAXIdentifierAttribute) as? String ?? "").split(separator: ".").last ?? "") ?? 0
        require((1...8).contains(index), "visible-candidate-index")
        for _ in 1..<index { post(125) }
    }
    switch confirmation {
    case .click:
        require(focused() && actions(target).contains(kAXPressAction), "candidate-pressable")
        _ = AXUIElementPerformAction(target, kAXPressAction as CFString)
    case .number:
        let index = Int((attribute(target, kAXIdentifierAttribute) as? String ?? "").split(separator: ".").last ?? "") ?? 0
        let codes: [CGKeyCode] = [18,19,20,21,23,22,26,28]
        require((1...8).contains(index), "visible-candidate-index")
        post(codes[index - 1])
    default:
        target = candidates(imeApplication).first { attribute($0, kAXTitleAttribute) as? String == surface }!
        require(selected(target), "candidate-highlight")
    }
    expectValue(surface)
    require(!candidates(imeApplication).isEmpty, "selection-remains-unconfirmed")
    post(36)
    expectValue(surface)
    require(waitFor { candidates(imeApplication).isEmpty }, "candidate-hidden-after-commit")
}
let requestedCases = ProcessInfo.processInfo.environment["OREOREIME_TEST_CASES"].map { Set($0.split(separator: ",").map(String.init)) }
if let requestedCases {
    require(!requestedCases.isEmpty && requestedCases.isSubset(of: Set(corpus.map(\.id))), "valid-case-filter")
}
var previousValue = ""
for test in corpus where requestedCases == nil || requestedCases!.contains(test.id) {
    observations["currentCase"] = test.id
    observations["currentTitle"] = test.title
    checks = []
    require(focused(), "fixture-focus")
    expectValue(previousValue)
    post(104) // Return to hiragana after a direct/katakana case.
    if !previousValue.isEmpty {
        post(0, flags: .maskCommand)
        post(51)
        expectValue("")
    }
    for step in test.steps {
        switch step {
        case .type(let text), .burst(let text):
            let delay: Double
            if case .burst = step { delay = 0 } else { delay = 0.025 }
            for char in text {
                let lower = Character(String(char).lowercased())
                guard let code = keyMap[lower] else { finish(false, "unsupported-fixed-key") }
                post(code, flags: char == lower ? [] : .maskShift, delay: delay)
            }
        case .key(let code): post(code)
        case .chord(let code, let flags): post(code, flags: flags)
        case .value(let text): expectValue(text)
        case .panel(let visible):
            require(waitFor({ !candidates(imeApplication).isEmpty == visible }, timeout: visible ? 5 : 1), "candidate-visibility", details: ["expected": visible])
        case .convert(let surface, let confirmation): convert(surface, confirmation)
        }
    }
    previousValue = attribute(field, kAXValueAttribute) as? String ?? "<unavailable>"
    completed.append(["id":test.id, "title":test.title, "passed":true, "checks":checks, "final":previousValue])
    FileHandle.standardError.write(Data("PASS \(test.id): \(test.title)\n".utf8))
}
observations["cases"] = completed
observations.removeValue(forKey: "currentCase")
observations.removeValue(forKey: "currentTitle")
finish(true, "fixed-input-corpus")
