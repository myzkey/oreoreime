import AppKit
import Carbon

/// Disposable AppKit client for exercising the installed IME without typing
/// into another app. A separate, already-authorized driver posts test keys.
@MainActor final class NativeHost: NSObject, NSApplicationDelegate {
    private var sourceID: String { selection == "apple" ? "com.apple.inputmethod.Kotoeri.RomajiTyping.Japanese" : "io.github.myzkey.inputmethod.oreoreime.Japanese" }
    private var window: NSWindow!
    private var field: NSTextView!
    private var originalSource: String?
    private var finished = false
    private let stateURL = URL(fileURLWithPath: CommandLine.arguments[1])
    private let selection = CommandLine.arguments[2]
    private var lastObservedSource: String?
    var passed = false
    private var observations: [[String: String]] = []
    private let testCase = CommandLine.arguments.count == 4 ? CommandLine.arguments[3] : nil
    private var referenceCase: Bool { testCase?.hasPrefix("reference-") == true }
    private var referenceStep = 0
    private var referencePhases: [String] {
        if testCase == "reference-edit" { return ["reading", "space", "letter", "return"] }
        if testCase == "reference-delete" { return ["reading", "space", "delete", "escape", "return"] }
        if testCase == "reference-layout" { return ["reading", "space", "tab", "number", "return"] }
        if testCase == "reference-hold" { return ["reading", "space", "space-again", "hold"] }
        return testCase == "reference-keys"
            ? ["reading", "tab", "ctrl-n", "ctrl-p", "shift-down", "escape", "escape-again", "return"]
            : ["reading", "space", "space-again", "down", "number", "return"]
    }
    private var liveCase: String? { testCase?.hasPrefix("live-") == true ? testCase : nil }
    private var stableSideCase: Bool { testCase == "stable-suggestions" }
    private var suggestionCase: Bool { testCase == "suggestions" || stableSideCase }
    private var positionCase: String? { liveCase == nil && !suggestionCase && !referenceCase ? testCase : nil }
    private var expectedConfirmation = "組織"
    private var typedAt: Date?
    private var prefix: String { positionCase == nil ? "" : "既存文の" }

