#!/bin/zsh
set -eu
cd "${0:A:h:h}"
if (( $# > 1 )) || { (( $# == 1 )) && [[ "$1" != "--stability" ]]; }; then
    print -u2 "Usage: Scripts/test-candidate-panel.sh [--stability]"; exit 2
fi
cargo run --quiet --locked --manifest-path Tools/xtask/Cargo.toml -- check-ui-session
rm -f build/qa/candidate-panel-tests.json
task_dir="$PWD/build/qa/candidate-panel-tests"
task_app="$task_dir/CandidatePanelTests.app"
mkdir -p "$task_app/Contents/MacOS" "$task_app/Contents/Frameworks"
swiftc -emit-library -emit-module -module-name Domain Packages/IMECore/Sources/Domain/*.swift -o "$task_app/Contents/Frameworks/libDomain.dylib" -emit-module-path "$task_dir/Domain.swiftmodule" -Xlinker -install_name -Xlinker @rpath/libDomain.dylib
swiftc -swift-version 6 -g -I "$task_dir" -L "$task_app/Contents/Frameworks" -lDomain Apps/InputMethod/ClientCaret.swift Apps/InputMethod/CandidatePanel.swift Tests/CandidatePanelTests/Stability.swift Tests/CandidatePanelTests/main.swift -o "$task_app/Contents/MacOS/CandidatePanelTests" -Xlinker -rpath -Xlinker @executable_path/../Frameworks
cat > "$task_app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>io.github.myzkey.oreoreime.CandidatePanelTests</string><key>CFBundleExecutable</key><string>CandidatePanelTests</string><key>CFBundleName</key><string>CandidatePanelTests</string><key>CFBundlePackageType</key><string>APPL</string><key>NSPrincipalClass</key><string>NSApplication</string></dict></plist>
PLIST
codesign --force --sign - "$task_app/Contents/Frameworks/libDomain.dylib"
codesign --force --sign - "$task_app"
"$task_app/Contents/MacOS/CandidatePanelTests" "$@" --output "$PWD/build/qa/candidate-panel-tests.json"
