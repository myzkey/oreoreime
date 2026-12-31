#!/bin/zsh
# Measures the installed input method in a real text field. It types for about a
# minute: select OreoreIME first and leave the keyboard and mouse alone.
set -euo pipefail
cd "${0:A:h:h}"
cargo run --quiet --locked --manifest-path Tools/xtask/Cargo.toml -- check-ui-session
task_app="$PWD/build/qa/input-latency/InputLatencyProbe.app"
mkdir -p "$task_app/Contents/MacOS"
swiftc -O -swift-version 6 Tests/InputLatencyProbe/main.swift -o "$task_app/Contents/MacOS/InputLatencyProbe" -framework AppKit -framework Carbon
cat > "$task_app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>io.github.myzkey.oreoreime.LatencyProbe</string><key>CFBundleExecutable</key><string>InputLatencyProbe</string><key>CFBundleName</key><string>InputLatencyProbe</string><key>CFBundlePackageType</key><string>APPL</string><key>NSPrincipalClass</key><string>NSApplication</string></dict></plist>
PLIST
codesign --force --sign - "$task_app"
[[ "${1:-}" == --build-only ]] && exit 0
"$task_app/Contents/MacOS/InputLatencyProbe" "$PWD/build/qa/input-latency.json"
