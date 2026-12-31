# Rustで小さなモデルを学習する

- 状態: 土台、v1の妥当性判定の再現、[新しい妥当性の判定](validity-next.md)の学習まで（[#140](https://github.com/myzkey/oreoreime/issues/140)）
- 関連: [壊れた候補を後ろへ回す](candidate-validity.md)、[判定の誤りの分析](v2-validity-analysis.md)、[Rustで動かす妥当性の判定](rust-validity.md)

候補の判定や並べ替えに使う小さなモデルを学習する道具です。`Packages/Trainer`にあり、開発だけに使います。アプリには入らず、アプリからこの道具を呼ぶこともありません。

## 結論

- `train_validity.py`と同じデータを学習すると、`Data/candidate-validity.json`の重みと小数6桁まで同じになりました。違いは0件です。
- 学習データ1,956件の疑わしさの差は、最大1.2e-6でした。
- 学習にかかる時間は1秒弱です。
- 新しいcrateはありません。使う外のcrateは`serde_json`と`unicode-normalization`だけです。

## できること

| 部品 | 内容 |
| --- | --- |
| `logistic.rs` | ロジスティック回帰。`train_validity.py`と同じ決まり |
| `layer.rs` | tanhの隠れ層を1つ持つモデル。Adamで学ぶ |
| `calibration.rs` | 点数を確率に直す（Plattの方法） |
| `folds.rs` | 交差検証。同じ家族（同じ入力や同じ文から作ったもの）は、学ぶ側と測る側に分かれない |
| `measure.rs` | AUC、読みの長さごとの割合 |
| `stats` | Wilsonの区間、家族単位のbootstrap。品質を測る道具の`Packages/IMEQuality/src/stats.rs`をそのまま使う |
| `manifest.rs` | データ、設定、コードのハッシュ |

- 勾配は手で書いています。損失の傾きを数値で測ったものと、差が1e-8以内であることをテストしています。
- 1つのスレッドで計算し、乱数は種から作ります。同じデータ・設定・コードなら、同じ結果になります。
- 特徴量は、変換で使うものと同じRustのコード（`src/validity/features.rs`）から作ります。学習用に別の実装は持ちません。

## v1の重みの再現

```sh
cargo build --release --manifest-path Packages/CorpusIME/Cargo.toml
Packages/CorpusIME/target/release/oreoreime-corpus validity-lexicon \
  --vocabulary build/data/engine/dictionary/vocabulary.json \
  --word-model build/data/engine/everyday/word/wordlm.bin \
  --output build/validity/lexicon.bin

cargo build --release --manifest-path Packages/Trainer/Cargo.toml
Packages/Trainer/target/release/oreoreime-trainer validity-v1 \
  --labels build/quality/validity/train-v1.tsv \
  --dictionary build/data/engine/orthography --lexicon build/validity/lexicon.bin \
  --against Data/candidate-validity.json
```

許す差は、比べる前にコミットしました。

| 数 | 許す差 | 結果 |
| --- | ---: | ---: |
| 重み、切片、平均、標準偏差（小数6桁で保存した値） | 1.5e-6 | 0 |
| 学習データの疑わしさ | 2e-5 | 1.2e-6 |

- 許す差を超えると、失敗で終わります。
- 学習データはGitに入れていないので、CIでは比べません。CIでは、作った40件の数で、Pythonの`fit`と差が1e-12以内になることを確かめます（`Tests/Fixtures/trainer/logistic.json`）。

## 新しい判定の学習

[新しい妥当性の判定](validity-next.md)は、次の順で作ります。文とラベルはGitに入れていません。

| コマンド | すること |
| --- | --- |
| `texts` | Tatoebaの学習側と、モデルの学習に使っていないWikipediaの記事から文を選び、読みを付ける |
| `lists` | 読みごとに、判定の前までの候補の一覧と費用を作る。探索が時間のほとんどを占めるので、1度作って使い回す |
| `lexicon` | 1回しか出ない語の並びを除いた表を作る。表の元になった文で学習するときに使う |
| `validity-next` | 学習する。`--compare yes`で、モデルの大きさと特徴の種類ごとの比較を出す |
| `validity-compare` | v1の判定と比べ、しきい値を選ぶ |

- 候補の一覧は、変換と同じRustのコード（`development::Converter`）で作ります。
- `lists`と`validity-compare`は、名前に`holdout`などが入ったファイルを開きません。`"split": "holdout"`の行も読み飛ばします。
- 文を選ぶ決まりと読みの付け方は、`Packages/IMEQuality`のファイルをそのまま使います。

## エンジンのデータの準備

辞書と、日常の文を足したモデルも、Pythonを使わずに作ります。

```sh
cargo xtask prepare-engine-data          # 取得して辞書を作り、語の頻度まで
cargo xtask prepare-dictionary --output 新しいフォルダー [--seed-vocabulary vocabulary.json]
cargo build --release --manifest-path Packages/Trainer/Cargo.toml
Packages/Trainer/target/release/oreoreime-trainer everyday-models   # build/data/engine/everyday
```

| コマンド | 置き換えたもの | 使うもの |
| --- | --- | --- |
| `cargo xtask prepare-dictionary` | `prepare_dictionary.py` | macOSのSQLiteとunzip。CSVの分け方はエンジンの`morphology/features.rs` |
| `oreoreime-trainer everyday-models` | `add_sentences.py` | エンジンの形態素解析（`morphology`）とmacOSのbzip2。外す文の決め方は`texts`と同じ |

`everyday-models`は、リポジトリの一番上で動かします。どちらも、すでにあるフォルダーには書きません。書き終わるまでは`.part`の付いた名前で書き、終わってから名前を変えます。

同じ入力から作ったものを、Pythonの版と比べました。

| 出力 | 結果 |
| --- | --- |
| `everyday`の`wordlm.bin`（2つ）、`context.bin`、`Licenses` | 1バイトも違わない。今の`build/data/engine/everyday`とも同じ |
| `everyday`の`manifest.json` | `builder_sha256`だけ違う |
| 辞書の`matrix.bin`、`vocabulary.json`、`content-lefts.json`、`number-grammar.json`、`Licenses` | 1バイトも違わない |
| 辞書の`lexicon.sqlite3` | 1,070,911行、表の定義、`metadata`がすべて同じ。ファイルのバイトは違う |
| 辞書の`manifest.json` | `builder_sha256`と`lexicon.sqlite3`のハッシュが違う。`artifacts`の並びは名前順になる |

- `lexicon.sqlite3`のバイトが違うのは、SQLiteの版が違うためです。Python（Homebrew）は3.53.2、macOSのものは3.54.0です。SQLiteは自分の版をファイルの先頭に書き、ページの詰め方も少し違います。エンジンが読む中身は同じです。
- Pythonの版は、`artifacts`をフォルダーを読んだ順に書いていました。この順は決まっていません。
- `builder_sha256`は、Rustのソースのハッシュです。
- 時間: 辞書はPythonが15秒、Rustが16秒です。`everyday`は21秒から8秒になりました。
- 失敗するとき（出力がすでにある、アーカイブがない、ハッシュが違う、辞書の文脈番号が行列の外）も、どちらも終了コード1で止まります。
- `prepare-dictionary`は、標準出力に数をJSONで書きます。Pythonの版はPythonの辞書の形で書いていました。

`orthography.py`はまだ消せません。Pythonの変換の本体（`worker.py`）だけが使っているためです。同じ処理はRustの`src/arrange/spelling.rs`にあります。Pythonの本体と一緒に消します（[#134](https://github.com/myzkey/oreoreime/issues/134)）。

## 記録

`--output`で書くモデルには、学習データ、語彙表、形態素の辞書の目録のハッシュと、設定、コードのハッシュが入ります。フォルダーの場所は入りません。すでにあるファイルは上書きしません。

コードのハッシュは、この道具と、特徴量を作るRustのファイルから計算します。ファイルを足したのに一覧に入れ忘れると、テストが失敗します。

## まだしていないこと

- 好み、語ごとの費用、語の頻度、文字モデルの学習。Pythonの学習プログラムは、置き換えが終わるまで残します。
