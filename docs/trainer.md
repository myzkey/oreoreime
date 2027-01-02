# Rustで小さなモデルを学習する

- 状態: 土台、v1の妥当性判定の再現、[新しい妥当性の判定](validity-next.md)と[好み](preference.md)の学習まで（[#140](https://github.com/myzkey/oreoreime/issues/140)）
- 関連: [壊れた候補を後ろへ回す](candidate-validity.md)、[判定の誤りの分析](validity-analysis.md)、[Rustで動かす妥当性の判定](rust-validity.md)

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
| `softmax.rs` | 同じ読みの候補の中でどれが先かを学ぶ。前にあった`train_v2_ranking.py`の好みと同じ計算もできる |
| `calibration.rs` | 点数を確率に直す（Plattの方法） |
| `folds.rs` | 交差検証。同じ家族（同じ入力や同じ文から作ったもの）は、学ぶ側と測る側に分かれない |
| `measure.rs` | AUC、読みの長さごとの割合 |
| `stats` | Wilsonの区間、家族単位のbootstrap。品質を測る道具の`Packages/IMEQuality/src/stats.rs`をそのまま使う |
| `manifest.rs` | データ、設定、コードのハッシュ |
| `character-model` | 変換の候補を採点する文字のモデルの学習。[文字のモデルをRustで学習する](character-model-trainer.md) |

- 勾配は手で書いています。損失の傾きを数値で測ったものと、差が1e-8以内であることをテストしています。
- 1つのスレッドで計算し、乱数は種から作ります。同じデータ・設定・コードなら、同じ結果になります。
- 特徴量は、変換で使うものと同じRustのコード（`src/validity/features.rs`）から作ります。学習用に別の実装は持ちません。

## v1の重みの再現

```sh
cargo build --release --manifest-path Packages/CorpusIME/Cargo.toml
Packages/target/release/oreoreime-corpus validity-lexicon \
  --vocabulary build/data/engine/dictionary/vocabulary.json \
  --word-model build/data/engine/everyday/word/wordlm.bin \
  --output build/validity/lexicon.bin

cargo build --release --manifest-path Packages/Trainer/Cargo.toml
Packages/target/release/oreoreime-trainer validity-v1 \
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
| `texts` | Tatoebaの学習側と、モデルの学習に使っていないWikipediaの記事から文を選び、読みを付ける。`--for pieces`で、英字の略語や定着したまぜ書きを含む文も選ぶ（[#137](validity-next.md#切れ端の根拠と英字の略語で学習し直した結果2027-01-02開発用)） |
| `lists` | 読みごとに、判定の前までの候補の一覧と費用を作る。探索が時間のほとんどを占めるので、1度作って使い回す |
| `lexicon` | 1回しか出ない語の並びを除いた表を作る。表の元になった文で学習するときに使う |
| `validity-next` | 学習する。`--compare yes`で、モデルの大きさと特徴の種類ごとの比較を出す。`--pieces`で、語の途中で字の種類が切り替わる候補のうち、正解でもラベルもないものを書き出す。`--words`と`--content`で語のモデルの費用（`d_local_*`）を作る。`--homophones`と`--latin`で、正解と同じ読みの語を替えた候補と、英字のそばを変えた候補のうち、ラベルのないものを書き出す |
| `validity-compare` | v1の判定と比べ、しきい値を選ぶ |

- 候補の一覧は、変換と同じRustのコード（`development::Converter`）で作ります。
- `lists`と`validity-compare`は、名前に`holdout`などが入ったファイルを開きません。`"split": "holdout"`の行も読み飛ばします。
- 文を選ぶ決まりと読みの付け方は、`Packages/IMEQuality`のファイルをそのまま使います。

## 好みの学習

[好み](preference.md)も、同じ道具で作ります。

| コマンド | すること |
| --- | --- |
| `texts --for preference` | 文に加えて、短い句と、数で始まる句も選ぶ。「3.5」の読みは「3てん5」にする |
| `lists` | 上と同じ。並べ替えた後の費用も書くので、前に作った一覧は使えない |
| `preference` | 交差検証で余白を選んで学習する。`--opponents`で比べる相手、`--cap`で補正の上限を変える |
| `preference-compare` | 好みを使ったときと使わないときを、2つの判定のそれぞれで比べる |

## 並べ替えの重みと、語ごとの費用

| コマンド | すること | 置き換えたもの |
| --- | --- | --- |
| `long-weights` | [長い読みの順位の重み](ranking-weights.md)を学ぶ | `train_ranking.py` |
| `local-costs-sentences` | [語ごとの費用](local-costs.md)の学習用の文を選ぶ | `train_local_costs.py sentences` |
| `local-costs-pools` | 文ごとに、探索が出す候補とその費用を集める | 同`pools` |
| `local-costs-fit` | 補正を学び、設定を選び、表を書く | 同`fit` |

候補は、変換と同じ探索と文字モデル（`development::Search`）から作ります。文の読み方、許す書き換え、乱数は`Packages/IMEQuality`のものをライブラリとして使います。

### Pythonとの比較

許す差は、比べる前に決めてコミットしました。文字モデルの費用は、PythonではMLX（GPU）、RustではCPUで計算するので、最後の桁までは一致しません。

| 比べるもの | 許す差 | 結果 |
| --- | --- | --- |
| `local-costs-sentences`の出力（全部の文と、500文だけの2回） | 1バイトも違わない | 同じ |
| `local-costs-pools`の候補、語、正解の印（学習用3,000文と開発用1,500文、候補575,869件） | なし | 同じ |
| 同、候補の費用 | 0.002 | 最大0.0001 |
| 同、候補の順 | 費用の差が0.004以下の候補どうしの入れ替わりだけ | 4,500文のうち8文で入れ替わり。費用の差は最大でも0.0002 |
| `local-costs-fit`に同じ候補を渡したときの、設定ごとの1位の数、選んだ設定（32通り） | なし | 同じ |
| 同、補正（1,000語） | 小数3桁の最後の1つ分（0.001） | 同じ |
| `long-weights`の重み（開発用1,500文） | 0.001 | 同じ |
| 同、1位の数（前、交差検証の後） | 1文 | 同じ（1,062、1,068） |

- `local-costs-fit`に、それぞれが集めた候補を渡すと、32通りのうち3通りで補正する語が1語違い、選んだ表では1語の補正が0.001違いました。1位の数は、どの設定でも同じです。
- 確認用の文は開いていません。`local-costs-sentences`の比較では、作った組を確認用の文の代わりに渡しました。
- 時間は、学習用3,000文の候補を集めるのが83秒から46秒（4つ同時）、32通りの学習が144秒から46秒、`long-weights`が54秒から82秒です。`long-weights`が遅くなったのは、文字モデルをGPUでなくCPUの1スレッドで計算するからです。
- CIでは、作った数でPythonが学んだ結果（`Tests/Fixtures/trainer/ranking.json`）と、差が1e-9以内になることを確かめます。

Pythonと違うところ: すでにあるファイルを上書きしません。確認用の組（`Data/quality/dataset-uses.json`）を学習や候補集めに渡すと断ります。`fit`の一覧の値はコンマで区切ります。温度が低すぎて正解の割合が0になるときは、表を書かずにエラーで終わります。

## エンジンのデータの準備

辞書と、日常の文を足したモデルも、Pythonを使わずに作ります。

```sh
cargo xtask prepare-engine-data          # 取得して辞書を作り、語の頻度まで
cargo xtask prepare-dictionary --output 新しいフォルダー [--seed-vocabulary vocabulary.json]
cargo build --release --manifest-path Packages/Trainer/Cargo.toml
Packages/target/release/oreoreime-trainer everyday-models   # build/data/engine/everyday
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

`orthography.py`は、Pythonの変換の本体（`worker.py`）と一緒に消しました。同じ処理はRustの`src/arrange/spelling.rs`にあります（[#134](https://github.com/myzkey/oreoreime/issues/134)）。

## 記録

`--output`で書くモデルには、学習データ、語彙表、形態素の辞書の目録のハッシュと、設定、コードのハッシュが入ります。フォルダーの場所は入りません。すでにあるファイルは上書きしません。

コードのハッシュは、この道具と、特徴量を作るRustのファイルから計算します。ファイルを足したのに一覧に入れ忘れると、テストが失敗します。

## Pythonの学習プログラム

すべてRustに移し、Pythonの学習プログラムは消しました。語の頻度は`cargo xtask generate-word-frequency`、文字のモデルは`character-model`（[詳しく](character-model-trainer.md)）で作ります。
