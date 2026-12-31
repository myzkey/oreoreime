# 文字のモデルをRustで学習する

- 状態: 学習の道具まで。使うモデルは変えていません（[#140](https://github.com/myzkey/oreoreime/issues/140)）
- 関連: [Rustで小さなモデルを学習する](trainer.md)、[Transformerの学習を試した記録](transformer-training-trial.md)

変換の候補を採点する文字のモデル（`build/data/engine/neural`）を、Pythonを使わずに学習します。これまでは`Packages/CorpusIME/Python/train.py`と`model.py`がMLXで学習していました。

```sh
cargo build --release --manifest-path Packages/Trainer/Cargo.toml
nice -n 10 Packages/Trainer/target/release/oreoreime-trainer character-model \
  --data build/data/corpus-neural-data-v5 --output build/character-model \
  --steps 24000 --batch-size 64 --checkpoint-every 2000 --threads 8
```

- `--output`は、まだないフォルダにします。あると止まります。
- 既定は`train.py`と同じで、24,000歩、1回32行、1,000歩ごとに記録です。今のモデルは64行・2,000歩ごとで学習したので、比べるときはそれに合わせます。
- `--threads`は計算に使うスレッドの数です。Accelerateの行列の積にも同じ数を渡します。

## train.pyと同じところ

| 項目 | 内容 |
| --- | --- |
| 形 | 文字8,192種、幅192、4層、6つの頭、中間512、位置128。3,368,640個の数 |
| 計算 | 文字と位置の埋め込み、RMSNorm、未来を見ない注意、SwiGLU、出力は文字の埋め込みと共有 |
| 損失 | 次の文字の交差エントロピー。0（詰め物）は数えない |
| 最適化 | AdamW（率0.001、0.9と0.95、減衰0.01、偏りの補正なし）。MLXの既定と同じ |
| 勾配 | 全体の長さを1までに縮める |
| 率の変え方 | 200歩かけて上げ、そのあとコサインで10分の1まで下げる |
| 行の選び方 | numpyの`default_rng(20261228)`と同じ数を出す（`pcg.rs`）。どの歩でも`train.py`と同じ行を学ぶ |
| 検証 | `validation.u16`の最初の640行を、1回の行数ずつ測った平均 |
| 書くもの | `config.json`、`characters.json`、`Licenses`、記録ごとの重み、`best.safetensors`、`history.json`、`manifest.json`（版6） |

## 違うところ

- 最初の重みは、MLXの乱数を再現できないので、SplitMix64で引きます。分布はMLXと同じです（埋め込みは標準偏差1/√192の正規分布、線形の層は±1/√入力数の一様分布、正規化は1）。
- 計算はCPUです。MLXはGPUで計算します。
- `manifest.json`の`tools`は`{"oreoreime-trainer": 版, "blas": "Accelerate"}`です。`configuration`に`threads`が増えます。`peak_bytes`は書きません。`trainer_sha256`はTrainerのコード全体のハッシュ、`model_source_sha256`は`character_model.rs`のハッシュです。
- 今のデータの`manifest.json`には`external_engine_assets_used`がなく、`azookey_data_used: false`があります。そのため`train.py`は今のデータで`KeyError`になって止まります。この道具は、2つのどちらかがあってfalseで、trueのものがないことを確かめます。
- 書いた`manifest.json`の`artifacts`には、`sha256`と`bytes`を書きます。

書いたモデルは、`src/inference`もPythonの`scorer.py`も、そのまま読めます。版を上げる必要はありません。1,000歩のモデルで、3つの文の点数は次のとおりでした。

| 文 | `src/inference` | `scorer.py` |
| --- | --- | --- |
| 今日は良い天気です | 51.593254 | 51.593262 |
| きょうはいいてんきです | 51.574535 | 51.574547 |
| 東京都 | 11.203176 | 11.203180 |

## 試験

| 確かめること | どこで |
| --- | --- |
| すべての数の勾配が、差分で求めた値と合う（f64、小さな形） | `character_model.rs` |
| RMSNorm、SwiGLU、注意、線形の層の、戻る計算の1つずつ | `character_model.rs` |
| 後ろの文字が前の損失を変えない。詰め物を数えない | `character_model.rs` |
| スレッドの数で結果が1ビットも変わらない | `character_model.rs` |
| numpyと同じ乱数 | `pcg.rs` |
| AdamW、勾配の切り詰め、率、時刻の書き方 | `character.rs` |
| 作ったデータで学習し、`src/inference`が同じ点数で読む。2回学習して同じバイト列 | `character.rs` |
| 独立でないデータ、壊れたデータ、文字の数の違うデータを断る | `character.rs` |

## 同じ結果になるか

同じ種なら、同じバイト列になります。100歩のあとの重みは、1スレッドでも4スレッドでも8スレッドでも同じでした（`c00a2e3c…`）。Accelerateの積を複数のスレッドで計算しても変わりませんでした。ただし、これはAppleが約束していることではありません。確かめた結果です。

MLXは、同じ種で2回学習しても同じになりません。1,000歩のあとの検証の損失は3.951057195663452と3.951057243347168で、重みのハッシュも違いました。

## 速さ

1回64行で、1歩およそ0.18秒です（4スレッドでも8スレッドでもほぼ同じ。1スレッドでは0.31秒）。24,000歩でおよそ72分です。MLXはGPUで1歩0.054秒でした。

## 悪くないと言える条件

全体の学習の前に決めて、`Data/quality/character-model-acceptance.json`に書きました。

- 検証の損失: 同じ640行で、今のモデル（2.97188）より0.02までの上なら良しとします。最初の重みを同じにできないためです。MLXは自分と比べても5e-8ずれます。それを除くと、違いの元は最初の重みです。1,000歩の時点では、同じ行と同じ順で、Rustが3.9470、`train.py`が3.9511でした。0.02はその5倍で、パープレキシティでは0.7%です。
- 変換: Rustのworkerで、今のモデルと新しいモデルを比べます（`cargo xtask compare-engines`、候補は100まで）。組は、benchmark-v1の確認用でない行、`sentences/development.json`、`datasets/development.json`です。確認用の組は使いません。組ごとに、1番目・8番目まで・100番目までの正解の数が、今のモデルより、それぞれ0.5点・0.5点・0.2点を超えて少なくならないこととします（件数に掛けて切り捨て）。`v2-adoption.json`で、変換が変わる変更に使った幅と同じです。Rustのworkerの「どの組でも少なくない」は、どの一覧も変えないはずの移し替えのための条件でした。最初の重みが違うモデルは、偶然でどちらにも少し動きます。

## 結果

全体の学習のあとに書きます。
