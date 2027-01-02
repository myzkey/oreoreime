import AppKit
import Carbon

@MainActor final class ProbeTextView: NSTextView {
    private(set) var helloInsertions = 0
    override func insertText(_ insertString: Any, replacementRange: NSRange) {
        let value = (insertString as? String) ?? (insertString as? NSAttributedString)?.string
        if value == "Hello" { helloInsertions += 1 }
        super.insertText(insertString, replacementRange: replacementRange)
    }
}

/// User-authorized physical-key probes target only this disposable process.
/// Foreground, key-window and first-responder checks run before every key.
@MainActor final class ModeProbe: NSObject, NSApplicationDelegate, NSWindowDelegate {
    private let own = "io.github.myzkey.inputmethod.oreoreime"
    private var window: NSWindow!
    private var field: ProbeTextView!
    private var previousField: ProbeTextView?
    private var original: TISInputSource?
    private var records: [[String: Any]] = []
    private var done = false
    private var passed = false
    private let output = URL(fileURLWithPath: CommandLine.arguments[1])
    private let testCase = CommandLine.arguments.count > 2 ? CommandLine.arguments[2] : "temporary"
    private var phase = 0
    private var lastManagedSource: String?
    private var installer: Process?
    private var installAttempts = 0
    private var installSystemSource: String?
    private var originalInstallStages: Set<String> = []
    private var installedIdentityBefore: NSNumber?
    private var installerLog: URL?
    private var installStartedAt: TimeInterval = 0
    private var restoredInstallFocus = false
    private var environmentObserver: (any NSObjectProtocol)?
    private var leftTestHost = false
    private var transitionTriggered = false
    private var peer: Process?
    private var secureField: NSSecureTextField?
    private var inSecureField = false
    private var sourceBeforeSecure: String?
    private var sourceBeforeTransition: String?
    private var events: [(UInt16, String, NSEvent.ModifierFlags)] {
        let hello: [(UInt16, String, NSEvent.ModifierFlags)] = [(4,"H",.shift),(14,"e",[]),(37,"l",[]),(37,"l",[]),(31,"o",[])]
        switch testCase {
        case "secure-field":
            return hello + [(.max - 5,"secure",[]),(40,"k",[]),(0,"a",[]),(.max - 6,"normal",[]),(.max - 8,"reselect-own",[]),(40,"k",[]),(0,"a",[]),(36,"\r",[])]
        case "wake-temporary":
            return hello + [(.max - 3,"environment",[]),(.max - 4,"commit-if-marked",[]),(40,"k",[]),(0,"a",[]),(36,"\r",[])]
        case "app-switch-temporary":
            return hello + [(.max - 3,"environment",[]),(.max - 4,"commit-if-marked",[]),(40,"k",[]),(0,"a",[]),(36,"\r",[])] + hello + [(36,"\r",[])]
        case "wake-hiragana", "app-switch-hiragana":
            return [(40,"k",[]),(0,"a",[]),(.max - 3,"environment",[]),(.max - 4,"commit-if-marked",[]),(40,"k",[]),(0,"a",[]),(36,"\r",[])]
        case "wake-direct", "app-switch-direct":
            return [(.max,".Roman",[]),(0,"a",[]),(.max - 3,"environment",[]),(0,"a",[])]
        case "update-hiragana": return [(40,"k",[]),(0,"a",[]),(.max - 2,"update",[]),(40,"k",[]),(0,"a",[]),(36,"\r",[])]
        case "update-direct": return [(.max,".Roman",[]),(0,"a",[]),(.max - 2,"update",[]),(0,"a",[])]
        case "update-temporary": return hello + [(.max - 2,"update",[]),(40,"k",[]),(0,"a",[]),(36,"\r",[])]
        case "escape-temporary": return hello + [(53,"",[]),(40,"k",[]),(0,"a",[]),(36,"\r",[])]
        case "delete-temporary": return [(4,"H",.shift),(51,"",[]),(40,"k",[]),(0,"a",[]),(36,"\r",[])]
        case "tab-temporary": return hello + [(48,"\t",[]),(40,"k",[]),(0,"a",[]),(36,"\r",[])]
        case "repeat-temporary":
            return Array(repeating: hello + [(36,"\r",[])], count: 12).flatMap { $0 } + [(40,"k",[]),(0,"a",[]),(36,"\r",[])]
        case "hardware": return [(40,"k",[]),(0,"a",[]),(102,"",[]),(0,"a",[]),(104,"",[]),(40,"k",[]),(0,"a",[]),(98,"",[]),(36,"\r",[])]
        case "external": return [(40,"k",[]),(0,"a",[]),(.max,".Roman",[]),(0,"a",[]),(.max,".Japanese",[]),(40,"k",[]),(0,"a",[]),(36,"\r",[])]
        case "external-temporary": return hello + [(.max,".Japanese",[]),(.max,".Roman",[]),(0,"a",[]),(36,"\r",[])]
        case "same-source-temporary": return hello + [(.max,".Roman",[]),(36,"\r",[]),(40,"k",[]),(0,"a",[]),(36,"\r",[])]
        case "focus": return hello + [(.max - 1,"focus",[]),(40,"k",[]),(0,"a",[]),(36,"\r",[])]
        default: return hello + [(36,"\r",[]),(40,"k",[]),(0,"a",[]),(36,"\r",[])]
        }
    }
    private func property(_ source: TISInputSource, _ key: CFString) -> String {
        guard let p = TISGetInputSourceProperty(source, key) else { return "none" }
        return String(describing: Unmanaged<AnyObject>.fromOpaque(p).takeUnretainedValue())
    }
    func applicationDidFinishLaunching(_ notification: Notification) {
        guard CGPreflightPostEventAccess() else {
            fputs("Dedicated test host does not have OS event-posting access.\n", stderr); exit(2)
        }
        original = TISCopyCurrentKeyboardInputSource().takeRetainedValue()
        window = NSWindow(contentRect: NSRect(x: 100, y: 120, width: 560, height: 180),
                          styleMask: [.titled, .closable], backing: .buffered, defer: false)
        window.title = "OreoreIME 入力モード回帰テスト専用"
        window.isReleasedWhenClosed = false; window.delegate = self
        field = ProbeTextView(frame: NSRect(x: 16, y: 16, width: 528, height: 148))
        field.isRichText = false; field.font = .systemFont(ofSize: 24)
        window.contentView?.addSubview(field)
        window.makeKeyAndOrderFront(nil); window.makeFirstResponder(field)
        NSApp.activate(ignoringOtherApps: true)
        later(0.3) { self.selectSource(until: Date().addingTimeInterval(2)) }
        let manual = testCase.hasPrefix("wake-") || testCase.hasPrefix("app-switch-")
        later(testCase.hasPrefix("wake-") ? 600 : manual ? 150 : testCase.hasPrefix("update-") ? 60 : 18) { self.finish(false, "timeout") }
    }
    private func later(_ delay: TimeInterval, _ action: @escaping @MainActor () -> Void) {
        DispatchQueue.main.asyncAfter(deadline: .now() + delay) { if !self.done { action() } }
    }
    private var focused: Bool {
        let responderMatches = inSecureField ? secureField?.currentEditor() === window.firstResponder : window.firstResponder === field
        return NSApp.isActive && window.isKeyWindow && responderMatches &&
        NSWorkspace.shared.frontmostApplication?.processIdentifier == ProcessInfo.processInfo.processIdentifier
    }
    private func record(_ name: String) {
        let current = TISCopyCurrentKeyboardInputSource().takeRetainedValue()
        let text = field.string
        let allowed = ["", "a", "aa", "H", "He", "Hel", "Hell", "Hello", "Helloか", "Hellok", "Helloa", "Helloa\n", "Hello\t", "Hello\tk", "Hello\tか", "か", "かか", "かk", "かa", "かak", "かaか", "かaカ", "k"].contains(text)
        records.append(["phase": name, "active": NSApp.isActive, "keyWindow": window.isKeyWindow,
                        "frontBundle": NSWorkspace.shared.frontmostApplication?.bundleIdentifier ?? "none",
                        "firstResponder": window.firstResponder === field,
                        "text": allowed ? text : "[unexpected fixture text]", "marked": field.hasMarkedText(),
                        "source": property(current, kTISPropertyInputSourceID),
                        "mode": property(current, kTISPropertyInputModeID),
                        "icon": property(current, kTISPropertyIconImageURL),
                        "helloInsertions": field.helloInsertions,
                        "secureField": inSecureField, "secureLength": secureField?.stringValue.utf16.count ?? 0,
                        "secureMarked": (secureField?.currentEditor() as? NSTextView)?.hasMarkedText() ?? false,
                        "secureInputEnabled": IsSecureEventInputEnabled(),
                        "context": field.inputContext?.selectedKeyboardInputSource ?? "none"])
    }
    private func selectSource(until deadline: Date) {
        guard focused else {
            if Date() < deadline { later(0.1) { self.selectSource(until: deadline) } }
            else { record("unfocused"); finish(false, "test-host-not-foreground") }
            return
        }
        guard field.string.isEmpty, !field.hasMarkedText() else { record("fixture-not-empty"); finish(false, "fixture-not-empty"); return }
        let all = TISCreateInputSourceList(nil, true)?.takeRetainedValue() as? [TISInputSource] ?? []
        guard let source = all.first(where: { property($0, kTISPropertyBundleID) == own && property($0, kTISPropertyInputSourceID) == own + ".Japanese" }) else {
            finish(false, "own-source-not-registered"); return
        }
        record("before-select")
        let status = TISSelectInputSource(source)
        lastManagedSource = own + ".Japanese"
        records.append(["phase": "select-request", "status": status])
        later(0.2) { self.record("selected-200ms") }
        later(0.5) { self.record("selected-500ms") }
        later(1) {
            self.record("selected-1s")
            let current = TISCopyCurrentKeyboardInputSource().takeRetainedValue()
            guard self.focused else { self.finish(false, "test-focus-changed"); return }
            guard self.property(current, kTISPropertyBundleID) == self.own else {
                self.finish(false, "own-source-not-active"); return
            }
            self.step()
        }
    }
    private func step() {
        guard focused else { record("focus-lost"); finish(false, "test-focus-changed"); return }
        guard phase < events.count else { finish(true, "input-and-modes"); return }
        let (code, command, flags) = events[phase]
        if code == .max - 5 {
            sourceBeforeSecure = field.inputContext?.selectedKeyboardInputSource
            let secure = NSSecureTextField(frame: NSRect(x: 16, y: 16, width: 528, height: 40))
            secure.font = .systemFont(ofSize: 24); secure.stringValue = ""
            secureField = secure; field.isHidden = true
            window.contentView?.addSubview(secure); inSecureField = true
            window.makeFirstResponder(secure)
        } else if code == .max - 6 {
            inSecureField = false; field.isHidden = false
            window.makeFirstResponder(field); secureField?.isHidden = true
        } else if code == .max - 8 {
            guard selectOwnContext(sourceBeforeSecure) else { finish(false, "fixture-own-reselection-failed"); return }
        } else if code == .max - 3 {
            waitForEnvironmentTransition(); return
        } else if code == .max - 4 && !field.hasMarkedText() {
            // AppKit may already have committed on deactivation. Sending Return
            // in that state would insert an unrelated newline into the fixture.
        } else if code == .max - 2 {
            beginInstallation(); return
        } else if code == .max {
            let all = TISCreateInputSourceList(nil, true)?.takeRetainedValue() as? [TISInputSource] ?? []
            guard let target = all.first(where: { property($0, kTISPropertyInputSourceID) == own + command }),
                  TISSelectInputSource(target) == noErr else { finish(false, "external-selection-failed"); return }
        } else if code == .max - 1 {
            let inheritedSource = field.inputContext?.selectedKeyboardInputSource
            previousField = field
            field = ProbeTextView(frame: NSRect(x: 16, y: 16, width: 528, height: 148))
            field.font = .systemFont(ofSize: 24); field.isRichText = false
            window.contentView?.addSubview(field)
            // This case tests two contexts using this IME, including inherited
            // temporary Roman display. Do not let the test host's unrelated
            // system-default IME replace the engine under test in the new view.
            window.makeFirstResponder(field)
            let index = phase; phase += 1
            // Let AppKit activate the new text context before configuring its
            // IME. Selecting during makeFirstResponder races the OS default.
            later(0.2) {
                guard self.focused, self.selectOwnContext(inheritedSource) else { self.finish(false, "fixture-inherited-source-failed"); return }
                self.later(0.2) {
                    self.record("after-key-\(index)")
                    guard self.focused else { self.finish(false, "test-focus-changed"); return }
                    self.lastManagedSource = self.property(TISCopyCurrentKeyboardInputSource().takeRetainedValue(), kTISPropertyInputSourceID)
                    self.step()
                }
            }
            return
        } else {
        let keyCode: UInt16 = code == .max - 4 ? 36 : code
        guard let down = CGEvent(keyboardEventSource: nil, virtualKey: keyCode, keyDown: true),
              let up = CGEvent(keyboardEventSource: nil, virtualKey: keyCode, keyDown: false) else {
            finish(false, "event-unavailable"); return
        }
        let modifiers: CGEventFlags = flags.contains(.shift) ? .maskShift : []
        down.flags = modifiers; up.flags = modifiers
        let pid = ProcessInfo.processInfo.processIdentifier
        down.postToPid(pid); up.postToPid(pid)
        records.append(["phase": "dispatch-\(phase)", "targetPID": pid])
        }
        let index = phase; phase += 1
        let delay = testCase == "rapid-temporary" ? (index == events.count - 1 ? 0.6 : 0.01) : 0.12
        later(delay) {
            self.record("after-key-\(index)")
            guard self.focused else { self.finish(false, "test-focus-changed"); return }
            guard self.verify(index) else { self.finish(false, "state-mismatch-at-step-\(index)"); return }
            self.lastManagedSource = self.property(TISCopyCurrentKeyboardInputSource().takeRetainedValue(), kTISPropertyInputSourceID)
            self.step()
        }
    }
    private func selectOwnContext(_ identifier: String?) -> Bool {
        guard focused, let identifier, [own + ".Japanese", own + ".Roman"].contains(identifier) else { return false }
        // Only take back a source that the system moved away from this IME.
        // Selecting one of its own sources again is what a person does when
        // they choose a mode, and the IME must respect that choice.
        let current = TISCopyCurrentKeyboardInputSource().takeRetainedValue()
        if property(current, kTISPropertyBundleID) == own {
            records.append(["phase": "fixture-source-kept", "target": identifier])
            return true
        }
        let sources = TISCreateInputSourceList(nil, true)?.takeRetainedValue() as? [TISInputSource] ?? []
        guard let source = sources.first(where: { property($0, kTISPropertyInputSourceID) == identifier }) else { return false }
        records.append(["phase": "fixture-source-selection", "target": identifier])
        return TISSelectInputSource(source) == noErr
    }
    private func waitForEnvironmentTransition() {
        let wake = testCase.hasPrefix("wake-")
        sourceBeforeTransition = field.inputContext?.selectedKeyboardInputSource
        let label = testCase.hasSuffix("temporary") ? "一時英字" : testCase.hasSuffix("direct") ? "英字" : "ひらがな"
        window.title = wake ? "スリープ復帰検証（\(label)）：手動でスリープし、復帰後にこのウインドウへ戻る" : "別の検証専用アプリへ往復中（キー送信なし）"
        print(wake ? "Waiting for a real didWake notification; this probe never puts the Mac to sleep." :
                     "Waiting for an application round trip; no events are sent outside this probe.")
        if wake {
            record("awaiting-real-wake")
            let readiness = ["case": testCase, "state": "awaiting_real_sleep_wake"]
            if let data = try? JSONSerialization.data(withJSONObject: readiness, options: [.prettyPrinted, .sortedKeys]) {
                try? data.write(to: output.deletingPathExtension().appendingPathExtension("ready.json"), options: .atomic)
            }
        }
        let center = NSWorkspace.shared.notificationCenter
        let name = wake ? NSWorkspace.didWakeNotification : NSWorkspace.didActivateApplicationNotification
        environmentObserver = center.addObserver(forName: name, object: nil, queue: .main) { [weak self] notification in
            let activatedPID = (notification.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication)?.processIdentifier
            MainActor.assumeIsolated {
                guard let self, !self.done, !self.transitionTriggered else { return }
                if !wake {
                    guard let activatedPID else { return }
                    if activatedPID != ProcessInfo.processInfo.processIdentifier {
                        self.leftTestHost = true; return
                    }
                    guard self.leftTestHost else { return }
                }
                self.transitionTriggered = true
                self.waitForReturnToTestHost(deadline: Date().addingTimeInterval(wake ? 120 : 30))
            }
        }
        if !wake { launchPeer() }
    }
    private func launchPeer() {
        guard focused else { finish(false, "test-focus-changed"); return }
        let process = Process()
        process.executableURL = Bundle.main.bundleURL.deletingLastPathComponent()
            .appendingPathComponent("InputMethodPeer.app/Contents/MacOS/InputMethodPeer")
        process.arguments = [String(ProcessInfo.processInfo.processIdentifier), field.inputContext?.selectedKeyboardInputSource ?? own + ".Japanese"]
        process.standardOutput = FileHandle.nullDevice; process.standardError = FileHandle.nullDevice
        process.terminationHandler = { [weak self] process in
            let status = process.terminationStatus
            if status != 0 {
                Task { @MainActor [weak self] in self?.finish(false, "test-peer-interrupted") }
            }
        }
        do {
            try process.run(); peer = process
        } catch { finish(false, "test-peer-unavailable") }
    }
    private func waitForReturnToTestHost(deadline: Date) {
        guard focused else {
            guard Date() < deadline else { finish(false, "test-host-not-resumed"); return }
            later(0.2) { self.waitForReturnToTestHost(deadline: deadline) }; return
        }
        if let peer, peer.isRunning {
            guard Date() < deadline else { finish(false, "test-peer-timeout"); return }
            later(0.1) { self.waitForReturnToTestHost(deadline: deadline) }; return
        }
        if let observer = environmentObserver { NSWorkspace.shared.notificationCenter.removeObserver(observer) }
        environmentObserver = nil
        record("after-environment-transition")
        let expected = testCase.hasSuffix("temporary") ? "Hello" : testCase.hasSuffix("direct") ? "a" : "か"
        guard field.string == expected, field.helloInsertions <= (expected == "Hello" ? 1 : 0) else {
            finish(false, "environment-resumption-mismatch"); return
        }
        // Cocoa may restore the system-default engine on application changes.
        // Re-establish the saved source as a fixture precondition, only when
        // another engine took over; otherwise the engine keeps its own mode.
        guard selectOwnContext(sourceBeforeTransition) else { finish(false, "fixture-return-source-failed"); return }
        later(0.2) {
            guard self.focused else { self.finish(false, "test-focus-changed"); return }
            self.record("own-context-reactivated")
            self.lastManagedSource = self.property(TISCopyCurrentKeyboardInputSource().takeRetainedValue(), kTISPropertyInputSourceID)
            self.phase += 1; self.step()
        }
    }
    private func installedIdentity() -> NSNumber? {
        let app = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Input Methods/OreoreIME.app")
        return (try? FileManager.default.attributesOfItem(atPath: app.path)[.systemFileNumber]) as? NSNumber
    }
    private func installStages() -> Set<String> {
        let directory = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Input Methods")
        return Set(((try? FileManager.default.contentsOfDirectory(atPath: directory.path)) ?? [])
            .filter { $0.hasPrefix(".oreoreime-install.") })
    }
    private func beginInstallation() {
        guard focused else { finish(false, "test-focus-changed"); return }
        if installAttempts == 0 {
            installedIdentityBefore = installedIdentity(); originalInstallStages = installStages()
            guard !originalInstallStages.contains(".oreoreime-install.lock") else { finish(false, "preexisting-install-lock"); return }
        }
        installAttempts += 1
        installStartedAt = ProcessInfo.processInfo.systemUptime
        restoredInstallFocus = false
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/bin/zsh")
        process.arguments = ["Scripts/install.sh", "--use-built-bundle"]
        let log = output.deletingPathExtension().appendingPathExtension("install-\(installAttempts).log")
        installerLog = log
        FileManager.default.createFile(atPath: log.path, contents: nil)
        do {
            let file = try FileHandle(forWritingTo: log)
            process.standardOutput = file; process.standardError = file
            try process.run(); installer = process
            waitForInstaller(process, deadline: Date().addingTimeInterval(45))
        } catch { finish(false, "installer-unavailable") }
    }
    private var updatePrefix: String { testCase == "update-direct" ? "a" : testCase == "update-temporary" ? "Hello" : "か" }
    private var deferredMarkedInput: Bool { testCase != "update-direct" && installAttempts == 1 }
    private func retryDeferredInstallation(_ process: Process) -> Bool {
        let expectedDeferrals = testCase == "update-direct" ? 1 : 2
        guard installAttempts <= expectedDeferrals, focused,
              process.terminationReason == .exit, process.terminationStatus == 1,
              let log = installerLog, let contents = try? String(contentsOf: log, encoding: .utf8),
              contents.contains("IME_INSTALL_DEFERRED"),
              let identity = installedIdentityBefore, installedIdentity() == identity,
              installStages() == originalInstallStages,
              field.string == updatePrefix, field.hasMarkedText() == deferredMarkedInput,
              field.helloInsertions == (testCase == "update-temporary" && !deferredMarkedInput ? 1 : 0) else { return false }
        let expectedMode = testCase == "update-direct" || (testCase == "update-temporary" && deferredMarkedInput) ? ".Roman" : ".Japanese"
        guard property(TISCopyCurrentKeyboardInputSource().takeRetainedValue(), kTISPropertyInputSourceID) == own + expectedMode else { return false }
        record("update-deferred-\(installAttempts)")
        records.append(["phase": "assert-deferred-bundle-unchanged", "oldBundleUnchanged": true, "lockAndStagingCleaned": true])
        if deferredMarkedInput {
            guard let down = CGEvent(keyboardEventSource: nil, virtualKey: 36, keyDown: true),
                  let up = CGEvent(keyboardEventSource: nil, virtualKey: 36, keyDown: false), focused else { return false }
            let pid = ProcessInfo.processInfo.processIdentifier
            down.postToPid(pid); up.postToPid(pid)
            records.append(["phase": "deferred-input-commit", "targetPID": pid])
            later(0.2) {
                guard self.focused, self.field.string == self.updatePrefix, !self.field.hasMarkedText(),
                      self.field.helloInsertions == (self.testCase == "update-temporary" ? 1 : 0),
                      self.property(TISCopyCurrentKeyboardInputSource().takeRetainedValue(), kTISPropertyInputSourceID) == self.own + ".Japanese" else {
                    self.finish(false, "deferred-input-commit-mismatch"); return
                }
                // A committed, idle own-IME context must also defer replacement.
                self.beginInstallation()
            }
        } else {
            guard let original, property(original, kTISPropertyInputSourceID).hasPrefix("com.apple."),
                  focused, TISSelectInputSource(original) == noErr else { return false }
            installSystemSource = property(original, kTISPropertyInputSourceID)
            records.append(["phase": "explicit-system-selection-before-install", "source": installSystemSource!])
            later(0.3) {
                guard self.focused, self.field.string == self.updatePrefix, !self.field.hasMarkedText(),
                      self.property(TISCopyCurrentKeyboardInputSource().takeRetainedValue(), kTISPropertyInputSourceID) == self.installSystemSource else {
                    self.finish(false, "system-selection-before-install-mismatch"); return
                }
                self.beginInstallation()
            }
        }
        return true
    }
    private func waitForInstaller(_ process: Process, deadline: Date) {
        if process.isRunning {
            guard Date() < deadline else { finish(false, "installer-timeout"); return }
            later(0.2) { self.waitForInstaller(process, deadline: deadline) }; return
        }
        if !focused {
            let elapsed = ProcessInfo.processInfo.systemUptime - installStartedAt
            let inputTypes: [CGEventType] = [.keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown, .scrollWheel]
            let userInteracted = inputTypes.contains {
                CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: $0) + 0.1 < elapsed
            }
            guard !userInteracted else { finish(false, "test-focus-changed-during-install"); return }
            guard Date() < deadline else { finish(false, "test-focus-not-restored-after-install"); return }
            if !restoredInstallFocus {
                restoredInstallFocus = true
                records.append(["phase": "restore-fixture-focus-after-install", "noUserInputDuringInstall": true])
                window.makeKeyAndOrderFront(nil); NSApp.activate(ignoringOtherApps: true)
            }
            later(0.1) { self.waitForInstaller(process, deadline: deadline) }; return
        }
        guard process.terminationStatus == 0 else {
            if retryDeferredInstallation(process) { return }
            finish(false, "installer-failed"); return
        }
        later(2) {
            guard self.focused else { self.finish(false, "test-focus-changed"); return }
            self.record("after-update-before-reselection")
            let expectedAttempts = self.testCase == "update-direct" ? 2 : 3
            guard self.installAttempts == expectedAttempts, self.installedIdentity() != self.installedIdentityBefore,
                  self.field.string == self.updatePrefix, !self.field.hasMarkedText(),
                  self.field.helloInsertions == (self.testCase == "update-temporary" ? 1 : 0),
                  self.property(TISCopyCurrentKeyboardInputSource().takeRetainedValue(), kTISPropertyInputSourceID) == self.installSystemSource else {
                self.finish(false, "update-system-source-or-content-changed"); return
            }
            // Public background selection does not restore another app's text
            // context on this OS. Assert that installation keeps the user's
            // system source, then explicitly model their own-IME reselection.
            let target = self.own + (self.testCase == "update-direct" ? ".Roman" : ".Japanese")
            guard self.selectOwnContext(target) else { self.finish(false, "post-update-explicit-selection-failed"); return }
            self.later(0.3) {
                self.record("after-update-explicit-own-selection")
                guard self.focused, self.verify(self.phase) else { self.finish(false, "post-update-input-mismatch"); return }
                self.lastManagedSource = target
                self.phase += 1; self.step()
            }
        }
    }
    private func verify(_ index: Int) -> Bool {
        let s = TISCopyCurrentKeyboardInputSource().takeRetainedValue()
        func matches(_ text: String, _ marked: Bool, _ roman: Bool) -> Bool {
            field.string == text && field.hasMarkedText() == marked &&
            property(s, kTISPropertyInputSourceID) == own + (roman ? ".Roman" : ".Japanese")
        }
        func matchesSystemEnglish(_ text: String) -> Bool {
            guard let p = TISGetInputSourceProperty(s, kTISPropertyInputSourceIsASCIICapable) else { return false }
            return field.string == text && !field.hasMarkedText() &&
                CFBooleanGetValue(Unmanaged<CFBoolean>.fromOpaque(p).takeUnretainedValue())
        }
        switch testCase {
        case "secure-field":
            switch index {
            case 4: return matches("Hello",true,true)
            case 5, 6, 7:
                guard let secure = secureField, let editor = secure.currentEditor() as? NSTextView else { return false }
                let expected = index == 5 ? "" : index == 6 ? "k" : "ka"
                return secure.stringValue == expected && !editor.hasMarkedText() && IsSecureEventInputEnabled() &&
                    field.string == "Hello" && !field.hasMarkedText() && field.helloInsertions == 1
            case 8: return field.string == "Hello" && !field.hasMarkedText() && !IsSecureEventInputEnabled() && field.helloInsertions == 1
            case 9: return matches("Hello",false,false)
            case 11: return matches("Helloか",true,false)
            case 12: return matches("Helloか",false,false) && secureField?.stringValue == "ka" && field.helloInsertions == 1
            default: return true
            }
        case "update-hiragana":
            switch index {
            case 1: return matches("か",true,false)
            case 2: return matches("か",false,false)
            case 4: return matches("かか",true,false)
            case 5: return matches("かか",false,false)
            default: return true
            }
        case "update-direct", "wake-direct", "app-switch-direct":
            switch index {
            case 1, 2: return matches("a",false,true)
            case 3: return matches("aa",false,true)
            default: return true
            }
        case "wake-hiragana", "app-switch-hiragana":
            switch index {
            case 1: return matches("か",true,false)
            case 3: return matches("か",false,false)
            case 5: return matches("かか",true,false)
            case 6: return matches("かか",false,false)
            default: return true
            }
        case "wake-temporary", "app-switch-temporary":
            switch index {
            case 4: return matches("Hello",true,true)
            case 6: return matches("Hello",false,false) && field.helloInsertions == 1
            case 8: return matches("Helloか",true,false)
            case 9: return matches("Helloか",false,false) && field.helloInsertions == 1
            case 14: return matches("HelloかHello",true,true) && field.helloInsertions == 1
            case 15: return matches("HelloかHello",false,false) && field.helloInsertions == 2
            default: return true
            }
        case "rapid-temporary":
            return index != events.count - 1 || (matches("Helloか",false,false) && field.helloInsertions == 1)
        case "repeat-temporary":
            if index < 72 {
                let word = index / 6, position = index % 6
                let text = String(repeating: "Hello", count: word + 1)
                if position == 4 { return matches(text,true,true) && field.helloInsertions == word }
                if position == 5 { return matches(text,false,false) && field.helloInsertions == word + 1 }
                return true
            }
            let prefix = String(repeating: "Hello", count: 12)
            if index == 73 { return matches(prefix + "か",true,false) }
            if index == 74 { return matches(prefix + "か",false,false) && field.helloInsertions == 12 }
            return true
        case "escape-temporary":
            switch index {
            case 4: return matches("Hello",true,true)
            case 5: return matches("",false,false) && field.helloInsertions == 0
            case 7: return matches("か",true,false)
            case 8: return matches("か",false,false) && field.helloInsertions == 0
            default: return true
            }
        case "delete-temporary":
            switch index {
            case 1: return matches("",false,false)
            case 3: return matches("か",true,false)
            case 4: return matches("か",false,false) && field.helloInsertions == 0
            default: return true
            }
        case "tab-temporary":
            switch index {
            case 4: return matches("Hello",true,true)
            case 5: return matches("Hello\t",false,false) && field.helloInsertions == 1
            case 7: return matches("Hello\tか",true,false)
            case 8: return matches("Hello\tか",false,false) && field.helloInsertions == 1
            default: return true
            }
        case "update-temporary":
            switch index {
            case 4: return matches("Hello",true,true)
            case 5: return matches("Hello",false,false) && field.helloInsertions == 1
            case 7: return matches("Helloか",true,false)
            case 8: return matches("Helloか",false,false)
            default: return true
            }
        case "hardware":
            switch index {
            case 1: return matches("か",true,false)
            case 2: return matchesSystemEnglish("か")
            case 3: return matchesSystemEnglish("かa")
            case 6: return matches("かaか",true,false)
            case 7: return matches("かaカ",true,false)
            case 8: return matches("かaカ",false,false)
            default: return true
            }
        case "external":
            switch index {
            case 1: return matches("か",true,false)
            case 2: return matches("か",false,true)
            case 3: return matches("かa",false,true)
            case 6: return matches("かaか",true,false)
            case 7: return matches("かaか",false,false)
            default: return true
            }
        case "external-temporary":
            switch index {
            case 4: return matches("Hello",true,true)
            case 5: return matches("Hello",false,false) && field.helloInsertions == 1
            case 6: return matches("Hello",false,true) && field.helloInsertions == 1
            case 7: return matches("Helloa",false,true)
            case 8: return matches("Helloa\n",false,true)
            default: return true
            }
        case "same-source-temporary":
            switch index {
            case 4, 5: return matches("Hello",true,true) && field.helloInsertions == 0
            case 6: return matches("Hello",false,false) && field.helloInsertions == 1
            case 8: return matches("Helloか",true,false)
            case 9: return matches("Helloか",false,false) && field.helloInsertions == 1
            default: return true
            }
        case "focus":
            switch index {
            case 4: return matches("Hello",true,true)
            case 7: return matches("か",true,false) && previousField?.string == "Hello" && previousField?.hasMarkedText() == false
            case 8: return matches("か",false,false) && previousField?.helloInsertions == 1
            default: return true
            }
        default:
            switch index {
            case 4: return matches("Hello",true,true)
            case 5: return matches("Hello",false,false) && field.helloInsertions == 1
            case 7: return matches("Helloか",true,false)
            case 8: return matches("Helloか",false,false)
            default: return true
            }
        }
    }
    private func finish(_ success: Bool, _ reason: String) {
        // A running installer owns its transaction and rollback. Never orphan
        // it by exiting the probe when focus changes or a test deadline fires.
        if let installer, installer.isRunning {
            later(0.2) { self.finish(success, reason) }; return
        }
        guard !done else { return }; done = true; passed = success
        try? FileManager.default.removeItem(at: output.deletingPathExtension().appendingPathExtension("ready.json"))
        if let observer = environmentObserver { NSWorkspace.shared.notificationCenter.removeObserver(observer) }
        if inSecureField { window.makeFirstResponder(nil); inSecureField = false }
        secureField?.stringValue = ""
        let selected = property(TISCopyCurrentKeyboardInputSource().takeRetainedValue(), kTISPropertyInputSourceID)
        if selected == lastManagedSource, let original { _ = TISSelectInputSource(original) }
        let installedInfo = FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Input Methods/OreoreIME.app/Contents/Info.plist")
        let metadata = (try? Data(contentsOf: installedInfo)).flatMap {
            try? PropertyListSerialization.propertyList(from: $0, format: nil) as? [String: Any]
        }
        let report: [String: Any] = ["passed": success, "reason": reason, "observations": records,
            "installedBuild": metadata?["CFBundleVersion"] as? String ?? "unknown",
            "osVersion": ProcessInfo.processInfo.operatingSystemVersionString,
            "scope": testCase.hasPrefix("update-") ? "Defer while own IME is active; install with system source; explicitly reselect own IME" : "Own engine selected explicitly in each tested text context"]
        if let data = try? JSONSerialization.data(withJSONObject: report, options: [.prettyPrinted, .sortedKeys]) {
            try? data.write(to: output, options: .atomic)
        }
        print("Mode integration [\(testCase)]: \(success ? "PASS" : "FAIL") \(reason)")
        window.orderOut(nil)
        exit(success ? 0 : 1)
    }
    func windowWillClose(_ notification: Notification) { finish(false, "test-window-closed") }
    var exitCode: Int32 { passed ? 0 : 1 }
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let probe = ModeProbe(); app.delegate = probe
app.run()
exit(probe.exitCode)
