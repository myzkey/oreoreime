# 依存するものの管理

OreoreIMEが外から取り入れているものと、その確かめ方です。確認は`cargo xtask supply-chain`にまとめています。`cargo xtask`は開発用のRustのコマンド（`Tools/xtask`）で、リポジトリの一番上で実行します。アプリには入りません。ほかにできることは`cargo xtask help`で分かります。

## 何を、どこで固定しているか

| もの | 固定している場所 | 内容 |
| --- | --- | --- |
| Rustのライブラリ | `Packages/Cargo.lock`。エンジン（`oreoreime-corpus`）と、品質を測る道具（`oreoreime-quality`）、学習の道具（`oreoreime-trainer`）の1つのワークスペース | バージョンとSHA-256。SBOMとアプリのライセンスの一覧には、エンジンが使うものだけを載せます。品質を測る道具は、SQLite、zlib、bzip2を、macOSに入っているものを使います |
| 開発用のコマンドのRustのライブラリ | `Tools/xtask/Cargo.lock` | 同じ。アプリに入らないので、SBOMには載せません |
| Sparkle | `Package.resolved` | コミット。配布ファイルのハッシュは、そのコミットの`Package.swift`にあります |
| 元データ | `Data/sources.lock.json` | URL、版、SHA-256、ライセンス、用途 |
| アプリが使う辞書とモデル | `Data/engine-assets.lock.json` | 大きさとSHA-256。1つのファイルのモデルは、エンジンが隣で読む`manifest.json`も |
| GitHub Actions | `.github/workflows` | コミット |
| cargo-shear | `Scripts/test.sh`と`.github/workflows/ci.yml` | 版（1.9.1）。`--locked`で、その版の`Cargo.lock`のとおりに入れます |

アプリの変換にも学習にも、Pythonのライブラリは要りません（[Rustのworker](rust-worker.md)）。Pythonのworkerと、その`requirements.txt`は消しました。新しい`requirements*.txt`を置くと、`check`が「確かめていない固定のファイル」として失敗します。

## いつ、何を確かめるか

| コマンド | 確かめること | 実行されるとき |
| --- | --- | --- |
| `cargo xtask supply-chain check` | 上の表の固定に漏れがないこと、Rustのライブラリのライセンスが揃っていること、CIの権限 | `Scripts/test.sh`、アプリのビルド、CI |
| `cargo xtask supply-chain audit` | 固定した版に既知の脆弱性がないこと | 毎週月曜と、依存するものを変えるPull Request |
| `cargo xtask supply-chain assets` | 手元の辞書とモデルが、記録と同じこと | アプリのビルド |
| `cargo xtask embed-engine APP --bundle-data` | 配布版のアプリに写した辞書とモデルが、記録と同じこと | `RELEASE_BUILD=1`のビルド |
| `cargo xtask test-update-packaging` | 使い捨ての鍵で、更新の署名と改ざんの検出が働くこと | CI |
| `cargo shear` | どのコードも使っていない依存が、`Packages`のworkspaceと`Tools/xtask`にないこと | `Scripts/test.sh`、CI |
| `cargo xtask check-python-files` | Pythonのファイルがないこと。残っているのは`Tools/xtask/python-files.txt`にあるものだけで、一覧は減るだけ | `Scripts/test.sh`、CI |

`audit`は[OSV](https://osv.dev)に、公開されているパッケージの名前とバージョンだけを送ります。辞書とモデルが記録と違うとき、手元用のビルドは知らせて続け、`RELEASE_BUILD=1`のビルドは止まります。辞書やモデルを作り直したときは、変換の品質を確かめてから`cargo xtask supply-chain assets --record`で記録します。

アプリの`Contents/Resources/SBOM.cdx.json`には、依存するもの、データ、モデル、ビルドに使ったコミットとコンパイラの一覧がCycloneDX形式で入ります。

## 脆弱性が見つかったとき

| 重さ | 対応 |
| --- | --- |
| CRITICAL、HIGH | 直した版へ上げるまで、配布版を出しません |
| MODERATE以下 | 次の配布版までに上げます |
| 影響しないと確かめたもの | `Configuration/audit-exceptions.json`に`id`・`reason`・`until`を書きます |

例外は最長90日です。期限が過ぎるか不要になると、確認が失敗します。

## 依存するものを上げるとき

Dependabotが毎月、更新のPull Requestを作ります。取り込む前に次を確かめます。

1. 変更点とライセンス。Rustは、`Licenses/rust`を消してから`cargo xtask collect-rust-licenses`でライセンスの一覧も作り直します。開発用のコマンドの分は、`Tools/xtask/Licenses`を消してから`--development`を付けて実行します。作り直すまで`check`は失敗します。開発用のRustの道具を増やすときは、`Packages/Cargo.toml`の`members`に足すか、別のCargo.lockを持つなら`Tools/xtask/src/supply_chain/pins.rs`の`DEVELOPMENT_LOCKS`に1行足します。
2. `Scripts/test.sh`。

## 配布版を作るとき

配布用のCIはまだありません。配布版は、鍵を持つMacで作ります。

1. `cargo xtask supply-chain audit`が通ることを確かめます。
2. `RELEASE_BUILD=1`とDeveloper IDの`SIGNING_IDENTITY`を指定して`Scripts/build.sh`を実行します。Hardened Runtimeとタイムスタンプが付きます。アプリは、中にある変換エンジンだけを起動します（[変換エンジンの実行](security.md#変換エンジンの実行)）。
3. Appleの公証を受け、`codesign --verify --strict --deep`と`spctl --assess`で確かめます。
4. 更新のファイルとフィードにSparkleの鍵で署名します。アプリは、署名のない更新とHTTPS以外のフィードを受け付けません。

CIは読み取りの権限だけで動き、秘密の値を使いません。ほかの人のPull Requestもここで動くためです。配布用のCIを作るときは、別のワークフローに分け、承認の要るenvironmentに鍵を置きます。`check`は、今のワークフローに書き込みの権限や秘密の値が加わると失敗します。例外は、紹介ページ（`site/`）を公開する`pages.yml`だけです。mainに入ったものだけで動き、GitHub Pagesへの公開に要る`pages`と`id-token`のほかは書き込めません。

## 更新の署名の鍵

- 鍵は`Scripts/create-update-key.swift`で作り、リポジトリの外に、本人だけが読める権限で置きます。
- **替えるとき**: 新しい公開鍵を入れたアプリを、古い鍵で署名して配ります。行き渡ってから、新しい鍵だけに切り替えます。
- **漏れたとき**: 古い鍵で署名したものは信用できません。配布を止め、Security Advisoryで知らせ、Developer IDで署名した新しいアプリを手で入れ直してもらいます。
- **なくしたとき**: 更新は配れなくなるので、同じく手で入れ直してもらいます。

## まだないもの

- WindowsとiOSの配布版の署名と検証。配布の形が決まってから作ります。
- 同じ入力から同じアプリができることの確認と、ビルドの由来の証明。
- 辞書とモデルが記録と同じかを、アプリが使うときに確かめること。記録（`Data/engine-assets.lock.json`）と比べるのは、今はビルドのときだけです。エンジンは読み込むとき、文字のモデル、形態素解析、妥当性の判定のファイルを、それぞれの`manifest.json`や中に書いたSHA-256と比べます。ただ、これは記録との比較ではありません。
- 配布版を作って確かめるCI。
