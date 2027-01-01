#!/bin/zsh
# Takes back what Scripts/install.sh did. What the app saved stays unless
# --delete-data is given; --dry-run only shows what would go.
set -euo pipefail
cd "${0:A:h:h}"
task_delete_data=false
task_dry_run=false
for task_argument in "$@"; do
    case "$task_argument" in
        --delete-data) task_delete_data=true ;;
        --dry-run) task_dry_run=true ;;
        *) print -u2 'Usage: Scripts/uninstall.sh [--dry-run] [--delete-data]'; exit 2 ;;
    esac
done
task_flags=()
if $task_delete_data; then task_flags+=(--delete-data); fi
cargo build --quiet --locked --manifest-path Tools/xtask/Cargo.toml
task_xtask=Tools/xtask/target/debug/xtask
task_bundle=io.github.myzkey.inputmethod.oreoreime
task_destination="$HOME/Library/Input Methods/OreoreIME.app"
task_lsregister=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
task_defaults=/usr/bin/defaults
# The paths are checked, and shown, before anything is touched.
"$task_xtask" uninstall-files --dry-run "${task_flags[@]}"
if $task_dry_run; then exit 0; fi
# The same lock as the installation, so that the two do not run at once.
task_lock="${task_destination:h}/.oreoreime-install.lock"
task_operation=$(/usr/bin/uuidgen)
if [[ -d "${task_destination:h}" ]]; then
    if ! mkdir "$task_lock"; then
        print -u2 '別のインストール処理のロックがあります。先行処理の終了を確認してください。'; exit 1
    fi
    print -r -- "$task_operation" > "$task_lock/owner"
    print -r -- "$$" > "$task_lock/pid"
fi
task_cleanup() {
    local task_status=$?
    if [[ "$(cat "$task_lock/owner" 2>/dev/null)" == "$task_operation" ]]; then rm -rf "$task_lock"; fi
    exit "$task_status"
}
trap task_cleanup EXIT
# Without these, zsh would end on a signal without the cleanup.
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
swift - <<'SWIFT'
import AppKit
let apps = NSRunningApplication.runningApplications(withBundleIdentifier: "io.github.myzkey.inputmethod.oreoreime")
for app in apps where !app.terminate() {
    fputs("IME_UNINSTALL_DEFERRED: Commit input and switch to another input source before retrying.\n", stderr); exit(1)
}
let deadline = Date().addingTimeInterval(10)
while apps.contains(where: { !$0.isTerminated }), Date() < deadline {
    RunLoop.current.run(until: Date().addingTimeInterval(0.1))
}
guard apps.allSatisfy(\.isTerminated) else {
    fputs("IME_UNINSTALL_DEFERRED: OreoreIME is in use or completing writes. Commit input and switch to another input source before retrying.\n", stderr); exit(1)
}
SWIFT
if ! swift Scripts/input-source.swift disable; then
    print -u2 '入力ソースを外せませんでした。「システム設定 → キーボード → 入力ソース → 編集」で OreoreIME を削除してください。'
fi
if [[ -d "$task_destination" ]]; then
    if ! task_output=$("$task_lsregister" -u "$task_destination" 2>&1) && [[ "$task_output" != *": -10814"* ]]; then
        print -u2 -- "$task_output"; exit 1
    fi
fi
"$task_xtask" uninstall-files "${task_flags[@]}"
if $task_delete_data; then
    "$task_defaults" delete "$task_bundle" >/dev/null 2>&1 || true
else
    # Only the key that the installation wrote; the settings stay.
    "$task_defaults" delete "$task_bundle" OreoreIMERegisteredUpdateVersion >/dev/null 2>&1 || true
fi
print 'OreoreIME を削除しました。入力メニューから消えないときは、ログアウトしてもう一度ログインしてください。'
if ! $task_delete_data; then
    print '保存データは残しています。消すときは Scripts/uninstall.sh --delete-data を実行してください。'
fi
