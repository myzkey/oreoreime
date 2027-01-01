#!/bin/zsh
set -euo pipefail
cd "${0:A:h:h}"
if (( $# == 0 )); then
    task_cases=(cold-temporary temporary hardware external external-temporary same-source-temporary focus escape-temporary delete-temporary tab-temporary repeat-temporary rapid-temporary secure-field app-switch-temporary app-switch-hiragana app-switch-direct)
else
    task_cases=("$@")
fi
for task_case in "${task_cases[@]}"; do
    case "$task_case" in
        cold-temporary|temporary|hardware|external|external-temporary|same-source-temporary|focus|escape-temporary|delete-temporary|tab-temporary|repeat-temporary|rapid-temporary|secure-field|update-temporary|update-hiragana|update-direct|wake-temporary|wake-hiragana|wake-direct|app-switch-temporary|app-switch-hiragana|app-switch-direct) ;;
        *) print -u2 "Unknown input-method test case: $task_case"; exit 2 ;;
    esac
done
cargo run --quiet --locked --manifest-path Tools/xtask/Cargo.toml -- check-ui-session
task_dir="$PWD/build/qa/input-method-integration"
task_app="$task_dir/InputMethodProbe.app"
mkdir -p "$task_app/Contents/MacOS"
swiftc -swift-version 6 Tests/IMKIntegrationTests/main.swift -o "$task_app/Contents/MacOS/InputMethodProbe" -framework AppKit -framework Carbon
cat > "$task_app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>io.github.myzkey.oreoreime.ModeProbe</string><key>CFBundleExecutable</key><string>InputMethodProbe</string><key>CFBundleName</key><string>InputMethodProbe</string><key>CFBundlePackageType</key><string>APPL</string><key>NSPrincipalClass</key><string>NSApplication</string></dict></plist>
PLIST
codesign --force --sign - "$task_app"
task_peer="$task_dir/InputMethodPeer.app"
mkdir -p "$task_peer/Contents/MacOS"
swiftc -swift-version 6 -parse-as-library Tests/IMKIntegrationTests/Peer.swift -o "$task_peer/Contents/MacOS/InputMethodPeer" -framework AppKit
cat > "$task_peer/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>io.github.myzkey.oreoreime.ModePeer</string><key>CFBundleExecutable</key><string>InputMethodPeer</string><key>CFBundleName</key><string>InputMethodPeer</string><key>CFBundlePackageType</key><string>APPL</string><key>NSPrincipalClass</key><string>NSApplication</string></dict></plist>
PLIST
codesign --force --sign - "$task_peer"
for task_case in "${task_cases[@]}"; do
    if [[ "$task_case" == cold-temporary ]]; then
        swift - <<'SWIFT'
import AppKit
import Carbon
let source = TISCopyCurrentKeyboardInputSource().takeRetainedValue()
let pointer = TISGetInputSourceProperty(source, kTISPropertyInputSourceID)!
guard (Unmanaged<CFString>.fromOpaque(pointer).takeUnretainedValue() as String).hasPrefix("com.apple.") else {
    fputs("Cold-start probe requires a system input source before restarting the IME.\n", stderr); exit(2)
}
let apps = NSRunningApplication.runningApplications(withBundleIdentifier: "io.github.myzkey.inputmethod.oreoreime")
for app in apps { _ = app.terminate() }
let deadline = Date().addingTimeInterval(5)
while apps.contains(where: { !$0.isTerminated }) && Date() < deadline { RunLoop.current.run(until: Date().addingTimeInterval(0.1)) }
guard apps.allSatisfy(\.isTerminated) else { exit(2) }
SWIFT
        open -g "$HOME/Library/Input Methods/OreoreIME.app"
    fi
    rm -f "$task_dir/$task_case.json" "$task_dir/$task_case.ready.json"
    "$task_app/Contents/MacOS/InputMethodProbe" "$task_dir/$task_case.json" "$task_case"
done
