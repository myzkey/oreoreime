# Rustで小さなモデルを学習する

- 状態: 土台、v1の妥当性判定の再現、[新しい妥当性の判定](validity-next.md)と[好み](preference.md)の学習まで（[#140](https://github.com/myzkey/oreoreime/issues/140)）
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
| `softmax.rs` | 同じ読みの候補の中でどれが先かを学ぶ。前にあった`train_v2_ranking.py`の好みと同じ計算もできる |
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

## 好みの学習

[好み](preference.md)も、同じ道具で作ります。

| コマンド | すること |
| --- | --- |
| `texts --for preference` | 文に加えて、短い句と、数で始まる句も選ぶ。「3.5」の読みは「3てん5」にする |
| `lists` | 上と同じ。並べ替えた後の費用も書くので、前に作った一覧は使えない |
| `preference` | 交差検証で余白を選んで学習する。`--opponents`で比べる相手、`--cap`で補正の上限を変える |
| `preference-compare` | 好みを使ったときと使わないときを、2つの判定のそれぞれで比べる |

## 記録

`--output`で書くモデルには、学習データ、語彙表、形態素の辞書の目録のハッシュと、設定、コードのハッシュが入ります。フォルダーの場所は入りません。すでにあるファイルは上書きしません。

コードのハッシュは、この道具と、特徴量を作るRustのファイルから計算します。ファイルを足したのに一覧に入れ忘れると、テストが失敗します。

## まだしていないこと

- 語ごとの費用、語の頻度、文字モデルの学習。Pythonの学習プログラムは、置き換えが終わるまで残します。
