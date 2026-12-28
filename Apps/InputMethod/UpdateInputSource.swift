import Foundation
import Carbon
import Updating

/// Used only on an explicitly requested restart or a prepared update's normal
/// termination. Never called by the engine worker or the static bundle checker.
@MainActor enum UpdateInputSource {
    private static let ownID = "io.github.myzkey.inputmethod.oreoreime.Japanese"
    private static let pendingKey = "OreoreIMEUpdateSourceRestore"
    static func property(_ source: TISInputSource, _ key: CFString) -> String {
        guard let pointer = TISGetInputSourceProperty(source, key) else { return "" }
        return String(describing: Unmanaged<AnyObject>.fromOpaque(pointer).takeUnretainedValue())
    }
    static func prepare(defaults: UserDefaults = .standard) throws {
        guard UpdateConfiguration.isInstalled(Bundle.main.bundleURL) else { return }
        let current = TISCopyCurrentKeyboardInputSource().takeRetainedValue()
        guard property(current, kTISPropertyInputSourceID) == ownID else { return }
        let sources = TISCreateInputSourceList(nil, false)?.takeRetainedValue() as? [TISInputSource] ?? []
        let fallbacks = sources.filter {
            property($0, kTISPropertyInputSourceID).hasPrefix("com.apple.") &&
            property($0, kTISPropertyInputSourceIsEnabled) == "1" &&
            property($0, kTISPropertyInputSourceIsSelectCapable) == "1" &&
            property($0, kTISPropertyInputSourceIsASCIICapable) == "1"
        }
        guard let fallback = fallbacks.first, TISSelectInputSource(fallback) == noErr,
              property(TISCopyCurrentKeyboardInputSource().takeRetainedValue(), kTISPropertyInputSourceID) == property(fallback, kTISPropertyInputSourceID) else {
            throw NSError(domain: "OreoreIME.Update", code: 3)
        }
        defaults.set(["source": property(fallback, kTISPropertyInputSourceID), "at": Date().timeIntervalSince1970], forKey: pendingKey)
    }
    static func restoreIfNeeded(defaults: UserDefaults = .standard) {
        guard UpdateConfiguration.isInstalled(Bundle.main.bundleURL) else { return }
        let pending = defaults.dictionary(forKey: pendingKey)
        let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? ""
        let previous = defaults.string(forKey: "OreoreIMERegisteredUpdateVersion")
        // Do not rebuild the TIS catalog during every ordinary IMK launch.
        if pending != nil || (previous != nil && previous != version) {
            guard TISRegisterInputSource(Bundle.main.bundleURL as CFURL) == noErr else { return }
        }
        defaults.set(version, forKey: "OreoreIMERegisteredUpdateVersion")
        guard let pending else { return }
        defaults.removeObject(forKey: pendingKey)
        guard let at = pending["at"] as? Double, (0...120).contains(Date().timeIntervalSince1970 - at),
              let fallback = pending["source"] as? String else { return }
        Task { @MainActor in
            for delay in [200, 500, 1000] {
                try? await Task.sleep(for: .milliseconds(delay))
                // Do not override a source the user selected during restart.
                guard property(TISCopyCurrentKeyboardInputSource().takeRetainedValue(), kTISPropertyInputSourceID) == fallback else { return }
                let sources = TISCreateInputSourceList(nil, true)?.takeRetainedValue() as? [TISInputSource] ?? []
                guard let source = sources.first(where: { property($0, kTISPropertyInputSourceID) == ownID }) else { continue }
                _ = TISEnableInputSource(source)
                if TISSelectInputSource(source) == noErr,
                   property(TISCopyCurrentKeyboardInputSource().takeRetainedValue(), kTISPropertyInputSourceID) == ownID { return }
            }
        }
    }
}
