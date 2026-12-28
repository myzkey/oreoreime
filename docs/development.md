# 開発者向けドキュメント

OreoreIMEの開発環境、データ準備、ビルドと検証の手順です。機能・仕様は[README](../README.md)を参照してください。以下のコマンドはリポジトリのルートで実行します。

## 必要な環境

- macOS 15以降。
- Swift 6.1以降を含むXcodeの開発環境。
- RustとCargo。CIではRust 1.91.0とrustfmt・Clippyを使用します。
- Python 3.11以降。辞書構築と補助ツールで使用します。

ニューラル順位付けには、MLX・NumPy・fugashiを利用できるPython環境と、自前の学習済みモデルが別途必要です。辞書探索のみの構成では、これらは不要です。

## ディレクトリ構成

| パス | 内容 |
| --- | --- |
| `Apps/` | macOS入力メソッド本体 |
| `Packages/IMECore/` | 入力状態、候補制御、設定、SQLite保存 |
| `Packages/CorpusIME/` | Rustによる辞書探索。`Python/`には辞書構築、文字言語モデル、順位付け処理 |
| `Data/` | データ出典とハッシュ、現行エンジンの設定、標準候補除外リスト |
| `Scripts/` | データ準備、ビルド、インストール、検証などの実行手順 |
| `Tests/` | 入力・保存・辞書構築・変換品質のテストと固定正解データ |
| `Configuration/` | 自動更新の設定例 |
| `Licenses/` | 使用するコード・データの利用条件と帰属 |
| `build/` | ローカルの原本、生成物、アプリ、検証結果。Git管理外 |

## データの準備

取得元・固定版・SHA-256・用途は[Data/sources.lock.json](../Data/sources.lock.json)に記録しています。辞書の構築には、NWJCの公開表層頻度と公式UniDicを使います。

```sh
python3 Scripts/prepare-engine-data.py
```

ダウンロードは約770MBあり、展開・構築には追加のディスク容量が必要です。取得物はサイズとSHA-256で検証します。既存の生成辞書は上書きしないため、再構築する場合は先に別の場所へ移してください。

| 保存先 | 内容 |
| --- | --- |
| `build/data/raw/` | ダウンロードした原本 |
| `build/data/engine/dictionary/` | 自前形式に変換した辞書 |
| `build/data/engine/` | 辞書と、ローカルに用意した各モデル |
| `build/engine/` | ローカルの絶対パスを解決した実行設定 |
| `build/qa/` | テスト結果・精度測定結果 |

Wikipediaの学習用文章も取得する場合は、次を実行します。このコマンドは取得とハッシュ検証のみを行います。

```sh
python3 Scripts/prepare-engine-data.py --wikipedia --download-only
```

原本・生成辞書・学習済みモデル・入力履歴はGit管理外です。データの加工・配布には、独自コードのMITとは別に[各データの利用条件](../Licenses/README.md)が適用されます。

## ビルドとインストール

### 辞書探索のみの構成

データを準備したあと、Rustによる辞書探索を使うアプリをビルドします。

```sh
Scripts/build.sh --lattice
```

生成先は`build/OreoreIME.app`です。インストールする場合は次を実行します。インストール処理でもビルドを実行します。

```sh
Scripts/install.sh --lattice
```

インストール後、macOSの「システム設定 → キーボード → テキスト入力」からOreoreIMEを入力ソースへ追加します。状態確認とアンインストールは次のコマンドで行えます。

```sh
swift Scripts/input-source.swift status
Scripts/uninstall.sh
```

### ニューラル順位付けを含む構成

[Data/engine-profile.json](../Data/engine-profile.json)で指定した配置に、自前の学習済みモデルと補助言語モデルを用意します。MLX・NumPy・fugashiを含むPython仮想環境を`build/data/wiki-tools/`に置き、`--lattice`を付けずにビルドします。

```sh
Scripts/build.sh
```

