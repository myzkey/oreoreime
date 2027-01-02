# Rustで動かす妥当性の判定

- 状態: 変換worker（[Rustのworker](rust-worker.md)）が使います。比べた相手の`validity.py`は、Pythonのworkerと一緒に消しました。下の比較と数は、消す前のものです
- 関連: #133（この文書）、#130（親）、[壊れた候補を後ろへ回す](candidate-validity.md)、[Rustで動かす形態素解析](rust-morphology.md)

v1で使っている`validity.py`と同じ答えを返す判定を、`Packages/CorpusIME/src/validity/`に作りました。特徴量、重み、しきい値は変えていません。

## 結論

- 開発用と学習用の文の候補の列21,500件と、作った列7,104件で、判定した候補、並び、`doubted`がすべて同じでした。違いは0件です。
- 特徴量25個はビットまで同じで、疑わしさの差は最大4e-16です。
- 1つの列にかかる時間はPythonの約3分の1（p95で0.4ms）、メモリは約4分の1です。
- 開く時間は66〜102msで、Pythonの5〜10ms（ほかにimportが約39ms）より長くなりました。語彙表の全体のSHA-256を確かめるためです。
- 新しいcrateはありません。

## Pythonの版との一致

消す前の`validity.py`と、開発用と学習用の文の候補の列21,500件と作った列7,104件で比べ、判定した候補・並び・`doubted`の違いは0件、特徴量25個はビットまで同じ（疑わしさの差は最大4e-16）でした。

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
Packages/target/release/oreoreime-corpus validity-lexicon \
  --vocabulary build/data/engine/dictionary/vocabulary.json \
  --word-model build/data/engine/everyday/word/wordlm.bin \
  --output build/validity/lexicon.bin
```

- `.npz`と同じ2つのファイルから、いつも同じバイト列を作ります。今のデータでは22,142,488バイト（`804cc60d…1b1522`）です。
- 隣に`manifest.json`を書きます。語彙表と、元の2つのファイルの大きさとSHA-256が入ります。すでにあるファイルは上書きしません。
- `Data/engine-profile.json`・`cargo xtask configure-engine`・`Data/engine-assets.lock.json`に入っています（#134）。
- 前の`lexicon.npz`も、`engine-assets.lock.json`に入っていませんでした。今は使いません。

## 壊れたファイルと、判定がないとき

- 語彙表は、大きさの上限（256MiB）、版、数とファイルの大きさ、全体のSHA-256、並びの順、番号の範囲を、開くときに確かめます。SHA-256は壊れたことを見つけるためのもので、署名ではありません。
- 重みは、特徴量の名前と順番、数、有限であること、`scale`が正であることを確かめます。値だけが書き換わった重みは開けます。このファイルはリポジトリにあります。
- 失敗は種類を分けて返します（`Missing`・`Corrupt`・`Mismatch`・`Unsupported`・`Budget`・`Dictionary`）。メッセージに、フォルダーの場所と入力した文字列は入りません。
- `apply`は、判定がないとき（`None`）と、判定の途中で辞書の壊れが見つかったときに、候補をそのままの順で返します。変換は続きます。
- テストでは、小さな語彙表のすべてのバイトを1つずつ書き換え、すべての長さで切って、必ず拒むことを確かめています。

## 計測

Apple M4 Pro、開発用の1,500列で、1列のp95は0.37〜0.41ms（消す前のPythonは1.2〜1.3ms）、peak footprintは20MB、開くのに66〜102msでした。開くときの計算はほとんどが語彙表のSHA-256で、workerは1度だけ開くので応答の速さには響きません。

## 試し方

```sh
echo '{"reading": "びじゅつかん", "surfaces": ["美術館", "美術観", "美術刊"]}' |
  Packages/target/release/oreoreime-corpus validity \
  --profile Data/engine-profile.json --lexicon build/validity/lexicon.bin \
  [--matrix-from build/data/engine/dictionary]
```

1行ごとに、特徴量（`features`）、疑わしさ（`doubts`）、並び（`order`）、入力中に外してよい場所（`doubted`）を返します。`{"reading", "surface", "rank", "first"}`を渡すと、1つの候補の特徴量を返します。学習はこの形で読めます。

`Tests/Fixtures/validity`は、作った語だけの語彙表、重み、候補の列と、それに対する`validity.py`の答えです。`validity.py`と比べた試験（`test_validity_parity.py`）は消しましたが、答えは消す前に保存してあります。辞書は`Tests/Fixtures/morphology`の小さなものを使います。本物のデータもPythonのライブラリも要らないので、`cargo test`でいつも比べます。

## まだしていないこと・確かめていないこと

- 製品の経路の切り替えと、語彙表をプロファイルと配布物に入れること（#134）。
- `train_validity.py`が、このコマンドの特徴量を読むようにすること。今は`validity.py`のままです。
- 語の組と回数は、変換の探索が読む`wordlm.bin`にもあります。1つのプロセスにまとめれば共有でき、語彙表を小さくできます。
- iOSとWindowsは、`cargo check`が通ることだけを確かめました。動作、速さ、メモリは未確認です。
- ディスクから初めて読むときの速さ。上の数字は、ファイルがOSのキャッシュにある状態です。
