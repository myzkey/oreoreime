#!/bin/zsh
set -euo pipefail
cd "${0:A:h:h}"
if [[ "${1:-}" == "--use-built-bundle" ]]; then
    shift
    if (( $# != 0 )); then print -u2 'Unexpected arguments with --use-built-bundle'; exit 2; fi
else
    Scripts/build.sh "$@"
fi
# Built before anything is touched: a rollback must not have to compile first.
cargo build --quiet --locked --manifest-path Tools/xtask/Cargo.toml
mkdir -p build/qa build/install-backups
swift Scripts/test-bundle.swift build/OreoreIME.app build/qa/bundle-tests.json
task_destination="$HOME/Library/Input Methods/OreoreIME.app"
mkdir -p "${task_destination:h}"
task_lock="${task_destination:h}/.oreoreime-install.lock"
if ! mkdir "$task_lock"; then
    print -u2 '別のインストール処理のロックがあります。先行処理の終了を確認してください。'; exit 1
fi
task_operation=$(/usr/bin/uuidgen)
print -r -- "$task_operation" > "$task_lock/owner"
print -r -- "$$" > "$task_lock/pid"
task_stage=''
task_backup="$PWD/build/install-backups/$(date +%Y%m%d-%H%M%S)-$task_operation.backup"
task_journal="$PWD/build/qa/install-$task_operation.json"
task_xtask=''
task_success=false
task_started=false
task_replacing=false
task_lsregister=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
task_unregister() {
    local task_output
    if task_output=$("$task_lsregister" -u "$1" 2>&1); then return 0; fi
    if [[ "$task_output" == *": -10814"* ]]; then return 0; fi
    print -u2 -- "$task_output"; return 1
}
task_stop() {
    swift - <<'SWIFT'
import AppKit
let apps = NSRunningApplication.runningApplications(withBundleIdentifier: "io.github.myzkey.inputmethod.oreoreime")
for app in apps where !app.terminate() {
    fputs("IME_INSTALL_DEFERRED: Commit input and switch to another input source before retrying.\n", stderr); exit(1)
}
let deadline = Date().addingTimeInterval(10)
while apps.contains(where: { !$0.isTerminated }), Date() < deadline {
    RunLoop.current.run(until: Date().addingTimeInterval(0.1))
}
guard apps.allSatisfy(\.isTerminated) else {
    fputs("IME_INSTALL_DEFERRED: OreoreIME is in use or completing writes. Commit input and switch to another input source before retrying.\n", stderr); exit(1)
}
SWIFT
}
task_cleanup() {
    local task_status=$?
    set +e
    trap '' HUP INT TERM
    if ! $task_success; then
        local task_can_rollback=true
        if $task_started && ! task_stop; then task_can_rollback=false; fi
        if $task_can_rollback && $task_replacing; then
            task_unregister "$task_destination"
            if "$task_xtask" install-transaction rollback "$task_journal"; then
                if [[ -d "$task_destination" ]]; then
                    "$task_lsregister" -f "$task_destination"
                    swift Scripts/input-source.swift register
                    open -g "$task_destination"
                fi
            else
                task_can_rollback=false
                print -u2 "旧アプリの自動復旧を完了できませんでした。復旧記録: $task_journal"
            fi
        fi
        if ! $task_can_rollback; then
            print -u2 "復旧未完了のためバックアップを保持しています。復旧記録: $task_journal"
        fi
        if (( task_status == 0 )); then task_status=1; fi
    fi
    if [[ -n "$task_stage" ]]; then rm -rf "$task_stage"; fi
    if [[ "$(cat "$task_lock/owner" 2>/dev/null)" == "$task_operation" ]]; then rm -rf "$task_lock"; fi
    exit "$task_status"
}
trap task_cleanup EXIT
# Without these, zsh would end on a signal and leave everything as it is.
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
# Validate the complete staged bundle before touching the running installation.
task_stage=$(mktemp -d "${task_destination:h}/.oreoreime-install.XXXXXX")
ditto build/OreoreIME.app "$task_stage/OreoreIME.app"
codesign --verify --strict --deep "$task_stage/OreoreIME.app"
# A copy, which no other build replaces before this installation is over.
cp Tools/xtask/target/debug/xtask "$task_stage/xtask"
task_xtask="$task_stage/xtask"
# Explicit conditionals are required: zsh ERR_EXIT inside a function can skip
# the top-level EXIT trap. All failures must reach transaction cleanup.
if ! task_stop; then exit 1; fi
task_replacing=true
if [[ -d "$task_destination" ]] && ! task_unregister "$task_destination"; then exit 1; fi
"$task_xtask" install-transaction begin "$task_stage/OreoreIME.app" "$task_destination" "$task_backup" "$task_journal"
if ! task_unregister "$PWD/build/OreoreIME.app"; then exit 1; fi
"$task_lsregister" -f "$task_destination"
swift Scripts/input-source.swift register
# Explicit fault injection exercises rollback without altering user data.
if [[ "${OREOREIME_INSTALL_TEST_FAILURE:-}" == 'after-register' ]]; then
    print -u2 'Injected registration-phase failure for the recovery test'; exit 1
fi
if ! swift Scripts/input-source.swift enable; then
    print -u2 'アプリの配置は完了しましたが、入力モードの有効化は未確認です。システム設定で追加してください。'
fi
open -g "$task_destination"
task_started=true
"$task_xtask" install-transaction commit "$task_journal"
task_success=true
print "Installed: $task_destination"
# The catalog can report "enabled" for a mode name saved by an older version.
if ! "$task_xtask" check-saved-input-source "$task_destination"; then
    print -u2 'アプリのインストールは完了しています。上の手順のあとに使えます。'
fi
