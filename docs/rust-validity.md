# Rustで動かす妥当性の判定

- 状態: [Rustのworker](rust-worker.md)を選んだときだけ使います。既定のPythonのworkerは、今までどおり`validity.py`を使います
- 関連: #133（この文書）、#130（親）、[壊れた候補を後ろへ回す](candidate-validity.md)、[Rustで動かす形態素解析](rust-morphology.md)

v1の既定で使っている`validity.py`と同じ答えを返す判定を、`Packages/CorpusIME/src/validity/`に作りました。特徴量、重み、しきい値は変えていません。

## 結論

- 開発用と学習用の文の候補の列21,500件と、作った列7,104件で、判定した候補、並び、`doubted`がすべて同じでした。違いは0件です。
- 特徴量25個はビットまで同じで、疑わしさの差は最大4e-16です。
- 1つの列にかかる時間はPythonの約3分の1（p95で0.4ms）、メモリは約4分の1です。
- 開く時間は66〜102msで、Pythonの5〜10ms（ほかにimportが約39ms）より長くなりました。語彙表の全体のSHA-256を確かめるためです。
- 新しいcrateはありません。

## 測る前に決めた条件

- 数と有無の特徴量（16個）は完全に同じ。小数になる特徴量（9個）の差は1e-12以下。
- 疑わしさ（確率）の差は1e-9以下。
- 判定した候補、並べ替えた順、`doubted`は、1件の例外もなく同じ。
- 違いがあれば、種類を分けて示す。
- 時間とメモリが、Pythonより悪くない。

最後の条件は、開く時間だけ満たしていません。

## 一致の結果

Python 3.14.6、NumPy 2.5.5、fugashi 1.5.2、乱数の種133です。

| 列 | 列の数 | 特徴量の行 | 判定した候補 | 並びが変わった列 | 違い |
| --- | --- | --- | --- | --- | --- |
| 開発用の1,500文 | 1,500 | 30,000 | 26,995 | 1,376 | 0 |
| 学習用の79,331文から選んだ20,000文 | 20,000 | 399,987 | 359,955 | 18,419 | 0 |
| 作った列 | 7,104 | 95,748 | 71,152 | 5,514 | 0 |
| 重みの学習に使った表（1行ずつ） | — | 2,000 | 2,000 | — | 0 |

- 文の列は、今のプロファイルの`worker.py`が実際に`judge`へ渡したものを、そのまま記録しました。
- 作った列は、空の列、1件だけの列、同じ表記の重なり、文字の種類の境目、NUL、空白、結合文字、U+FFFFを超える文字、長い表記、かなの読みと同じ候補、打ちかけの英字、改行で終わる読みを含みます。
- 疑わしさは、判定した約46万件のうち約7万件で最後の桁が違います。NumPyが積を足す順番が違うためです。
- 確認用の文（holdout、fresh-holdout、benchmark-v1の確認用の部分）は使っていません。

同じにするために合わせた、Pythonの細かい動きは次のとおりです。

- `sum`は、3.12から、小数の足し算で落ちた分を補います。
- 正規表現の`$`は、最後の改行の前にも合います。`かn\n`の打ちかけの英字は`n`です。
- 同じ表記が2回あれば、`dict`と同じく、前の場所に後の値が入ります。

## わざと変えた点

どれも、今の重みと実際の候補では起きません。

| 場面 | Python | Rust |
| --- | --- | --- |
| 65,535バイトを超える候補 | 判定する | 疑わない（0）。1番目が超えるときは、どれも疑わない |
| 点数が約-709より小さい | `OverflowError`で止まる | 0 |
| 重みの数が25でない、`scale`が無限大 | 開けることがある | 開くときに拒む |
| 設定の数が文字列や小数（`window`） | 直して使う | 開くときに拒む |

## 語彙表の形式

`.npz`の代わりに、そのままメモリマップできる1つのファイルにしました。中身は`make_lexicon`が作る4つの配列と同じです（本物のデータで確かめました）。数はすべてリトルエンディアンです。

| バイト | 内容 |
| --- | --- |
| 8 | `OREVALID` |
| 4 + 4 | 版（1）、0 |
| 8 + 8 | 語の数N、組の数M |
| 8 × N | 語のBLAKE2b（8バイト）のハッシュ。小さい順 |
| 8 × M | 日常の文に出る語の組。小さい順 |
| 4 × N | 各ハッシュの語の番号 |
| 4 × N | 各番号の語が出た回数 |
| 32 | ここまでの全部のSHA-256 |

```sh
cargo build --release --manifest-path Packages/CorpusIME/Cargo.toml
Packages/CorpusIME/target/release/oreoreime-corpus validity-lexicon \
  --vocabulary build/data/engine/dictionary/vocabulary.json \
  --word-model build/data/engine/everyday/word/wordlm.bin \
  --output build/validity/lexicon.bin
```

