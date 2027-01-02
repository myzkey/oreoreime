# 共通コアとほかのOS

変換・入力セッション・辞書・学習は、macOSに依存しない部品に分かれています。WindowsやiOS向けの製品はまだありません。ここには、作るときの境目と、確かめたこと・まだ確かめていないことを書きます。

## 構成

| 部品 | 場所 | 役割 |
| --- | --- | --- |
| 変換エンジン | `Packages/CorpusIME/src/lib.rs`・`src/engine.rs`・`src/dictionary.rs`・`src/lattice.rs`・`src/search.rs` | 辞書探索と候補の生成 |
| コマンドライン | `src/main.rs`・`src/cli.rs` | 標準入出力のJSON。macOS版が別プロセスとして使います |
| C ABI | `src/ffi.rs`・`include/oreoreime_core.h` | 同じJSONを関数で受け渡します |
| OSとの境目 | `src/mapped.rs`・`src/sqlite.rs` | ファイルのメモリマップと、OS付属のSQLite（Windowsは`winsqlite3`） |
| 共通のSwift | `Packages/IMECore/Package.swift` | `Domain`・`Application`・`Infrastructure`・`Session`・`SettingsFeature`・`EmbeddedEngine` |
| macOSだけのSwift | 一番上の`Package.swift` | `ProcessEngine`（別プロセスとの通信）、設定画面、更新、`Apps/InputMethod` |

二つの`Package.swift`は同じソースを使います。`cargo xtask check-architecture`が、共通の部品へAppKitなどが入り込むのを防ぎます。

### 変換エンジンの呼び方

- `EmbeddedEngine`は、同じプロセスの中で辞書探索だけを行います。Python・GPU・ネットワークは使いません。
- `ProcessEngine`の`EngineAdapter`は、別プロセスのエンジンと並べ替えモデルを使います。
- どちらも`ConversionEngine`に従い、取り消しも同じように働きます。
- 並べ替えモデルを別の実行環境へ移すときは、`final`を付けずに要求します。候補ごとの特徴量と文節が返るので、並べ替えたあとの仕上げは、Rustのworkerの`src/finish.rs`と同じにします。モデルが使えないときは`final`の結果をそのまま使えます。

C ABIの約束（文字コード、大きさの上限、所有権、エラー番号、スレッド）は、ヘッダーに書いてあります。Rustのpanicは境界を越えず、エラー番号3になります。

#### エンジンの番号と解放（版2）

版2から、`oreoreime_core_open`が渡すのはエンジンのアドレスではなく、ライブラリの表に登録した番号（`uint64_t`、0はなし）です。番号は二度と使いません。どの呼び出しも表から探すので、次のものは未定義動作にならず、エラー番号1（`OREOREIME_INVALID`）で断ります。

- 0、開いたことのない番号、閉じた後の番号。閉じた後に同じ番号が別のエンジンを指すこともありません。
- 二度目の`oreoreime_core_close`。
- 要求の途中での`oreoreime_core_close`。表から外し、その要求を（`id`があれば）取り消します。エンジンは、その要求が返ったときに解放します。後の呼び出しは断ります。
- NULLのポインタ。`open`のエンジンの置き場がNULLなら何も開かず、エラーや答えの置き場がNULLなら状態の番号だけを返します。

エンジンどうしは何も共有しません。取り消し・忘れる合図・解放は、そのエンジンだけに効きます。一つのエンジンへの呼び出しは順に処理し、`give_up`と`close`だけはすぐ返ります。辞書のSQLiteの接続は一度に一つのスレッドだけが使い、SQLiteがスレッドに対応していなければ開きません。

ライブラリが確かめられず、呼ぶ側の責任になるのは、長さの分だけ読めないポインタと、ライブラリが書いたのではない、変えた、または二つのスレッドで同時に解放するテキストだけです。

版1（アドレスを渡す形）との互換性は持ちません。利用者は`EmbeddedEngine`だけで、番号を受け取り、`oreoreime_core_version() == 2`を確かめるように変えました。`tests/ffi_contract.rs`が、C ABIの関数だけを使って、開く・要求・取り消し・忘れる・閉じる、開いていない番号、閉じた後の呼び出し、要求中の解放、複数のエンジン、複数のスレッド、NULLを確かめます。

## 新しいOSに対応するとき

1. `cargo xtask build-core-library`でライブラリを作ります。Apple向けは`xcframework`でまとめて作れます。
2. `SessionClient`を実装します。取得できないものは`nil`を返します。
   - 入力先のアプリがわからないとき（`applicationIdentifier`が`nil`）は、学習しません。
   - パスワード欄かどうか判断できない欄では、`secureInput`を`true`にします。自動の候補表示、学習、個人の候補が止まります。答えは毎回その時点の状態にし、キーなしで変わったときは`protectionChanged()`を呼びます（[詳細](protected-input.md)）。
   - 選択範囲や周辺の文章が取れないときは、再変換と確定の取り消しが無効になります。
   - 位置と長さは、UTF-16の単位で受け渡します。
