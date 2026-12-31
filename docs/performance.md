# 性能の測り方

## 種類

| 何を測るか | コマンド | どこで |
| --- | --- | --- |
| キー処理・学習履歴（モデルなし） | `Scripts/test.sh`に含まれます | CIと手元 |
| 変換エンジンと連続入力（モデルあり） | 下の「変換エンジン」 | 固定した1台のMac |
| 実際の入力欄でのキー入力から表示まで | `Scripts/benchmark-input.sh` | OreoreIMEをインストールしたMac |

モデルなしの結果は、エンジンを固定の答えに置き換えたものです。変換の速さは表しません。

## 変換エンジン

約1分かかります。ほかの重い処理を止めてから実行してください。

```sh
export OREOREIME_ENGINE_CONFIG=$PWD/build/engine/EngineRuntime.json
swift run -c release EngineContractTests --benchmark --output build/qa/benchmark.json
cargo xtask compare-benchmarks build/qa/benchmark.json \
  --budgets Tests/Fixtures/performance-budgets.json \
  --baseline Tests/Fixtures/performance-baseline.json
```

- 基準値（`performance-budgets.json`の`reference`）は、Apple M4 Pro・メモリ24GBで測った値に余裕を持たせたものです。
- 前回の結果とは、機種・メモリ容量・ビルド・エンジンの構成が同じときだけ比べます。違うときは終了コード2で止まります。構成は`profile.json`のハッシュで見ます。中に絶対パスがあるので、リポジトリの場所が違っても止まります。
- 記録してある前回の結果は、Pythonのworkerのものです。既定のRustのworkerとは比べられないので、いつも測る場所で1度測り直し、`Tests/Fixtures/performance-baseline.json`を置き換えてください。
- p50が1.25倍かつ2ミリ秒、p95が1.35倍かつ4ミリ秒、メモリが1.15倍かつ24MBを超えて増えると、悪化として終了コード1になります。
- 入力はリポジトリ内の検証用の文と、合成した履歴だけです。個人の入力や辞書は使いません。
- 変換の順位が変わっていないことは、`Scripts/test.sh --engine`で併せて確かめます。

### 結果の読み方

| 項目 | 意味 |
| --- | --- |
| `first-conversion` | エンジンの起動から最初の変換まで |
| `cache-hit` | 同じ読みをもう一度変換 |
| `miss-*` | 初めての読み。短い読み、曖昧な読み、文、英数字混じり、入力途中、60文字、256文字（上限） |
| `type-*`・`edit-*`・`switch-*` | 速く打った直後にSpaceを押してから候補が出るまで。`counts`は要求と取り消しの件数 |
| `give-up` | 不要になった長い変換を取り消してから、次の変換を始められるまで。途中で止まれない区間は、辞書探索の1文字分、モデルの1回分（最大64候補）、並べ替え1回分です |
| `history-*` | 学習した語が1万件・10万件のデータベース |
| `stages` | `search`は辞書探索、`neural`はモデル、`rank`は並べ替え、`searchTransport`と`transport`はプロセス間の受け渡し |

メモリの`footprintBytes`は、macOSがそのプロセスの使用量として数える値です。読むだけの辞書ファイル（約1GB）は含みません。[Rustのworker](rust-worker.md)は1つのプロセスなので`ranker+search`と表示し、2つの基準値の合計と比べます。`residentBytes`には、ほかと共有するページも含まれるため、プロセス間で足し合わせないでください。

## メモリ

### どこで使っているか

- 既定の[Rustのworker](rust-worker.md)は、1つのプロセスです。モデル本体の13MBのほか、下の辞書探索の分が主です。
- `--engine python`で作ったときは、並べ替えモデル（`ranker`）が別のプロセスになり、いちばん多く使います。残りの多くはMetalの実行環境と計算用の領域です。
- 計算に使う量は、1回にまとめる文字数で決まります。
- 辞書探索（`search`）では、読み込んだ文字・単語モデルの索引、調べた単語のキャッシュ、探索中の候補が主です。モデルと連接表はファイルをそのまま参照します。
- 郵便番号などの付属の表もファイルを参照するだけなので、使わないときに残るデータはありません。

### 上限の設定

`Data/engine-profile.json`で変えられます。`cargo xtask configure-engine`が`build/engine/profile.json`に書き出し、`Scripts/build.sh`がそれをアプリの中に写します。インストールしたアプリは写しだけを読むので、変えたらビルドとインストールをやり直します。

| 設定 | 既定値 | 意味と、上限に達したときの動き |
| --- | --- | --- |
| `neural_batch_tokens` | 1024 | 1回に計算する文字数（256〜8192）。長い候補は少しずつに分けて計算します。結果は同じです |
| `metal_cache_bytes` | 64MB | Pythonのworkerだけが使います。計算後に取っておく領域。小さくすると遅くなることがあります |
| `base_arguments`の`--cache-megabytes` | 24 | 調べた単語のキャッシュ（推定容量、1〜1024）。古い半分から捨てます。結果は同じです |
| `base_arguments`の`--search-nodes` | 1000000 | 探索中に持つ候補の数（10000〜8000000）。足りないときは候補を絞って探し直すので、結果の質が少し下がることがあります |
| `base_arguments`の`--pool-margin` | 40 | 並べ替えに渡す候補を、一番安い候補からこの費用の差までに絞る（下限は`--pool-floor`の128件）。[探索の幅](search-beam.md)を参照 |

iOS向けの上限は、実機で測れるようになってから決めます。

### 削減の前後

Apple M4 Pro・メモリ24GBで、同じベンチマークを使って比べた使用量です（括弧内はそこまでの最大）。

| 時点 | 並べ替えモデル | 辞書探索 |
| --- | --- | --- |
| 起動直後 | 368 → 242MB | 162 → 46MB |
| 普通の文を変換したあと | 451（572）→ 310（370）MB | 181 → 65MB |
| 256文字の変換を繰り返したあと | 941（1065）→ 343（415）MB | 200 → 85MB |
| 連続入力のあと | 495（1065）→ 310（416）MB | 202 → 75（86）MB |

256文字の変換（`miss-longest`）は約350ミリ秒、60文字（`miss-long`）は約100ミリ秒で、時間は変わらないか短くなりました。

## 実際の入力欄

```sh
Scripts/benchmark-input.sh
```

OreoreIMEのひらがな入力を選んでから実行します。専用のウインドウに約1分間、自動で文字を打つので、その間はキーボードとマウスに触れないでください。ターミナルにアクセシビリティの許可が必要です。結果は`build/qa/input-latency.json`に出ます。

- `key-to-text`: キーを押してから文字が出るまで
- `key-to-panel`: 2文字目が出てから候補のウインドウが現れるまで
- `space-to-conversion`: Spaceから変換結果が入力欄に出るまで
- `return-to-confirmed`: Returnから確定まで
