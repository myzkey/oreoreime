import Foundation
import OSLog
import Carbon
import Session
import Application
import Domain

/// The input modes declared in Info.plist, as IMK names them.
enum IMKModeID {
    static let hiragana = "com.apple.inputmethod.Japanese"
    static let roman = "com.apple.inputmethod.Roman"
}

/// Opt-in connection diagnostics. Never accepts text, key codes, candidates,
/// document names, or arbitrary client values. Disabled in normal use.
enum IMKDiagnostics {
    private static let enabled = Preferences.imkDiagnostics.value(in: .standard)
    private static let logger = Logger(subsystem: "io.github.myzkey.inputmethod.oreoreime", category: "IMKBoundary")
    private final class Sequence: @unchecked Sendable {
        let lock = NSLock()
        private var value: UInt64 = 0
        func next() -> UInt64 { lock.lock(); defer { lock.unlock() }; value += 1; return value }
    }
    private static let sequence = Sequence()

    static func trace(_ phase: StaticString, session: String = "server") {
        guard enabled else { return }
        logger.notice("seq=\(sequence.next()) time=\(ProcessInfo.processInfo.systemUptime) phase=\(String(describing: phase), privacy: .public) session=\(session, privacy: .public) main=\(Thread.isMainThread, privacy: .public)")
    }

    private static func modeName(_ value: String?) -> String {
        switch value {
        case IMKModeID.hiragana: return "hiragana"
        case IMKModeID.roman: return "roman"
        case nil: return "none"
        default: return "other"
        }
    }
    @MainActor static func state(_ phase: StaticString, controller: String, epoch: UInt64,
                                input: InputSession, tracked: String?, reported: String? = nil, argument: String? = nil) {
        guard enabled else { return }
        let source = TISCopyCurrentKeyboardInputSource().takeRetainedValue()
        func string(_ key: CFString) -> String {
            guard let pointer = TISGetInputSourceProperty(source, key) else { return "none" }
            return Unmanaged<CFString>.fromOpaque(pointer).takeUnretainedValue() as String
        }
        logger.notice("seq=\(sequence.next()) time=\(ProcessInfo.processInfo.systemUptime) phase=\(String(describing: phase), privacy: .public) session=\(controller, privacy: .public) epoch=\(epoch) active=\(input.isActive) direct=\(input.isDirectInputMode) temporary=\(input.isTemporaryLatinInput) markedLength=\(input.markedText.utf16.count) desired=\(input.inputModeIndicator.rawValue, privacy: .public) requested=\(modeName(tracked), privacy: .public) reported=\(modeName(reported), privacy: .public) argument=\(modeName(argument), privacy: .public) serverSource=\(string(kTISPropertyInputSourceID), privacy: .public) serverMode=\(modeName(string(kTISPropertyInputModeID)), privacy: .public)")
    }
    static func clientAction(_ phase: StaticString, count: Int) {
        guard enabled else { return }
        logger.notice("seq=\(sequence.next()) time=\(ProcessInfo.processInfo.systemUptime) phase=\(String(describing: phase), privacy: .public) length=\(count) main=\(Thread.isMainThread)")
    }

    static func startup() {
        guard enabled else { return }
        let build = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "missing"
        let connection = Bundle.main.object(forInfoDictionaryKey: "InputMethodConnectionName") as? String ?? "missing"
        logger.notice("build=\(build, privacy: .public) connection=\(connection, privacy: .public) pid=\(ProcessInfo.processInfo.processIdentifier, privacy: .public)")
    }
    /// Always: why the engine worker did not start. A fixed sentence, never a path or input.
    static func engineLaunch(_ message: StaticString) {
        Logger(subsystem: "io.github.myzkey.inputmethod.oreoreime", category: "EngineLaunch").error("\(String(describing: message), privacy: .public)")
    }
    /// Always: a failure that the input method carries on without. Only the stage
    /// and the type of the error are written, never text, readings or candidates.
    static let failure: FailureReporter = { stage, error in
        Logger(subsystem: "io.github.myzkey.inputmethod.oreoreime", category: "Failure").error("\(FailureReport.line(stage, error), privacy: .public)")
    }
}
