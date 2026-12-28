#!/bin/zsh
set -eu
cd "${0:A:h:h}"
Scripts/build.sh "$@"
task_destination="$HOME/Library/Input Methods/OreoreIME.app"
mkdir -p "${task_destination:h}"
ditto build/OreoreIME.app "$task_destination"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$task_destination"
swift Scripts/input-source.swift register
echo "Installed: $task_destination"
echo "システム設定 > キーボード > テキスト入力 > 編集 > ＋ > 日本語 から OreoreIME を追加してください。表示されない場合はログアウト／ログインしてください。"
