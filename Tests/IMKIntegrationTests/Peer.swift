import AppKit
import Carbon

/// A second disposable app provides real IMK application deactivation without
/// injecting any input. Return only while this peer still owns foreground.
@MainActor final class Peer: NSObject, NSApplicationDelegate {
    private var window: NSWindow!
    func applicationDidFinishLaunching(_ notification: Notification) {
        guard CommandLine.arguments.count == 3, let pid = Int32(CommandLine.arguments[1]),
              ["io.github.myzkey.inputmethod.oreoreime.Japanese", "io.github.myzkey.inputmethod.oreoreime.Roman"].contains(CommandLine.arguments[2]),
              let target = NSRunningApplication(processIdentifier: pid),
              target.bundleIdentifier == "io.github.myzkey.oreoreime.ModeProbe",
              let front = NSWorkspace.shared.frontmostApplication,
              [pid, ProcessInfo.processInfo.processIdentifier].contains(front.processIdentifier) else { exit(2) }
        window = NSWindow(contentRect: NSRect(x: 120, y: 160, width: 440, height: 120),
                          styleMask: [.titled], backing: .buffered, defer: false)
        window.title = "OreoreIME アプリ移動検証専用（キー送信なし）"
        let field = NSTextView(frame: NSRect(x: 12, y: 12, width: 416, height: 96))
        field.isRichText = false
        window.contentView?.addSubview(field)
        window.makeKeyAndOrderFront(nil); window.makeFirstResponder(field)
        NSApp.activate(ignoringOtherApps: true)
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) {
            guard NSApp.isActive, self.window.isKeyWindow,
                  NSWorkspace.shared.frontmostApplication?.processIdentifier == ProcessInfo.processInfo.processIdentifier else { exit(2) }
            let sources = TISCreateInputSourceList(nil, true)?.takeRetainedValue() as? [TISInputSource] ?? []
            guard let source = sources.first(where: {
                guard let pointer = TISGetInputSourceProperty($0, kTISPropertyInputSourceID) else { return false }
                return Unmanaged<CFString>.fromOpaque(pointer).takeUnretainedValue() as String == CommandLine.arguments[2]
            }), TISSelectInputSource(source) == noErr else { exit(3) }
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.7) {
            guard NSApp.isActive, self.window.isKeyWindow,
                  NSWorkspace.shared.frontmostApplication?.processIdentifier == ProcessInfo.processInfo.processIdentifier,
                  !target.isTerminated else { exit(2) }
            _ = target.activate(options: [])
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { exit(0) }
        }
    }
}

@main struct PeerMain {
    @MainActor static func main() {
        let app = NSApplication.shared
        app.setActivationPolicy(.regular)
        let delegate = Peer(); app.delegate = delegate
        app.run()
    }
}