モデル本体は配布していません。全補助モデルの再学習を一括実行する手順はまだ整備していません。辞書探索のみの構成とニューラル順位付けを含む構成では、精度を分けて測定してください。

生成したアプリはローカルの辞書・モデルを参照し、ニューラル構成ではPython環境も参照します。`build/data/`を削除・移動すると変換できなくなります。アプリだけを別のMacへコピーする配布形態には対応していません。

## テストと精度検証

### コードと契約のテスト

```sh
Scripts/test.sh
```

アーキテクチャ、標準除外リストの生成結果、Pythonの辞書構築、Rustの整形・Clippy・テスト、Swiftのコアテストを実行します。コーパスやモデルのダウンロードは不要です。MLXがない環境ではニューラルモデルのテストはスキップします。

### 実辞書による変換

```sh
cargo build --locked --release --manifest-path Packages/CorpusIME/Cargo.toml
python3 Scripts/configure-engine.py --lattice
export OREOREIME_ENGINE_CONFIG="$PWD/build/engine/EngineRuntime.json"
Scripts/test.sh --engine
```

ニューラル順位付けを検証するときは、実行設定の生成で`--lattice`を省略します。

実変換テストは30件の契約チェックと145件の固定正解を測定します。品質結果は`build/qa/quality-*.json`へ保存します。固定正解は採点用であり、学習には使いません。新しい結果の記録だけでは、過去の結果に対する回帰検証にはなりません。

改善前の結果を保存し、同じ正解データで比較する場合は次を実行します。`--baseline`には実際に保存した結果のパスを指定してください。

```sh
swift run -c release EngineContractTests --quality \
  --corpus Tests/Fixtures/quality-corpus.json \
  --baseline build/qa/quality-before.json \
  --output build/qa/quality-after.json
```

全体・カテゴリ別の精度低下と、以前上位10候補・100候補に入っていた正解の脱落を検出します。入力ファイルと基準結果を保護するため、出力には別のパスを指定します。

### 画面とアプリの検証

```sh
Scripts/test.sh --ui
swift Scripts/test-bundle.swift build/OreoreIME.app
```

画面の検証には、操作可能なログインセッションが必要です。候補パネルと設定画面を検査します。アプリの検証では、入力ソースのメタデータ、同梱リソース、署名、コントローラと更新フレームワークの読み込みを確認します。

Appleユーザ辞書の取り込みは、合成データによるコアテストと、明暗両方の設定画面で検証します。

```sh
swift test -c release --filter AppleDictionaryImportTests
Scripts/test-settings-ui.sh
```

取り込み確認、対象外の理由、キャンセル、保存、重複、エラーとロールバックを検査します。OSのファイル選択パネルの操作、利用者の実辞書、iPhoneとの同期は、この自動テストの対象には含みません。

## 標準候補除外リストの変更

[Data/default-candidate-exclusions.tsv](../Data/default-candidate-exclusions.tsv)を編集し、Swiftの定義を再生成します。

```sh
python3 Scripts/generate-default-exclusions.py
Scripts/test.sh
```

原則として読み・表記の完全一致で追加し、理由と出典を記録します。既存の正解表記や引用、ユーザ辞書による明示的な登録を消さないこともコアテストで検証します。

## 自動更新

自動更新にはSparkleを使用します。設定例は[Configuration/Updates.example.json](../Configuration/Updates.example.json)です。ローカル設定は`Configuration/Updates.local.json`へ置き、配信URLと公開鍵ファイルを指定します。`UPDATE_FEED_URL`と`UPDATE_PUBLIC_KEY_FILE`でも指定できます。

通常のローカルビルドはアドホック署名で、自動更新は無効です。配布用ビルドではDeveloper IDの署名設定が必要です。署名鍵・個人用設定はGitに含めません。

```sh
python3 Scripts/test-update-packaging.py
```

この検証では、更新設定と署名の検証、不正な設定・改変された配布物の拒否を確認します。実際の配信公開やSparkle経由での更新完了を保証するものではありません。
