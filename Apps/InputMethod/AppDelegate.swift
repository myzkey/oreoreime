import AppKit
import InputMethodKit

@MainActor final class AppDelegate: NSObject, NSApplicationDelegate {
    // Hold the one server initialized before the application event loop starts.
    private let server: IMKServer
    init(server: IMKServer) { self.server = server; super.init() }
    func applicationDidFinishLaunching(_ notification: Notification) {
        IMKDiagnostics.trace("application.launched")
        _ = Runtime.shared
        Runtime.shared.installApplicationMenu()
        Runtime.shared.updates.start()
        UpdateInputSource.restoreIfNeeded()
        if CommandLine.arguments.contains("--settings") { Runtime.shared.showSettings() }
        if let i=CommandLine.arguments.firstIndex(of:"--request-position-access"),CommandLine.arguments.indices.contains(i+1) {
            AccessibleCaret.requestPermission(for:CommandLine.arguments[i+1])
        }
    }
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        Runtime.shared.terminationReply()
    }
}
