#!/bin/zsh
set -eu
cd "${0:A:h:h}"
source Scripts/lib/test-app.zsh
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
codesign --force --sign - "$task_app/Contents/Frameworks/libDomain.dylib"
task_finish_test_app "$task_app" CandidatePanelTests io.github.myzkey.oreoreime.CandidatePanelTests
"$task_app/Contents/MacOS/CandidatePanelTests" "$@" --output "$PWD/build/qa/candidate-panel-tests.json"
