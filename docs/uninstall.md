# アンインストール

`Scripts/install.sh`で入れたOreoreIMEを取り除く手順です。

```sh
Scripts/uninstall.sh --dry-run   # 消すものと残すものを表示するだけ
Scripts/uninstall.sh             # アプリだけを消す
Scripts/uninstall.sh --delete-data   # 保存データも消す
```

## 何をするか

1. 消すもの・残すものを表示します。置き場所にOreoreIME以外のアプリがあるとき、消す場所がリンクのときは、何もせずに止めます。
2. インストールと同じロックを取ります。インストール中なら止めます。
3. OreoreIMEを終了します。入力中のときは止まるので、確定して別の入力ソースに切り替えてから、やり直してください。
4. 入力ソースから外します。外せなかったときは、「システム設定 → キーボード → 入力ソース → 編集」で削除してください。
5. LaunchServicesの登録を消し、`~/Library/Input Methods/OreoreIME.app`を削除します。
6. インストール時に設定へ書いた値（`OreoreIMERegisteredUpdateVersion`）を消します。

入力メニューに名前が残るときは、ログアウトしてもう一度ログインしてください。

## 残すもの

次のデータは、はじめは消しません。`--delete-data`を付けたときだけ消します。消したデータは戻せないので、必要なら先に設定の「バックアップ」で書き出してください。

| 場所 | 中身 |
| --- | --- |
| `~/Library/Application Support/io.github.myzkey.oreoreime/` | 学習履歴・ユーザ辞書・変換ルール・統計（`personal-ime.sqlite3`と`-wal`・`-shm`）、更新前のアプリのバックアップ（`UpdateBackups`） |
| 設定（`io.github.myzkey.inputmethod.oreoreime`のドメイン） | 見た目・ローマ字表・定型文・アプリごとの設定など。`defaults delete`で消します。 |
| `~/Library/Caches/io.github.myzkey.inputmethod.oreoreime/` | 更新の確認とダウンロードのキャッシュ |
| `~/Library/HTTPStorages/io.github.myzkey.inputmethod.oreoreime/` | 更新の確認の通信の記録 |

設定の「バックアップ」で書き出したファイルは、選んだ場所にあるので消しません。リポジトリの`build/install-backups/`（インストールで置き換えた前の版）と`build/qa/`の記録も消しません。不要なら手で消してください。

## テスト

消す場所の選び方と、おかしな場所を断ることは`Tools/xtask/src/uninstall.rs`のテストで、スクリプトの流れは`Tools/xtask/tests/uninstall_script.rs`で確かめます。どちらも一時的なホームフォルダで動き、このMacのアプリ・入力ソース・設定には触れません。

```sh
cargo test --manifest-path Tools/xtask/Cargo.toml uninstall::
cargo test --manifest-path Tools/xtask/Cargo.toml --test uninstall_script
```
