#!/bin/zsh
# Measures the installed input method in a real text field. It types for about a
# minute: select OreoreIME first and leave the keyboard and mouse alone.
set -euo pipefail
cd "${0:A:h:h}"
source Scripts/lib/test-app.zsh
cargo run --quiet --locked --manifest-path Tools/xtask/Cargo.toml -- check-ui-session
task_app="$PWD/build/qa/input-latency/InputLatencyProbe.app"
mkdir -p "$task_app/Contents/MacOS"
swiftc -O -swift-version 6 Tests/InputLatencyProbe/main.swift -o "$task_app/Contents/MacOS/InputLatencyProbe" -framework AppKit -framework Carbon
task_finish_test_app "$task_app" InputLatencyProbe io.github.myzkey.oreoreime.LatencyProbe
[[ "${1:-}" == --build-only ]] && exit 0
"$task_app/Contents/MacOS/InputLatencyProbe" "$PWD/build/qa/input-latency.json"