    func applicationDidFinishLaunching(_ notification: Notification) {
        window = NSWindow(contentRect: NSRect(x: 100, y: 100, width: 520, height: 220),
                          styleMask: [.titled, .closable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.title = "OreoreIME NativeHost 検証専用"
        field = NSTextView(frame: NSRect(x: 20, y: 20, width: 480, height: 180))
        field.font = .systemFont(ofSize: 28)
        field.isRichText = false
        if let positionCase {
            let parts = positionCase.split(separator: ":").map(String.init)
            guard parts.count == 2, let screen = Int(parts[0]), NSScreen.screens.indices.contains(screen),
                  ["top-left","top-right","bottom-left","bottom-right"].contains(parts[1]) else { exit(2) }
            window.setFrame(NSScreen.screens[screen].visibleFrame.insetBy(dx: 16, dy: 16), display: true)
            let bounds = window.contentView!.bounds
            field.frame = CGRect(x: parts[1].hasSuffix("right") ? bounds.maxX - 330 : 10,
                                 y: parts[1].hasPrefix("top") ? bounds.maxY - 80 : 10, width: 320, height: 70)
            field.string = prefix
            field.setSelectedRange(NSRange(location: prefix.utf16.count, length: 0))
        }
        window.contentView?.addSubview(field)
        window.makeKeyAndOrderFront(nil)
        window.makeFirstResponder(field)
        NSApp.activate()
        later(0.5) { self.selectSource() }
        later(referenceCase ? 25 : 12) { if !self.finished { self.finish(false, "timeout") } }
    }

    private func later(_ seconds: Double, _ action: @escaping @MainActor () -> Void) {
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds) {
            if !self.finished { action() }
        }
    }

    private func selectSource() {
        record("ready")
        guard NSApp.isActive else { finish(false, "app-inactive"); return }
        guard window.isKeyWindow, window.firstResponder === field else { finish(false, "field-unfocused"); return }
        guard let context = field.inputContext else { finish(false, "input-context-unavailable"); return }
        guard field.string == prefix, !field.hasMarkedText() else { finish(false, "fixture-not-empty"); return }
        guard context.keyboardInputSources?.contains(sourceID) == true else { finish(false, "source-not-in-context"); return }
        originalSource = context.selectedKeyboardInputSource
        // Every comparison starts at the same standard source. Only the context
        // variant assigns OreoreIME inside the host; the others never do so.
        context.selectedKeyboardInputSource = "com.apple.inputmethod.Kotoeri.RomajiTyping.Japanese"
        later(0.3) {
            self.record("baseline")
            if self.selection == "context" || self.selection == "apple" {
                context.selectedKeyboardInputSource = self.sourceID
            } else {
                self.signal("select-" + self.selection)
            }
            self.waitForSelection(until: Date().addingTimeInterval(4))
        }
    }

    private func waitForSelection(until deadline: Date) {
        let selected = field.inputContext?.selectedKeyboardInputSource
        if selected != lastObservedSource { record("selecting"); lastObservedSource = selected }
        if selected == sourceID {
            record("selected"); typedAt = Date()
            if referenceCase { runReferenceStep(); return }
            signal("reading")
            waitForReading(until: Date().addingTimeInterval(4))
        } else if Date() >= deadline {
            record("selection-rejected"); finish(false, "selection-rejected")
        } else {
            later(0.05) { self.waitForSelection(until: deadline) }
        }
    }

    private func runReferenceStep() {
        guard referenceStep < referencePhases.count else { finish(true, "reference-observed"); return }
        guard NSApp.isActive, window.isKeyWindow else { record("focus-interrupted"); finish(false, "focus-changed"); return }
        let phase = referencePhases[referenceStep]
        signal(phase)
        if phase == "hold" { later(12) { self.finish(true, "reference-hold-complete") }; return }
        func awaitAcknowledgement() {
            guard !finished else { return }
            guard NSApp.isActive, window.isKeyWindow else { record("focus-interrupted"); finish(false, "focus-changed"); return }
            let url = URL(fileURLWithPath: stateURL.path + ".ack.json")
            if let data = try? Data(contentsOf: url), let ack = try? JSONSerialization.jsonObject(with: data) as? [String:Any], ack["phase"] as? String == phase {
                record("after-" + phase); referenceStep += 1
                later(0.02) { self.runReferenceStep() }
            } else { later(0.02) { awaitAcknowledgement() } }
        }
        later(0.02) { awaitAcknowledgement() }
    }
    private func waitForReading(until deadline: Date) {
        guard NSApp.isActive, window.isKeyWindow else { record("focus-interrupted"); finish(false, "focus-changed"); return }
        if suggestionCase, field.string == prefix + "そしき", field.hasMarkedText() {
            record("reading-without-space"); expectedConfirmation = "そしき"; signal("suggestions")
            later(stableSideCase ? 0.4 : 2) { self.signal("return"); self.waitForConfirmation(until: Date().addingTimeInterval(3)) }
        } else if let liveCase, field.string == prefix + "組織", field.hasMarkedText() {
            record("live-preview")
            if liveCase == "live-escape" {
                expectedConfirmation = "そしき"; signal("escape")
                waitForRestoredReading(until: Date().addingTimeInterval(2))
            } else {
                signal("return"); waitForConfirmation(until: Date().addingTimeInterval(3))
            }
        } else if liveCase == nil, [prefix + "そしき", prefix + "組織"].contains(field.string), field.hasMarkedText() {
            record("reading")
            signal("space")
            later(2) {
                self.record("candidate-selection")
                // Both conversion modes keep their preview marked until confirmation.
                guard [self.prefix + "そしき", self.prefix + "組織"].contains(self.field.string), self.field.hasMarkedText() else {
                    self.finish(false, "selection-reading-mismatch"); return
                }
                if self.positionCase != nil {
                    self.signal("geometry")
                    self.later(0.5) {
                        self.signal("return")
                        self.waitForConfirmation(until: Date().addingTimeInterval(3))
                    }
                } else {
                    self.signal("return")
                    self.waitForConfirmation(until: Date().addingTimeInterval(3))
                }
            }
        } else if Date() >= deadline {
            record("reading"); finish(false, "reading-mismatch")
        } else {
            later(0.05) { self.waitForReading(until: deadline) }
        }
    }

    private func waitForRestoredReading(until deadline: Date) {
        if field.string == prefix + "そしき", field.hasMarkedText() {
            record("restored-reading"); signal("return")
            waitForConfirmation(until: Date().addingTimeInterval(3))
        } else if Date() >= deadline { finish(false, "escape-did-not-restore-reading") }
        else { later(0.02) { self.waitForRestoredReading(until: deadline) } }
    }
    private func waitForConfirmation(until deadline: Date) {
        if field.string == prefix + expectedConfirmation, !field.hasMarkedText() {
            record("confirmed"); finish(true, "confirmation")
        } else if Date() >= deadline {
            record("confirmed"); finish(false, "confirmation-mismatch")
        } else {
            later(0.05) { self.waitForConfirmation(until: deadline) }
        }
    }

    private func signal(_ phase: String) {
        var state: [String: Any] = ["phase": phase, "pid": ProcessInfo.processInfo.processIdentifier]
        if referenceCase { state["reference"] = true; state["referenceSource"] = sourceID }
        if stableSideCase { state["stableSide"] = true }
        if stableSideCase && phase == "reading" {
            let rect = field.firstRect(forCharacterRange: NSRange(location: field.selectedRange().location, length: 0), actualRange: nil)
            state["expectedCaret"] = [rect.minX, NSScreen.screens.first!.frame.maxY - rect.maxY, rect.width, rect.height]
        }
        if phase == "geometry" || phase == "suggestions" {
            let rect = field.firstRect(forCharacterRange: NSRange(location: field.markedRange().location, length: 1), actualRange: nil)
            let top = NSScreen.screens.first!.frame.maxY
            state["expectedCaret"] = [rect.minX, top - rect.maxY, rect.width, rect.height]
            state["positionCase"] = positionCase
        }
        if let data = try? JSONSerialization.data(withJSONObject: state) { try? data.write(to: stateURL, options: .atomic) }
    }

    private func record(_ phase: String) {
        var snapshot = ["phase": phase, "source": field.inputContext?.selectedKeyboardInputSource ?? "none",
                        "isCurrentContext": String(NSTextInputContext.current === field.inputContext),
                        "allowedLocales": (field.inputContext?.allowedInputSourceLocales ?? []).joined(separator: ","),
                        "text": field.string, "marked": String(field.hasMarkedText()),
                        "appActive": String(NSApp.isActive), "windowKey": String(window.isKeyWindow),
                        "frontApplication": NSWorkspace.shared.frontmostApplication?.bundleIdentifier ?? "unknown",
                        "elapsedSinceTypingMs": String((typedAt.map { Date().timeIntervalSince($0) } ?? 0) * 1000)]
        if phase == "ready" {
            snapshot["availableSources"] = (field.inputContext?.keyboardInputSources ?? []).joined(separator: ",")
            for (name, includeAll) in [("tisEnabled", false), ("tisInstalled", true)] {
                let sources = TISCreateInputSourceList(nil, includeAll)?.takeRetainedValue() as? [TISInputSource] ?? []
                func property(_ source: TISInputSource, _ key: CFString) -> String {
                    guard let value = TISGetInputSourceProperty(source, key) else { return "" }
                    return String(describing: Unmanaged<AnyObject>.fromOpaque(value).takeUnretainedValue())
                }
                let own = sources.filter { property($0, kTISPropertyBundleID) == "io.github.myzkey.inputmethod.oreoreime" }.map { source in
                    ["id": property(source, kTISPropertyInputSourceID), "mode": property(source, kTISPropertyInputModeID),
                     "type": property(source, kTISPropertyInputSourceType), "enabled": property(source, kTISPropertyInputSourceIsEnabled),
                     "selectable": property(source, kTISPropertyInputSourceIsSelectCapable)]
                }
                if let data = try? JSONSerialization.data(withJSONObject: own, options: [.sortedKeys]) {
                    snapshot[name] = String(decoding: data, as: UTF8.self)
                }
            }
        }
        if referenceCase {
            // Only fixed fixture text is retained. Unexpected learned surfaces
            // are represented by length; no surrounding app text is inspected.
            func allowed(_ value: String) -> Bool {
                var rest = value
                for token in ["そしき", "組織", "か", "組式", "そし", "そ", "sh", "s", "k", "1", "2", " ", "\n"] { rest = rest.replacingOccurrences(of: token, with: "") }
                return rest.isEmpty
            }
            if !allowed(field.string) { snapshot["text"] = "<other:\(field.string.utf16.count)>" }
            let range = field.markedRange()
            if range.location != NSNotFound, NSMaxRange(range) <= field.string.utf16.count {
                let marked = (field.string as NSString).substring(with: range)
                snapshot["markedText"] = allowed(marked) ? marked : "<other:\(marked.utf16.count)>"
            }
            snapshot["selectedRange"] = NSStringFromRange(field.selectedRange())
            snapshot["markedRange"] = NSStringFromRange(range)
        }
        observations.append(snapshot)
    }

    private func finish(_ success: Bool, _ reason: String) {
        guard !finished else { return }
        finished = true; passed = success
        let report: [String: Any] = ["passed": success, "reason": reason, "observations": observations,
                                      "selection": selection, "client": Bundle.main.bundleIdentifier ?? "unknown",
                                      "scope": "NativeHost only; not TextEdit or Chrome acceptance"]
        if let data = try? JSONSerialization.data(withJSONObject: report, options: [.prettyPrinted, .sortedKeys]),
           let output = String(data: data, encoding: .utf8) { print(output) }
        if !referenceCase || NSApp.isActive { field?.inputContext?.discardMarkedText() }
        if let originalSource, !referenceCase || NSApp.isActive {
            field?.inputContext?.selectedKeyboardInputSource = originalSource
        }
        signal("finished")
        exit(success ? 0 : 1)
    }
}

guard (3...4).contains(CommandLine.arguments.count), ["context", "tis", "shortcut", "apple"].contains(CommandLine.arguments[2]) else {
    print("Usage: NativeHost state-file context|tis|shortcut [screen:top-left|top-right|bottom-left|bottom-right]"); exit(2)
}
let app = NSApplication.shared
app.setActivationPolicy(.regular)
let delegate = NativeHost()
app.delegate = delegate
withExtendedLifetime(delegate) { app.run() }
exit(delegate.passed ? 0 : 1)
