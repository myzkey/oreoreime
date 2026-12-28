import AppKit
import Carbon
import ApplicationServices

// Sends only the fixed fixture sequence to the disposable NativeHost process.
// Does not monitor keyboard events or request permissions. The select-tis
// fixture phase selects only the exact installed source verified below.
guard CommandLine.arguments.count == 2, CGPreflightPostEventAccess() else {
    print("Existing PostEvent access unavailable; no permission was requested."); exit(3)
}
let stateURL = URL(fileURLWithPath: CommandLine.arguments[1])
let deadline = Date().addingTimeInterval(15)
var delivered: Set<String> = []
func verified(_ pid: Int32) -> Bool {
    NSWorkspace.shared.frontmostApplication?.processIdentifier == pid &&
    ["io.github.myzkey.oreoreime.NativeHost", "io.github.myzkey.oreoreime.NativeHostSandbox"].contains(NSRunningApplication(processIdentifier: pid)?.bundleIdentifier ?? "")
}
func post(_ code: CGKeyCode, down: Bool, flags: CGEventFlags = [], modifier: Bool = false, pid: Int32, global: Bool = false) {
    guard verified(pid), let event = CGEvent(keyboardEventSource: CGEventSource(stateID: .privateState), virtualKey: code, keyDown: down) else { exit(4) }
    if modifier { event.type = .flagsChanged }
    event.flags = flags
    if global { event.post(tap: .cghidEventTap) } else { event.postToPid(pid) }
}
func sourceProperty(_ source: TISInputSource, _ key: CFString) -> String {
    guard let value = TISGetInputSourceProperty(source, key) else { return "" }
    return String(describing: Unmanaged<AnyObject>.fromOpaque(value).takeUnretainedValue())
}
func attribute(_ element: AXUIElement, _ key: String) -> CFTypeRef? {
    var raw: CFTypeRef?
    guard AXUIElementCopyAttributeValue(element,key as CFString,&raw) == .success else { return nil }
    return raw
}
func hasCandidateList(_ element: AXUIElement, depth: Int = 0) -> Bool {
    if attribute(element,kAXIdentifierAttribute) as? String == "OreoreIME.CandidateList" { return true }
    return depth < 14 && (attribute(element,kAXChildrenAttribute) as? [AXUIElement] ?? []).contains { hasCandidateList($0,depth:depth+1) }
}
func containsOrganization(_ element: AXUIElement, depth: Int = 0) -> Bool {
    if attribute(element,kAXRoleAttribute) as? String == kAXButtonRole,
       [attribute(element,kAXTitleAttribute) as? String, attribute(element,kAXDescriptionAttribute) as? String].contains("組織") { return true }
    return depth < 14 && (attribute(element,kAXChildrenAttribute) as? [AXUIElement] ?? []).contains { containsOrganization($0,depth:depth+1) }
}
var sideSamples: [[String:Any]] = []
func observeSide(_ state: [String:Any]) {
    guard state["stableSide"] as? Bool == true, let caret = state["expectedCaret"] as? [Double], caret.count == 4,
          let ime = NSRunningApplication.runningApplications(withBundleIdentifier:"io.github.myzkey.inputmethod.oreoreime").first,
          let windows = attribute(AXUIElementCreateApplication(ime.processIdentifier),kAXWindowsAttribute) as? [AXUIElement],
          let window = windows.first(where: { hasCandidateList($0) }),
          let p = attribute(window,kAXPositionAttribute), let s = attribute(window,kAXSizeAttribute) else { return }
    var point = CGPoint.zero, size = CGSize.zero
    guard AXValueGetValue(p as! AXValue,.cgPoint,&point), AXValueGetValue(s as! AXValue,.cgSize,&size) else { return }
    let frame = CGRect(origin:point,size:size)
    let side = frame.maxY <= caret[1] + 2 ? "above" : frame.minY >= caret[1] + caret[3] - 2 ? "below" : "overlap"
    sideSamples.append(["side":side,"height":Double(size.height),"edge":Double(side == "above" ? frame.maxY : frame.minY)])
}
func captureGeometry(_ state: [String:Any]) {
    var report: [String:Any] = ["passed":false,"positionCase":state["positionCase"] ?? "unknown"]
    if AXIsProcessTrusted(), let expected = state["expectedCaret"] as? [Double], expected.count == 4,
       let ime = NSRunningApplication.runningApplications(withBundleIdentifier:"io.github.myzkey.inputmethod.oreoreime").first,
       let windows = attribute(AXUIElementCreateApplication(ime.processIdentifier),kAXWindowsAttribute) as? [AXUIElement],
       let window = windows.first(where: { hasCandidateList($0) }),
       let p = attribute(window,kAXPositionAttribute), let s = attribute(window,kAXSizeAttribute) {
        var point = CGPoint.zero, size = CGSize.zero
        if AXValueGetValue(p as! AXValue,.cgPoint,&point), AXValueGetValue(s as! AXValue,.cgSize,&size) {
            let panel = CGRect(origin:point,size:size), caret = CGRect(x:expected[0],y:expected[1],width:expected[2],height:expected[3])
            let top = NSScreen.screens.first!.frame.maxY
            let screen = NSScreen.screens.first { CGRect(x:$0.frame.minX,y:top-$0.frame.maxY,width:$0.frame.width,height:$0.frame.height).contains(CGPoint(x:caret.midX,y:caret.midY)) }
            let visible = screen.map { CGRect(x:$0.visibleFrame.minX,y:top-$0.visibleFrame.maxY,width:$0.visibleFrame.width,height:$0.visibleFrame.height) }
            let x = visible.map { min(max(caret.minX,$0.minX),$0.maxX-panel.width) }
            let gap = max(0,max(caret.minY-panel.maxY,panel.minY-caret.maxY))
            let xError = x.map { abs(panel.minX-$0) } ?? 1e6
            let onScreen = visible?.insetBy(dx:-2,dy:-2).contains(panel) ?? false
            let overlap = panel.intersection(caret)
            report.merge(["passed":gap<=16 && xError<=8 && onScreen && !(overlap.width>1 && overlap.height>1),
                          "expectedCaret":expected,"panelFrame":[panel.minX,panel.minY,panel.width,panel.height],
                          "verticalGap":gap,"horizontalError":xError,"panelOnCaretScreen":onScreen,"screenScale":screen?.backingScaleFactor ?? 0]) { _,new in new }
        }
    }
    if state["stableSide"] as? Bool == true {
        observeSide(state)
        let sides = Set(sideSamples.compactMap { $0["side"] as? String })
        let heights = Set(sideSamples.compactMap { $0["height"] as? Double })
        let stable = sides.count == 1 && !sides.contains("overlap") && heights.count >= 2
        report["sideSamples"] = sideSamples; report["stableThroughSizeChanges"] = stable
        report["passed"] = report["passed"] as? Bool == true && stable
    }
    if let data = try? JSONSerialization.data(withJSONObject:report,options:[.prettyPrinted,.sortedKeys]) {
        try? data.write(to:URL(fileURLWithPath:stateURL.path+".position.json"),options:.atomic)
    }
}
var referenceTrace: [[String:Any]] = []
func inputMethodWindows(_ source: String) -> [[String:Any]] {
    let own = source.hasPrefix("io.github.myzkey")
    let identifiers = own ? ["io.github.myzkey.inputmethod.oreoreime"] : ["com.apple.inputmethod.Kotoeri.RomajiTyping", "com.apple.JapaneseIM.RomajiTyping", "com.apple.TextInputUI.xpc.CursorUIViewService", "com.apple.TextInputMenuAgent"]
    let apps = identifiers.flatMap { NSRunningApplication.runningApplications(withBundleIdentifier:$0) }
    return apps.compactMap { app in
        let root = AXUIElementCreateApplication(app.processIdentifier)
        AXUIElementSetMessagingTimeout(root,0.1)
        _ = attribute(root,kAXRoleAttribute)
        var rawWindows: CFTypeRef?
        let status = AXUIElementCopyAttributeValue(root,kAXWindowsAttribute as CFString,&rawWindows)
        let windows = rawWindows as? [AXUIElement] ?? []
        let frames: [[String:Any]] = windows.compactMap { window in
            guard let p = attribute(window,kAXPositionAttribute), let s = attribute(window,kAXSizeAttribute) else { return nil }
            var point = CGPoint.zero, size = CGSize.zero
            guard AXValueGetValue(p as! AXValue,.cgPoint,&point), AXValueGetValue(s as! AXValue,.cgSize,&size) else { return nil }
            var roles: [String:Int] = [:], selected = 0, count = 0
            func walk(_ e: AXUIElement, depth: Int = 0) {
                guard depth < 12, count < 400 else { return }; count += 1
                let role = attribute(e,kAXRoleAttribute) as? String ?? "unknown"; roles[role,default:0] += 1
                if attribute(e,kAXSelectedAttribute) as? Bool == true { selected += 1 }
                for child in attribute(e,kAXChildrenAttribute) as? [AXUIElement] ?? [] { walk(child,depth:depth+1) }
            }
            walk(window)
            return ["frame":[point.x,point.y,size.width,size.height],"roles":roles,"selectedElements":selected]
        }
        return ["bundle":app.bundleIdentifier ?? "unknown","windows":frames,"status":status.rawValue]
    }
}
while Date() < deadline {
    if let data = try? Data(contentsOf: stateURL),
       let state = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
       let phase = state["phase"] as? String, let pid = state["pid"] as? Int32 {
        if phase == "finished" { exit(0) }
        if !delivered.contains(phase) {
            guard verified(pid) else { print("Fixture lost focus"); exit(4) }
            if state["reference"] as? Bool == true {
                let keys: [CGKeyCode]
                var flags: CGEventFlags = []
                switch phase {
                case "reading": keys = [1,31,1,4,34,40,34]
                case "space", "space-again": keys = [49]
                case "down": keys = [125]
                case "number": keys = [19]
                case "return": keys = [36]
                case "hold": keys = []
                case "letter": keys = [40,0]
                case "delete": keys = [51]
                case "tab": keys = [48]
                case "ctrl-n": keys = [45]; flags = .maskControl
                case "ctrl-p": keys = [35]; flags = .maskControl
                case "shift-down": keys = [125]; flags = .maskShift
                case "escape", "escape-again": keys = [53]
                default: print("Unknown comparison phase"); exit(4)
                }
                for key in keys {
                    for down in [true,false] { post(key,down:down,flags:flags,pid:pid) }
                    RunLoop.current.run(until:Date().addingTimeInterval(0.06))
                }
                RunLoop.current.run(until:Date().addingTimeInterval(phase == "reading" ? 0.35 : 0.12))
                guard verified(pid) else { print("Comparison lost focus"); exit(4) }
                referenceTrace.append(["phase":phase,"ui":inputMethodWindows(state["referenceSource"] as? String ?? "")])
                let data = try JSONSerialization.data(withJSONObject:referenceTrace,options:[.prettyPrinted,.sortedKeys])
                try data.write(to:URL(fileURLWithPath:stateURL.path+".reference.json"),options:.atomic)
                let ack = try JSONSerialization.data(withJSONObject:["phase":phase])
                try ack.write(to:URL(fileURLWithPath:stateURL.path+".ack.json"),options:.atomic)
                delivered.insert(phase); continue
            }
            if phase == "geometry" || phase == "suggestions" {
                if phase == "suggestions" {
                    let deadline = Date().addingTimeInterval(1.5)
                    var found = false
                    while Date() < deadline, verified(pid) {
                        if let ime = NSRunningApplication.runningApplications(withBundleIdentifier:"io.github.myzkey.inputmethod.oreoreime").first,
                           containsOrganization(AXUIElementCreateApplication(ime.processIdentifier)) { found = true; break }
                        RunLoop.current.run(until: Date().addingTimeInterval(0.03))
                    }
                    guard found else { print("Automatic candidate was not shown before Space"); exit(4) }
                }
                captureGeometry(state); delivered.insert(phase); continue
            }
            if phase == "select-tis" {
                let sources = TISCreateInputSourceList(nil, false).takeRetainedValue() as! [TISInputSource]
                let matching = sources.filter {
                    sourceProperty($0, kTISPropertyInputSourceID) == "io.github.myzkey.inputmethod.oreoreime.Japanese" &&
                    sourceProperty($0, kTISPropertyInputModeID) == "io.github.myzkey.inputmethod.oreoreime.Japanese" &&
                    sourceProperty($0, kTISPropertyBundleID) == "io.github.myzkey.inputmethod.oreoreime" &&
                    sourceProperty($0, kTISPropertyInputSourceIsEnabled) == "1" &&
                    sourceProperty($0, kTISPropertyInputSourceIsSelectCapable) == "1"
                }
                guard matching.count == 1 else { print("Fixture source unavailable or duplicated"); exit(4) }
                let source = matching[0]
                // The host, not this API's return status, determines success.
                _ = TISSelectInputSource(source)
                delivered.insert(phase); continue
            }
            if phase == "select-shortcut" {
                for _ in 0..<3 {
                    for (code, down, flags, modifier) in [(CGKeyCode(59), true, CGEventFlags.maskControl, true),
                        (58, true, [.maskControl, .maskAlternate], true), (49, true, [.maskControl, .maskAlternate], false),
                        (49, false, [.maskControl, .maskAlternate], false), (58, false, .maskControl, true), (59, false, [], true)] {
                        post(code, down: down, flags: flags, modifier: modifier, pid: pid, global: true)
                        RunLoop.current.run(until: Date().addingTimeInterval(0.08))
                    }
                    RunLoop.current.run(until: Date().addingTimeInterval(0.2))
                    if let current = try? Data(contentsOf: stateURL),
                       let state = try? JSONSerialization.jsonObject(with: current) as? [String: Any],
                       state["phase"] as? String != phase { break }
                }
                delivered.insert(phase); continue
            }
            let keys: [CGKeyCode]
            switch phase {
            case "reading": keys = [1, 31, 1, 4, 34, 40, 34]
            case "space": keys = [49]
            case "return": keys = [36]
            case "escape": keys = [53]
            default: print("Unknown fixture phase"); exit(4)
            }
            for key in keys {
                guard verified(pid) else {
                    print("Fixture lost focus; no further keys sent."); exit(4)
                }
                for down in [true, false] {
                    post(key, down: down, pid: pid)
                }
                RunLoop.current.run(until: Date().addingTimeInterval(0.09))
                observeSide(state)
            }
            delivered.insert(phase)
        }
    }
    RunLoop.current.run(until: Date().addingTimeInterval(0.02))
}
print("Fixture timeout"); exit(4)