3. `CandidatePresenting`を実装します。候補の位置（`caret`）が`nil`なら、表示する側で場所を決めます。
4. 操作は`InputSession.perform`に渡します。`.type("か")`、`.deleteBackward`、`.action(.convert)`のように、キー番号は要りません。物理キーボードのショートカット設定も使うなら、キーをmacOSの番号に直して`handle`に渡します。
5. 入力欄ごとに`InputSession`を一つ作り、入力先が変わったら`deactivate`を呼びます。
6. 保存先（`SQLiteStore(url:)`）、辞書とモデルのパス（`EmbeddedEngine(arguments:)`）、設定（`UserDefaults`）を渡します。

`Packages/IMECore/Host/main.swift`が、最小の実装例です。

### 保存するデータ

データベースの形式はすべてのOSで同じです。SQLiteのWALと1秒の待ち時間を使うので、複数のプロセスから書いても壊れません。ただし`SQLiteStore`は起動時に読んだ内容を手元に持つため、ほかのプロセスの変更はすぐには見えません。複数のプロセスで使うなら、書くプロセスを一つに決めてください（Windowsではワーカー、iOSではApp Groupを使うアプリ本体か拡張のどちらか）。

## WindowsのTSFとつなぐ方針

TSFのDLLは、文字を入力するすべてのアプリの中に読み込まれます。そこで、DLLは薄くして、変換はユーザーごとに一つのワーカーへ任せます。

| 方式 | 長所 | 短所 |
| --- | --- | --- |
| 各アプリの中で変換 | 通信が要らない | アプリごとに辞書の索引とキャッシュを持つ。エンジンの異常でアプリが落ちる。32ビットやARM64のアプリにも同じDLLが要る |
| ユーザーごとのワーカー（採用） | メモリと学習データが一か所。異常が起きてもアプリは落ちない | 通信と、ワーカーの起動・再起動の管理が要る |

- **DLL（C++のCOM）が受け持つこと**: `ITfTextInputProcessorEx`と`ITfKeyEventSink`の登録、キーを操作へ直すこと、編集セッションの中での未確定文字列の更新・確定・取り消し、選択範囲と表示位置の取得、候補ウインドウの表示。Swiftの実行環境はアプリに読み込みません。
- **ワーカー（Swift）が受け持つこと**: `InputSession`、エンジン、学習。入力コンテキストごとに番号を付け、セッションを分けます。
- **通信**: ユーザーのセッションごとの名前付きパイプ。同じユーザーだけに許可し、リモート接続を拒みます。AppContainer（ストアアプリ）からの接続には専用の許可が要ります。
- **キー処理**: `OnTestKeyDown`には、DLLが持つ状態（未確定文字列や候補があるか）だけで答えます。ワーカーを短い時間しか待たず、答えがなければキーをアプリに返します。
- **スレッド**: TSFのオブジェクトは、作られたスレッドでだけ触ります。ワーカーの答えは番号で照合し、遅れて届いたものは捨てます。
- **異常時**: ワーカーとの接続が切れたら、未確定文字列をそのまま確定し、次のキーでつなぎ直します。
- **保護された欄**: 入力スコープがパスワードのとき、または判断できないときは`secureInput`を`true`にします。

macOSの`EngineAdapter`は`Process`と`poll`を使うので、Windowsでは共有しません。JSONの形式（`EngineMessages.swift`）は共有できます。

## 大きさ・速さ・メモリ

Apple M4 Pro・macOSで、並べ替えモデルを使わずに検証用の145件を変換した結果です。

| 項目 | 値 |
| --- | --- |
| 開いてから最初の変換まで | 134ミリ秒 |
| 1回の変換 | p50 8.1ミリ秒、p95 22.0ミリ秒 |
| メモリ（`footprint`） | 54MB |
| 1番目が正解 / 10番目までに正解 | 135件 / 145件（並べ替えモデルを使うと138件 / 145件） |
| ファイル | 単語辞書110MB、連接表981MB、文字モデル24MB、単語モデル14MBと17MB |
| ライブラリ | iOS向けの静的ライブラリ6.5MB（リンク前） |

連接表は必要なところだけが読まれるので、981MBがそのままメモリを使うわけではありません。ただし、iOSの拡張に入れて配るには大きすぎます。使わない品詞の行と列を除く、値を8ビットにする、といった方法で小さくし、上の表の正解数がどう変わるかを比べる必要があります。

## 確かめ方

```sh
cargo xtask test-portable-core macos
cargo xtask test-portable-core ios-simulator
cargo xtask test-portable-core windows
```

小さな辞書をその場で作り、コマンドラインと、同じプロセスで動く`portable-host`の両方が、`Tests/Fixtures/portable-candidates.json`と同じ候補・順番・文節を返すかを調べます。`portable-host`は、入力から確定、学習、保護された欄、取り消し、解放までも確かめます。GitHub Actionsの`Shared core`が、iOSシミュレーターとWindows x64で同じことをします。iOS版とWindows版のリリースが近づくまでは自動では動かないので、共有部分を大きく変えたときに手動で実行してください（`gh workflow run portable-core.yml`）。

### まだ確かめていないこと

- iOSの実機とキーボード拡張での、メモリの上限・起動時間・変換時間。実機向けのライブラリは作れますが、動かしていません。
- 本物の辞書を使った、WindowsとiOSでの速さとメモリ。
- Windows ARM64。ビルドの設定も用意していません。
- TSFのDLLとワーカーの通信。上に書いたのは方針です。