- `.npz`と同じ2つのファイルから、いつも同じバイト列を作ります。今のデータでは22,142,488バイト（`804cc60d…1b1522`）です。
- 隣に`manifest.json`を書きます。語彙表と、元の2つのファイルの大きさとSHA-256が入ります。すでにあるファイルは上書きしません。
- `Data/engine-profile.json`・`cargo xtask configure-engine`・`Data/engine-assets.lock.json`には、まだ足していません。アプリが読まないファイルがないとビルドできない、という状態を避けるためです。経路を切り替えるとき（#134）に足します。
- 今の`lexicon.npz`も、もともと`engine-assets.lock.json`に入っていません。

## 壊れたファイルと、判定がないとき

- 語彙表は、大きさの上限（256MiB）、版、数とファイルの大きさ、全体のSHA-256、並びの順、番号の範囲を、開くときに確かめます。SHA-256は壊れたことを見つけるためのもので、署名ではありません。
- 重みは、特徴量の名前と順番、数、有限であること、`scale`が正であることを確かめます。値だけが書き換わった重みは開けます。このファイルはリポジトリにあります。
- 失敗は種類を分けて返します（`Missing`・`Corrupt`・`Mismatch`・`Unsupported`・`Budget`・`Dictionary`）。メッセージに、フォルダーの場所と入力した文字列は入りません。
- `apply`は、判定がないとき（`None`）と、判定の途中で辞書の壊れが見つかったときに、候補をそのままの順で返します。変換は続きます。
- テストでは、小さな語彙表のすべてのバイトを1つずつ書き換え、すべての長さで切って、必ず拒むことを確かめています。

## 計測

Apple M4 Pro、macOS。開発用の1,500列を3回ずつ判定し、並べ替えと`doubted`まで行いました。3回起動した結果です。

| | Python | Rust |
| --- | --- | --- |
| 開く | 5〜10ms（ほかにimportが約39ms） | 66〜102ms |
| 最初の1列 | 1.6〜1.8ms | 0.8〜0.9ms |
| p50 | 0.93〜0.99ms | 0.26〜0.28ms |
| p95 | 1.2〜1.3ms | 0.37〜0.41ms |
| 1,500列の合計 | 1,392〜1,486ms | 396〜431ms |
| メモリ（peak footprint） | 83〜84MB | 20MB |
| 最大RSS（マップしたページを含む） | 422MB | 370MB |

- メモリには、測るための候補の列と、Pythonそのものも入っています。列を読まずに開いただけなら、Pythonは43MB、Rustは2MBです。
- 開くときの計算は、ほとんどがSHA-256です。workerは1度だけ開くので、応答の速さには響きません。

## 試し方

```sh
echo '{"reading": "びじゅつかん", "surfaces": ["美術館", "美術観", "美術刊"]}' |
  Packages/CorpusIME/target/release/oreoreime-corpus validity \
  --profile Data/engine-profile.json --lexicon build/validity/lexicon.bin \
  [--matrix-from build/data/engine/dictionary]

# validity.pyとの比較
P="build/data/wiki-tools/bin/python Tests/NeuralToolsTests/test_validity_parity.py"
${=P} --edges build/qa/edge.json
${=P} --lists build/engine/profile.json build/quality/sentences/development.json 1500 build/qa/development.json
${=P} --compare build/validity/lexicon.bin build/qa/edge.json build/qa/development.json
```

1行ごとに、特徴量（`features`）、疑わしさ（`doubts`）、並び（`order`）、入力中に外してよい場所（`doubted`）を返します。`{"reading", "surface", "rank", "first"}`を渡すと、1つの候補の特徴量を返します。学習はこの形で読めます。

`Tests/Fixtures/validity`は、作った語だけの語彙表、重み、候補の列と、それに対する`validity.py`の答えです。辞書は`Tests/Fixtures/morphology`の小さなものを使います。本物のデータもPythonのライブラリも要らないので、`cargo test`でいつも比べます。

## まだしていないこと・確かめていないこと

- 製品の経路の切り替えと、語彙表をプロファイルと配布物に入れること（#134）。
- `train_validity.py`が、このコマンドの特徴量を読むようにすること。今は`validity.py`のままです。
- 語の組と回数は、変換の探索が読む`wordlm.bin`にもあります。1つのプロセスにまとめれば共有でき、語彙表を小さくできます。
- iOSとWindowsは、`cargo check`が通ることだけを確かめました。動作、速さ、メモリは未確認です。
- ディスクから初めて読むときの速さ。上の数字は、ファイルがOSのキャッシュにある状態です。
