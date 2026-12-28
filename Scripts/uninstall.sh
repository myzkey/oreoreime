#!/bin/zsh
set -eu
# Only the application is removed. Personal rules, dictionary and statistics stay.
task_destination="$HOME/Library/Input Methods/OreoreIME.app"
if [[ -d "$task_destination" ]]; then
    /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -u "$task_destination" || true
    rm -rf "$task_destination"
fi
echo "OreoreIME を削除しました。保存データは残しています。入力ソースからも削除してください。"
