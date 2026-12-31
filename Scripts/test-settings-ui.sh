#!/bin/zsh
set -eu
cd "${0:A:h:h}"
if (( $# != 0 )); then print -u2 "Usage: Scripts/test-settings-ui.sh"; exit 2; fi
cargo build --quiet --locked --manifest-path Tools/xtask/Cargo.toml
task_xtask=Tools/xtask/target/debug/xtask
$task_xtask check-ui-session
rm -f build/qa/settings-ui-tests.json
swift build -c release --product SettingsUIContractTests
task_bin_dir=$(swift build -c release --show-bin-path)
task_app="$PWD/build/qa/settings-ui-tests/SettingsUIContractTests.app"
mkdir -p "$task_app/Contents/MacOS"
cp "$task_bin_dir/SettingsUIContractTests" "$task_app/Contents/MacOS/SettingsUIContractTests"
cat > "$task_app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>io.github.myzkey.oreoreime.SettingsUIContractTests</string><key>CFBundleExecutable</key><string>SettingsUIContractTests</string><key>CFBundleName</key><string>Settings UI Tests</string><key>CFBundlePackageType</key><string>APPL</string><key>NSPrincipalClass</key><string>NSApplication</string></dict></plist>
PLIST
codesign --force --sign - "$task_app"
$task_xtask run-test-app "$task_app" "$PWD/build/qa/settings-ui-tests.json"
