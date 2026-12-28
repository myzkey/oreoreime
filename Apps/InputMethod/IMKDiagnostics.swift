import Foundation
import OSLog

/// Opt-in connection diagnostics. Never accepts text, key codes, candidates,
/// document names, or arbitrary client values. Disabled in normal use.
enum IMKDiagnostics {
    private static let enabled = UserDefaults.standard.bool(forKey: "IMKDiagnosticsEnabled")
    private static let logger = Logger(subsystem: "io.github.myzkey.inputmethod.oreoreime", category: "IMKBoundary")

    static func trace(_ phase: StaticString, session: String = "server") {
        guard enabled else { return }
        logger.notice("phase=\(String(describing: phase), privacy: .public) session=\(session, privacy: .public) main=\(Thread.isMainThread, privacy: .public)")
    }

    static func startup() {
        guard enabled else { return }
        let build = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "missing"
        let connection = Bundle.main.object(forInfoDictionaryKey: "InputMethodConnectionName") as? String ?? "missing"
        logger.notice("build=\(build, privacy: .public) connection=\(connection, privacy: .public) pid=\(ProcessInfo.processInfo.processIdentifier, privacy: .public)")
    }
}
