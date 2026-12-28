import Foundation
import Carbon

// Manage only this IME. A successful OSStatus is not proof of enablement.
let bundleID = "io.github.myzkey.inputmethod.oreoreime"
let sourceID = bundleID + ".Japanese"
let modeID = sourceID
func property(_ source: TISInputSource, _ key: CFString) -> String {
    guard let pointer = TISGetInputSourceProperty(source, key) else { return "" }
    return String(describing: Unmanaged<AnyObject>.fromOpaque(pointer).takeUnretainedValue())
}
func sources() -> [TISInputSource] {
    guard let list = TISCreateInputSourceList(nil, true)?.takeRetainedValue() as? [TISInputSource] else { return [] }
    return list.filter {
        let id = property($0, kTISPropertyInputSourceID)
        return id == bundleID || id == sourceID
    }
}
let command = CommandLine.arguments.dropFirst().first ?? "status"
if command == "register" {
    let url = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Input Methods/OreoreIME.app")
    let status = TISRegisterInputSource(url as CFURL)
    print("Register OSStatus: \(status)")
    guard status == noErr else { exit(1) }
} else if command == "enable" {
    for source in sources() { print("Enable OSStatus: \(TISEnableInputSource(source))") }
} else if command == "select" {
    let matchingSources = sources().filter {
        property($0, kTISPropertyInputSourceID) == sourceID &&
        property($0, kTISPropertyBundleID) == bundleID &&
        property($0, kTISPropertyInputModeID) == modeID &&
        property($0, kTISPropertyInputSourceIsSelectCapable) == "1" &&
        property($0, kTISPropertyInputSourceIsEnabled) == "1"
    }
    guard matchingSources.count == 1 else {
        print("選択可能な入力ソースは厳密に1件必要です。該当件数: \(matchingSources.count)"); exit(2)
    }
    let source = matchingSources[0]
    let status = TISSelectInputSource(source)
    print("Select OSStatus: \(status)")
    guard status == noErr else { exit(2) }
} else if command != "status" {
    print("Usage: swift Scripts/input-source.swift [register|enable|select|status]"); exit(1)
}
let current = TISCopyCurrentKeyboardInputSource().takeRetainedValue()
print("Current: \(property(current, kTISPropertyInputSourceID))")
let registered = sources()
for source in registered {
    print("\(property(source, kTISPropertyInputSourceID)): mode=\(property(source, kTISPropertyInputModeID)), enabled=\(property(source, kTISPropertyInputSourceIsEnabled)), selectable=\(property(source, kTISPropertyInputSourceIsSelectCapable))")
}
if registered.isEmpty { print("未登録です。初回インストール後はログインし直す必要がある場合があります。"); exit(2) }
if command == "enable", registered.contains(where: { property($0, kTISPropertyInputSourceIsEnabled) != "1" }) {
    print("APIは成功を返しましたが、有効化されていません。ログインし直して状態を再確認してください。")
    exit(2)
}
if command == "select", property(current, kTISPropertyInputSourceID) != sourceID { exit(2) }
