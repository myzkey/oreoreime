# OreoreIME

macOS向けの日本語入力メソッドです。ローマ字入力、候補表示、候補の固定・除外、ユーザ辞書、任意の履歴学習を備えています。変換処理は独自のRustエンジンで実装しています。

macOS 15以降、Swift 6.1以降、Rust、Python 3.11以降が必要です。現状は開発者向けです。変換品質の改善を継続しており、一般的な入力メソッドと同等の精度はまだ保証していません。

## 構成

- `Apps/`：入力メソッド本体。
- `Packages/IMECore/`：入力状態、候補制御、設定、SQLite保存。
- `Packages/CorpusIME/`：Rustによる辞書探索と接続コスト計算。`Python/`に独自の文字言語モデルと順位付け処理。
- `Data/`：データ出典・ハッシュ、現行の順位設定、標準除外リストの3ファイル。
- `Tests/`：入力・保存・辞書構築・変換品質のテスト。正解データを学習には使いません。
- `Licenses/`：実際に使用するコード・データの利用条件。

## ビルド

まず公開元からNWJCの表層頻度と公式UniDicを取得し、自前形式の辞書を作ります。ダウンロードは約770MBあり、展開・構築には追加のディスク容量が必要です。取得物はSHA-256で検証します。

```sh
python3 Scripts/prepare-engine-data.py
Scripts/build.sh --lattice
Scripts/install.sh --lattice
```

`--lattice`はRustによる辞書探索のみを使います。ニューラル順位付けを含む構成とは精度が異なります。インストール後はmacOSの入力ソース設定からOreoreIMEを追加してください。

学習済みの自前モデル・補助言語モデルをローカルに用意している場合は、`Data/engine-profile.json`の配置に合わせ、MLX・NumPy・fugashiを含むPython仮想環境を`build/data/wiki-tools/`へ作成してから`Scripts/build.sh`を実行します。モデル本体は配布していません。全補助モデルの再学習を一括実行する手順はまだ整備していません。

ビルドしたアプリは、構築したローカル辞書・モデルとPython環境を参照します。`build/data/`を削除・移動すると変換できなくなります。生成したアプリを別のMacへコピーする配布形態には対応していません。

削除は`Scripts/uninstall.sh`、入力ソースの状態確認は`swift Scripts/input-source.swift status`で行えます。

## 設定

メニューバーの設定から、候補の除外・固定、ユーザ辞書、ショートカットを管理できます。[Appleユーザ辞書の取り込み](docs/apple-dictionary-import.md)にも対応しています。

学習は初期状態でオフです。許可したアプリで確定した読み・表記・回数だけを保存します。「学習履歴」から検索・並べ替え・削除できます。履歴とユーザ辞書はローカルのSQLiteに保存し、Gitには含めません。

`？`は全角で入力します。Shiftを押しながら入力した英字はアルファベットとして入力できます。

## 検証

```sh
Scripts/test.sh
# 実辞書・モデルによる検証は別に実行
cargo build --locked --release --manifest-path Packages/CorpusIME/Cargo.toml
python3 Scripts/configure-engine.py --lattice  # モデル利用時は --lattice を省略
export OREOREIME_ENGINE_CONFIG="$PWD/build/engine/EngineRuntime.json"
Scripts/test.sh --engine
```

通常のテストはネットワーク上のコーパスやモデルを必要としません。実変換テストでは30件の契約チェックと145件の固定正解を測定します。品質結果は`build/qa/quality-*.json`へ保存されます。これは測定であり、既存結果との比較合格を意味しません。

同じ正解データで改善前後を比較する場合は、記録した結果を明示して実行します。全体・カテゴリ別の精度低下と、以前成功した例の候補脱落を検出します。出力には新しいパスを指定してください。

```sh
swift run -c release EngineContractTests --quality \
  --corpus Tests/Fixtures/quality-corpus.json \
  --baseline build/qa/quality-before.json --output build/qa/quality-after.json
```

画面の検証は`Scripts/test.sh --ui`です。操作可能なログインセッションが必要です。自動更新はSparkleを使用します。配信設定例は`Configuration/`にあり、署名鍵や個人用設定はGitへ含めません。

## データとライセンス

元データはNWJCの公開表層1-gram、公式UniDic 2025.12、日本語Wikipediaの2023-11-01アーカイブの一部です。NWJCは文章コーパスではなく頻度表です。固定した取得元・ハッシュと用途は[Data/sources.lock.json](Data/sources.lock.json)に記録しています。

ダウンロードした原本は`build/data/raw/`、生成辞書とモデルは`build/data/engine/`に置きます。原本、生成物、学習済みモデル、入力履歴はすべてGit管理外です。Wikipediaの追加取得は`python3 Scripts/prepare-engine-data.py --wikipedia --download-only`で行えます。

独自コードは[MIT](LICENSE)です。第三者のコードとデータには、それぞれの条件が適用されます。[利用条件と帰属](Licenses/README.md)を参照してください。
