# 守るものと確かめ方

OreoreIMEは、このMacで打つ文字をすべて受け取ります。その文字を必要以上に残さず、外に出さず、外から来たデータに操られないことを目標にします。

## データの流れ

| 境界 | 通るもの | 信用するか | 守り方 |
| --- | --- | --- | --- |
| 入力先のアプリ ⇔ OreoreIME | キー、確定した文字、カーソルの位置 | しない | [読む範囲の制限](access.md)、[保護された入力](protected-input.md) |
| OreoreIME ⇔ 変換エンジン（別プロセス） | 読みと候補 | 応答は信用しない | 時間・件数・大きさの上限。制御文字を含む候補は捨てる |
| OreoreIME ⇔ 学習データ（SQLite） | 選んだ語、辞書、ルール | 壊れている前提で読む | 本人だけが読める権限。消した行は上書き。[プライベート入力](private-input.md)では書かない（[詳細](storage-protection.md)） |
| 選んだファイル → OreoreIME | 辞書、バックアップ | しない | [取り込みの制限](importing.md)、[暗号化したバックアップ](storage-protection.md#暗号化したバックアップ) |
| クリップボード → OreoreIME | コピーした文字 | しない | [頼まれたときだけ読む。履歴はメモリだけ](clipboard.md) |
| 更新の配布元 → OreoreIME | アプリ | 署名を確かめる | Sparkleの署名、[依存するものの固定](supply-chain.md) |

通信するのは更新の確認と取得だけです。変換では通信しません。AIなどの外部接続の機能はありません。加えるときは、使う人がその都度頼むこと、送る範囲を見せること、鍵をmacOSのキーチェーンに置くこと、応答を信用しないことを条件にします。

## 変換エンジンの実行

変換エンジンは、アプリが子プロセスとして起動します（`--engine-worker`）。どのエンジンを起動できるかは、ビルドの種類で決まります。種類はコンパイルのときに決まり、実行中には変えられません。

| | 配布版（`RELEASE_BUILD=1 Scripts/build.sh`） | 開発版（それ以外） |
| --- | --- | --- |
| 読む設定 | アプリの`Contents/Resources/EngineRuntime.json`だけ | `OREOREIME_ENGINE_CONFIG`があればそれ、なければアプリの設定 |
| `OREOREIME_ENGINE_CONFIG` | 使わない。使わなかったことをログに書く | 使う |
| 起動するプログラム | アプリの`Contents/Resources/Engine`の中にあるものだけ | 絶対パスで、実行できるファイルなら何でも |
| 引数 | `worker --configuration`と、`Engine`の中の`profile.json`と、`--bundled`だけ | 設定のとおり |
| 辞書とモデル | アプリの`Engine/data`の中。`profile.json`はそのフォルダーからの相対パスで書く | `build/data`。`profile.json`は絶対パスで書く |

配布版は、プログラムと`profile.json`のパスのシンボリックリンクをすべてたどってから確かめ、たどった先のパスで起動します。リンクで`Engine`の外を指していれば起動しません。`Engine`のフォルダー自体がリンクでも同じです。起動しなかった理由は、パスも入力も含まない決まった文で、`EngineLaunch`のカテゴリーのログに書きます。

### 配布版の辞書とモデル

`Scripts/build.sh`は配布版のとき、`profile.json`が指す辞書とモデルを`Contents/Resources/Engine/data`に写します（`cargo xtask embed-engine APP --bundle-data`）。

- `build/data`のファイルは、写したものを`Data/engine-assets.lock.json`のSHA-256と比べます。違うもの、記録にないもの、足りないものがあれば止まります。リポジトリのファイル（`Data/candidate-validity.json`）はそのまま写します。
- 学習の途中の重みやライセンスの文書など、エンジンが読まないものは写しません。ライセンスは`Contents/Resources/Licenses`にあります。
- 形態素解析の辞書の`matrix.bin`は、検索の辞書と同じもの（`manifest.json`のSHA-256が同じ）なら写しません。エンジンは検索の辞書のほうを使います。これで約1GB減ります。

エンジンは`--bundled`のとき、`profile.json`が指すパスを、`profile.json`のあるフォルダーから探します。絶対パス、`..`や`.`を含むパス、たどると外に出るシンボリックリンクは拒み、起動しません。エラーの文には、項目の名前だけを書き、パスは書きません。規則は`Packages/CorpusIME/src/worker/bundled.rs`にあり、そのテストが確かめます。読み込むときには、今までどおり、それぞれの`manifest.json`などと比べます。

アプリの大きさ（2027年1月1日の`build/data`で測りました）:

| | 開発版 | 配布版 |
| --- | --- | --- |
| アプリ | 約18MB | 約1.56GB（辞書とモデルが1,545MB） |
| zip（`ditto -c -k`） | 約5MB | 約790MB |

### 子プロセスに渡すもの

- 環境変数は`PATH=/usr/bin:/bin`だけです。アプリの環境変数（`HOME`や`DYLD_*`など）は渡しません。開発版だけ、`OREOREIME_ENGINE_CONFIG`を絶対パスにして`--engine-worker`に渡します。エンジン自体には渡しません。
- 作業フォルダーは`/`です。
- ファイル記述子は、標準入力・出力・エラーの3つだけです。`Process`は、ほかの記述子を子プロセスに渡しません。`--engine-worker`からエンジンに替わるときも、`posix_spawn`の`POSIX_SPAWN_CLOEXEC_DEFAULT`で、3つ以外をすべて閉じます。シグナルの設定も初期値に戻します。
- コアダンプは作りません（`RLIMIT_CORE`を0）。変換中の文字がファイルに残らないようにするためです。
- 壊れたときにworkerを作り直す動きは変わりません。
- `EngineTransportTests`が、テスト用のworkerから見える環境変数、作業フォルダー、記述子を確かめます。

メモリやCPUの上限は付けていません。macOSでは`RLIMIT_AS`が効かないためです。応答の大きさと時間の上限は、今までどおりアプリの側にあります。

- 配布版は`--lattice`では作れません。
- 配布版は`-DOREOREIME_RELEASE`を付けてコンパイルします。`Scripts/build.sh`は、できたアプリに`--check-engine-scope`で種類を尋ね、違えば止まります。
- 開発版では今までどおり、`OREOREIME_ENGINE_CONFIG=... swift run EngineContractTests`や品質を測る道具で、ほかのエンジンを試せます。
- 規則は`EngineLaunchPolicy`にあり、`EngineLaunchPolicyTests`が作り物のフォルダーで確かめます。

まだ足りないこと:

- 配布版を作って確かめるCIはありません（[依存するものの管理](supply-chain.md#配布版を作るとき)）。配布版を作るには、Developer IDの鍵を持つMacが要ります。
- 辞書とモデルを、使うときに`Data/engine-assets.lock.json`の記録と比べてはいません。アプリの署名が、中のファイルが変わっていないことを保証します。
- 1.5GBを超えるアプリの配り方（更新の差分など）は、まだ決めていません。
- `--engine-worker`からエンジンに替わるところ（`posix_spawn`と`RLIMIT_CORE`）には自動のテストがありません。配布版のアプリでエンジンを動かし、`ps -E`と`lsof`で、環境変数が`PATH`だけ、記述子が3つとエンジン自身が開いたファイルだけであることを確かめました。

## 考える脅威

- **漏れる:** パスワードや見せたくない文が、学習・設定・バックアップ・ログ・履歴に残る。別のアプリや入力欄に出る。
- **操られる:** 細工した辞書、バックアップ、エンジンの応答が、制御文字を送り込んだり、コードを動かしたりする。
- **止まる:** 壊れたデータや返らない応答で、入力できなくなる。

このMacを同じユーザーとして自由に操作できる相手、管理者権限を持つ相手、入力先のアプリ自体は、対象にしません。

## テスト

`Scripts/test-security.sh`が、CIのたびにmacOSで次のことを確かめます。すべて作り物のデータです。

| 確かめること | テスト |
| --- | --- |
| 目印の語を打ち、変換・確定・取り消し・ルールの登録・コピーをしても、データベースのファイル、設定、バックアップ、履歴のどこにも残らない。守りのない入力では見つかることも確かめる | `SecurityTests` |
| 保護された欄、プライベート入力、指定したアプリでの要求のすべてに、エンジンへの印が付く。ふつうの入力には付かない | `SecurityTests`、`EngineTransportTests` |
| 保護を解いた後にも出てこない。同時に使う2つの入力が混ざらない | `SecurityTests` |
| 変換中・確定中・候補の表示中に保護された状態へ変わる | `ProtectedInputTests` |
| プライベート入力の切り替え、アプリごとの指定 | `PrivateInputTests` |
| 入力先から読む範囲、何も読めない入力先 | `ClientAccessTests` |
| クリップボードを読むとき、機密の印、履歴の期限 | `ClipboardTests` |
| 壊れたデータベース、極端な数 | `SecurityTests` |
| データベースと一時ファイル・バックアップの権限、消した語がファイルと順位に残らないこと、暗号化したバックアップの改ざん・違うパスフレーズ | `StorageProtectionTests` |
| 学習の保持期間と件数の上限（動き続けている間も、日が変われば消えて戻らない）、ユーザ辞書とルールが消えないこと | `LearningRetentionTests` |
| 壊れた・大きすぎる・細工したファイル | `ImportHardeningTests` |
| エンジンの停止、壊れた応答、制御文字、返らない応答 | `EngineTransportTests`、`SecurityTests` |
| 配布版が、アプリの外のエンジン・リンクで外へ出るパス・相対パス・`OREOREIME_ENGINE_CONFIG`を受け付けない | `EngineLaunchPolicyTests` |
| 通信・ログ・画面の取得などの機能が、決めた場所の外で使われていない | `cargo xtask check-architecture` |

Rustのエンジンと外部とのやりとり（FFI）は`cargo test`、エンジンを組み込む形は`cargo xtask test-portable-core`が、macOS・iOSシミュレータ・Windowsで調べます。更新の署名は`cargo xtask test-update-packaging`、既知の脆弱性は週に1回の`Dependency audit`が調べます。

入力した内容を保存・表示・送信する機能を加えるときは、`SecurityTests`の`work()`にその操作を、`kept()`に保存先を足します。

## 実際のMacで確かめること

自動では確かめられないので、リリースの前に手で行います。作り物の値だけを使ってください。

1. Safari、Chrome、1つ以上のほかのアプリのパスワード欄で、打っても候補が出ない。「学習履歴」にも残らない。
2. 打っている途中でパスワード欄へ移ると、候補が消える。
3. プライベート入力をオンにして確定した語が、「学習履歴」に出ない。
4. アクセシビリティの許可を取り消しても、変換と確定ができる。
5. パスワード管理アプリでコピーした値が、`;cp`に出ない。
6. コンソールのアプリでOreoreIMEのログを見て、打った文字が出ていない。

2026-12-30の時点で、これらはまだ済んでいません。

## リリースの判断

- `Scripts/test-security.sh`が失敗している版は出しません。
- 入力した文字が漏れる、外から操られる問題は、ほかの変更を止めて先に直します。
- 直した後に、同じ問題を見つけるテストを加えます。
- 直っていない問題の詳しい内容は、公開のIssue・PR・CIのログに書きません。
