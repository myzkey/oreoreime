#!/bin/zsh
set -eu
cd "${0:A:h:h}"
source Scripts/lib/test-app.zsh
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
task_finish_test_app "$task_app" SettingsUIContractTests io.github.myzkey.oreoreime.SettingsUIContractTests "Settings UI Tests"
$task_xtask run-test-app "$task_app" "$PWD/build/qa/settings-ui-tests.json"
