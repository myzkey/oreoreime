import Foundation
import Carbon

let bundleID = "io.github.myzkey.inputmethod.oreoreime"
let sourceID = bundleID + ".Japanese"
let romanID = bundleID + ".Roman"
let installed = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Input Methods/OreoreIME.app")
guard let preferences = UserDefaults(suiteName: bundleID) else { fputs("Preferences unavailable\n", stderr); exit(2) }
func string(_ source: TISInputSource, _ key: CFString) -> String {
    guard let p = TISGetInputSourceProperty(source, key) else { return "" }
    return Unmanaged<CFString>.fromOpaque(p).takeUnretainedValue() as String
}
func boolean(_ source: TISInputSource, _ key: CFString) -> Bool {
    guard let p = TISGetInputSourceProperty(source, key) else { return false }
    return CFBooleanGetValue(Unmanaged<CFBoolean>.fromOpaque(p).takeUnretainedValue())
}
func allSources() -> [TISInputSource] { TISCreateInputSourceList(nil, true)?.takeRetainedValue() as? [TISInputSource] ?? [] }
func sources() -> [TISInputSource] { allSources().filter { string($0, kTISPropertyBundleID) == bundleID } }
// This is the caller process's TIS snapshot, not proof of another app's source.
func currentID() -> String { string(TISCopyCurrentKeyboardInputSource().takeRetainedValue(), kTISPropertyInputSourceID) }
func fail(_ message: String) -> Never { fputs(message + "\n", stderr); exit(2) }
func info() -> [String: Any] {
    guard let data = try? Data(contentsOf: installed.appendingPathComponent("Contents/Info.plist")),
          let value = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any],
          value["CFBundleIdentifier"] as? String == bundleID else { fail("Installed bundle identity is invalid") }
    return value
}
func expectedModes(_ info: [String: Any]) -> [(String, String)] {
    let dictionary = info["ComponentInputModeDict"] as? [String: Any]
    let modes = dictionary?["tsInputModeListKey"] as? [String: [String: Any]] ?? [:]
    return modes.compactMap { mode, values in
        guard let id = values["TISInputSourceID"] as? String, id.hasPrefix(bundleID + ".") else { return nil }
        return (id, mode)
    }
}
func catalogMatches(_ expected: [(String, String)]) -> Bool {
    let catalog = sources()
    return !expected.isEmpty && catalog.contains { string($0, kTISPropertyInputSourceID) == bundleID } && expected.allSatisfy { id, mode in
        catalog.filter { string($0, kTISPropertyInputSourceID) == id && string($0, kTISPropertyInputModeID) == mode && boolean($0, kTISPropertyInputSourceIsSelectCapable) }.count == 1
    }
}
let args = Array(CommandLine.arguments.dropFirst())
let command = args.first ?? "status"
let targetID = command == "select-roman" ? romanID : sourceID
if command == "register" {
    let metadata = info()
    let expected = expectedModes(metadata)
    let status = TISRegisterInputSource(installed as CFURL)
    print("Register OSStatus: \(status)")
    guard status == noErr, catalogMatches(expected) else { fail("Registered catalog does not match the installed bundle") }
    preferences.set(metadata["CFBundleVersion"] as? String ?? "", forKey: "OreoreIMERegisteredUpdateVersion")
} else if command == "enable" {
    let catalog = sources()
    let parent = catalog.filter { string($0, kTISPropertyInputSourceID) == bundleID }
    let children = catalog.filter { string($0, kTISPropertyInputSourceID) != bundleID }
    for source in parent + children { print("Enable OSStatus: \(TISEnableInputSource(source))") }
    let expected = expectedModes(info())
    guard catalogMatches(expected), sources().allSatisfy({ boolean($0, kTISPropertyInputSourceIsEnabled) }) else {
        fail("Input-mode enablement is not confirmed; check System Settings")
    }
} else if command == "disable" {
    // Text Input Sources has no call to unregister: removing the app does that.
    let enabled = sources().filter { boolean($0, kTISPropertyInputSourceIsEnabled) }
    for source in enabled.reversed() { print("Disable OSStatus: \(TISDisableInputSource(source))") }
    guard sources().allSatisfy({ !boolean($0, kTISPropertyInputSourceIsEnabled) }) else {
        fail("Input sources are still enabled; remove them in System Settings")
    }
    exit(0)
} else if command == "select" || command == "select-roman" {
    let mode = command == "select-roman" ? "com.apple.inputmethod.Roman" : "com.apple.inputmethod.Japanese"
    let matching = sources().filter {
        string($0, kTISPropertyInputSourceID) == targetID && string($0, kTISPropertyInputModeID) == mode &&
        boolean($0, kTISPropertyInputSourceIsEnabled) && boolean($0, kTISPropertyInputSourceIsSelectCapable)
    }
    guard matching.count == 1, TISSelectInputSource(matching[0]) == noErr, currentID() == targetID else { fail("Source selection failed") }
} else if command != "status" {
    fail("Usage: input-source.swift [status|register|enable|disable|select|select-roman]")
}
print("Current: \(currentID())")
for source in sources() {
    print("\(string(source, kTISPropertyInputSourceID)): mode=\(string(source, kTISPropertyInputModeID)), enabled=\(boolean(source, kTISPropertyInputSourceIsEnabled) ? 1 : 0), selectable=\(boolean(source, kTISPropertyInputSourceIsSelectCapable) ? 1 : 0)")
}
if sources().isEmpty { fail("Input source is not registered") }
