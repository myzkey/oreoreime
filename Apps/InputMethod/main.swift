import AppKit
import InputMethodKit
import Infrastructure
import ProcessEngine
import Updating
import Darwin

if CommandLine.arguments.contains("--check-updater-framework") {
    let valid = UpdateFrameworkCheck.isBundled(in: .main)
    print("Bundled updater framework: \(valid ? "passed" : "failed")")
    exit(valid ? 0 : 1)
} else if CommandLine.arguments.contains("--check-controller") {
    let valid = validateControllerRegistration()
    print("IMK controller registration: \(valid ? "passed" : "failed")")
    exit(valid ? 0 : 1)
} else if CommandLine.arguments.contains("--check-engine-scope") {
    // Which engines this build may start (docs/security.md#変換エンジンの実行).
    print("Engine scope: \(EngineLaunchScope.current == .release ? "release" : "development")")
    exit(0)
} else if CommandLine.arguments.contains("--engine-worker") {
    try EngineAdapter.runWorker(notice: IMKDiagnostics.engineLaunch)
} else if CommandLine.arguments.contains("--diagnose-startup") {
    // A second server using the production connection can disrupt live clients.
    print("Use --check-controller for static validation and IMKBoundary logs for live startup diagnostics.")
    exit(2)
} else {
    // The romaji helper in debug builds may print input. IME builds never retain
    // upstream stdout/stderr. Opt-in connection diagnostics never record input.
    let null = Darwin.open("/dev/null", O_WRONLY)
    if null >= 0 {
        dup2(null, STDOUT_FILENO); dup2(null, STDERR_FILENO)
        Darwin.close(null)
    }
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    guard validateControllerRegistration(),
          let bundleID = Bundle.main.bundleIdentifier,
          let connectionName = Bundle.main.object(forInfoDictionaryKey: "InputMethodConnectionName") as? String,
          connectionName == bundleID + "_Connection" else { exit(1) }
    IMKDiagnostics.startup()
    IMKDiagnostics.trace("server.begin")
    guard let server = IMKServer(name: connectionName, bundleIdentifier: bundleID) else { exit(1) }
    IMKDiagnostics.trace("server.end")
    let delegate = AppDelegate(server: server)
    app.delegate = delegate
    withExtendedLifetime(delegate) { app.run() }
}
