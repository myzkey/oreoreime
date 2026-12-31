# Rustで動かす並べ替えモデル（InferenceBackend）

- 状態: 土台まで（既定では使いません。Pythonのworkerが今までどおり動きます）
- 関連: #84（この文書）、#75（親）、[CorpusIME v2の構成](corpus-ime-v2.md)、[共通コアとほかのOS](portable-core.md)

並べ替えに使っている文字のTransformer（`Python/model.py`）を、Pythonを使わずにRustの中で動かせるようにしました。v2の`InferenceBackend`として`Packages/CorpusIME/src/inference/`にあります。最終的な一致と速さの判定は、v2で使うモデルが決まってからです。

## 結論

- 今のモデルは、推測で近づけなくても、そのままRustで計算できます。MLXとの差は、決めておいた許容誤差の数十分の一でした。
- 新しいRustのライブラリは足していません。行列の積は自前のRustで書き、macOSではAccelerate（OS付属）も選べます。
- 速さは、MLX（GPU）に届いていません。Accelerateと8スレッドで、128候補の採点がp95 15.2ms（MLXのGPUは9.6ms）。純粋なRustでは87〜97msです。メモリはずっと少なくて済みます。
- 条件を満たしていないので、既定は切り替えません。

## モデルの調べ

`build/data/engine/neural`（manifestの版6）を調べた結果です。

| 項目 | 内容 |
| --- | --- |
| 構成 | 文字のTransformer。埋め込み8192文字・幅192・4層・6ヘッド・中間512。位置の埋め込みは128 |
| 演算 | 埋め込みの足し算、RMSNorm（eps 1e-5）、バイアスなしの線形変換、因果マスクつきの注意、SiLUのゲート（SwiGLU）、出力は文字の埋め込みを転置して共有 |
| 大きさ | 336万パラメータ、`best.safetensors`は13.5MB |
| 数値の型 | すべてF32。量子化はしていません |
| 採点 | 127文字ずつに区切り、始まり（1）と終わり（2）を付けて、次の文字の負の対数尤度を足します。知らない文字（3）は16以上。小さいほど良い |
| ライセンス | 事前学習した重みは使わず、日本語Wikipediaの文から一から学習（CC BY-SA 3.0/4.0・GFDL、`Licenses/Wikipedia.txt`）。モデルの配布にはその表示が要ります。Rustのコードは`model.py`の構成を書き直したもので、ほかの実装は取り込んでいません |

ほかの演算はなく、どれもRustで素直に書けます。そこで、近似ではなく同じ計算を移しました。

## 事前に決めた許容誤差

測る前に、次のように決めました。

- 文字列ごとに |Rust − MLX| ≤ 1e-3 + 1e-4 × |MLX|
- MLXの費用の差が、二つの許容誤差の和の2倍より大きい組は、順番が同じであること

F32の足し算の順番はMLXとRustで違うので、ビット単位では一致しません。費用は文字ごとに足していくので、長い文字列ほど誤差を大きく許しています。

## 一致の結果

| 比べたもの | 文字列 | 最大の差 | 最大の相対差 | 許容誤差を超えた数 | 順番が逆になった組 |
| --- | --- | --- | --- | --- | --- |
| 作り物のモデル（`Tests/Fixtures/inference`）、MLX CPU | 50 | 4.9e-4 | 4.4e-7 | 0 | 0 |
| 学習済みモデル、MLX CPU、Rust純粋 | 307 | 7.6e-5 | 5.4e-7 | 0 | 0 / 46,951 |
| 学習済みモデル、MLX CPU、Accelerate | 307 | 9.2e-5 | 3.8e-7 | 0 | 0 / 46,951 |
| 学習済みモデル、MLX GPU、Rust純粋 | 307 | 6.8e-4 | 2.4e-6 | 0 | 0 / 46,951 |
| 学習済みモデル、MLX GPU、Accelerate | 307 | 5.6e-4 | 2.4e-6 | 0 | 0 / 46,951 |

文字列はすべて作ったものです（空、知らない文字、サロゲートペアの文字、127文字と128文字の境目、長い繰り返し、ランダムな並び）。利用者の入力は使っていません。

- `Tests/NeuralToolsTests/test_inference_parity.py`: 作り物のモデルで、保存した期待値がMLXの計算と同じこと、Rustのコマンドが許容誤差に収まることを調べます（MLXがある環境だけ）。`OREOREIME_PARITY_MODEL`に学習済みモデルを指定すると、それでも調べます。
- `cargo test`（`src/inference/tests.rs`）: MLXなしで、保存した期待値と比べます。スレッド数や一度に計算する量を変えても、費用がビット単位で同じことも確かめます。

作り物のモデルは、乱数の重み（約3万パラメータ）で、何も学習していません。作り直すときは`python3 Tests/NeuralToolsTests/test_inference_parity.py --write`です。

## ライブラリの選び方

採点の時間は、ほとんどが行列の積です（128候補で数GFLOP）。候補を、同じ形の積（1024×192と8192×192の転置）で測りました。

| 方法 | 速さ（GFLOPS） | 依存 | 採否 |
| --- | --- | --- | --- |
| 素朴なRust | 32 | なし | — |
| 4×4のタイルに分けたRust、1スレッド | 52 | なし | 採用（基準の経路） |
| 同上、14スレッド | 約210 | なし | 採用 |
| `matrixmultiply`（スレッドあり） | 334 | crate 1つと、その依存 | 不採用。速さは1.6倍でも、Accelerateのほうがずっと速く、依存を増やす理由にならない |
| Accelerate（`cblas_sgemm`） | 2,513 | OS付属。crateなし | macOS向けの加速として採用（`accelerate` feature） |
| candle、burn、tract、ONNX Runtime | 測っていません | 依存が大きい、またはC++のバイナリ | このモデルの演算は少なく、どれも要らない |

- safetensorsの読み込みと、manifestを確かめるSHA-256も自前です（SHA-256はFIPS 180-4の例で確かめています）。`Cargo.lock`は変わっていません。
- 純粋なRustの経路では、出力一つを一つの内積として決まった順番で足します。どのスレッドが計算しても同じ値になります。
- expは、Cephesの`expf`と同じ多項式を分岐なしで書きました（誤差は1ulp程度、テストで確かめています）。libmの`expf`は一つずつしか計算できず、語彙8192の対数和で遅かったためです。

## 使い方

v2の段階からは、`RustBackend`（`InferenceBackend`）として使います。今はどの段階もこれを選んでいません。v2の並べ替え（#82）がモデルを使うようになったら、明示したときだけ渡します。

試すときは、コマンドラインの`score-texts`を使います。アプリは使いません。

```sh
cargo build --release --manifest-path Packages/CorpusIME/Cargo.toml                    # 純粋なRust
cargo build --release --manifest-path Packages/CorpusIME/Cargo.toml --features accelerate  # macOSでAccelerateも

# 1行に文字列のJSON配列を1つ。費用の配列が1行ずつ返ります
echo '["今日は","京は"]' | Packages/CorpusIME/target/release/oreoreime-corpus score-texts \
  --model build/data/engine/neural [--kernel portable|accelerate] [--threads N] [--timeout-ms N]

# 候補の組のリストを順に採点して、時間をまとめる
oreoreime-corpus score-texts --model build/data/engine/neural --bench pools.json
```

`accelerate` featureは、`Accelerate.framework`をリンクします。既定のビルド（アプリが使う静的ライブラリやworker）には入りません。

## 安全のために

- 開くのは、指定したディレクトリの`manifest.json`・`best.safetensors`・`characters.json`・`config.json`だけです。
- manifestが`status: complete`、`pretrained_weights_used: false`、`external_engine_assets_used: false`でないと使いません（`scorer.py`と同じ）。3つのファイルのSHA-256と、書いてあれば大きさも比べます。
- 各ファイルは一度だけ読み、同じバイト列でハッシュを確かめてから解釈します。途中でファイルが替わっても、確かめていないものは使いません。読み込んだあとはファイルを開いたままにせず、メモリマップもしません。
- 大きさは読む前に確かめます。safetensorsは、決まった名前と形のF32のテンソルだけを、すき間も重なりもなく並べたものに限ります。NaNや無限大の重みも拒みます。`config.json`と形が合わない、知らない引数がある、`characters.json`が語彙より多い、なども拒みます。
- 失敗の種類を分けています。読めない（Missing）、manifestが許さない（Manifest）、ハッシュが違う（Mismatch）、壊れている（Corrupt）、このbackendでは忠実に動かせない（Unsupported）、予算を超える（Budget）、取り消し（Cancelled）、時間切れ（Timeout）。メッセージには、ファイル名は入っても、パスや入力の文字列は入りません。
- 採点した文字列は、メモリの中だけで使い、保存も記録も送信もしません。

## 資源の予算

| 予算 | 既定 | 超えるとき |
| --- | --- | --- |
| 重みのファイルの大きさ | 64MiB | 読む前に`Budget` |
| パラメータの数 | 1,677万 | 解釈する前に`Budget` |
| 1回の採点で使う作業メモリ（全スレッドの合計） | 64MiB | 一度に計算する行を減らします。一つの区切り（128行）も入らない予算なら、読み込みの時点で`Budget` |
| スレッド | CPUの数、最大8 | — |
| 取り消しと時間を確かめる間隔 | 1024行 | — |
| 1回の採点の時間 | なし（指定できる） | `Timeout` |

- 取り消しと時間切れは、一度に計算する分（最大1024行）の間で確かめます。取り消されたあとに計算するのは、多くてもその1回分です（`scorer.py`の1バッチと同じ考え方）。
- スレッドは、失敗したときも含めて、採点が返る前にすべて終わります。作業メモリは採点の間だけ持ち、残るのは重み（13.5MB）だけです。

## 計測（macOS）

Apple silicon（14コア）の手元のMacで、`build/data/engine/neural`を使いました。入力は作った文字列で、128候補の組を180回採点します。文を1文字ずつ打ってから少し消す、を5回くり返した長さの並び（1〜26文字）です。Pythonは`scorer.py`の`Scorer.scores`を直接呼んだ時間で、workerとの通信や探索は含みません。

| 経路 | 起動（読み込み） | p50 | p95 | 最大 | プロセスのメモリ（peak footprint） |
| --- | --- | --- | --- | --- | --- |
| 今: Python + MLX（GPU） | 88ms（importを含む） | 7.3ms | 9.6ms | 15.1ms（初回のコンパイル） | 352MB |
| Python + MLX（CPU） | 82ms | 153ms | 208ms | 212ms | 353MB |
| Rust純粋、1スレッド | 48ms | 364ms | 540ms | 589ms | 64MB |
| Rust純粋、8スレッド | 42ms | 64ms | 97ms | 111ms | 68MB |
| Rust純粋、14スレッド | 50ms | 59ms | 87ms | 98ms | 74MB |
| Rust + Accelerate、1スレッド | 48ms | 34ms | 53ms | 55ms | 67MB |
| Rust + Accelerate、4スレッド | 37ms | 13ms | 20ms | 22ms | 107MB |
| Rust + Accelerate、8スレッド | 38ms | 10ms | 15ms | 16ms | 150MB |

- Rustの起動は、重みの読み込みとSHA-256がほとんどです。Pythonのimportより速く、GPUのコンパイルもありません。
- 今の性能予算（[速さとメモリ](performance.md)）では、短い変換のp95が50msで、探索と並べ替えを含みます。Rust純粋はそれだけで超えます。Accelerateの8スレッドでも、MLX（GPU）より5ms遅くなります。
- メモリは、Python + MLXの半分以下から5分の1ほどです。
- 探索と組み合わせた端から端までの比較（v1との連続編集）は、v2の並べ替えがモデルを使うようになってから`ime-quality ab`で測ります。

## 速さの目標（測る前に決めたもの）

純粋なRustをWindowsとiOSで実用にし、macOSでも速くするための目標です。改良したコードを測る前に決めました。測ったあとで緩めません。

### 測り方

- 入力は、開発用に書いた文の読みを、実際の探索にかけて得た候補です。1文字ずつ打った途中の読み（2〜20文字）も含めます。製品と同じように、1つの読みで採点するのは最大128候補です。評価用に取り分けた文は使いません。
- 前の計測で使った、ランダムな文字列の128候補も続けて測ります。先頭がほとんど共通しない、不利な場合です。目標の判定には使いません。
- 手元のMac（Apple M4 Pro）で何度か繰り返し、繰り返しごとのp95の中央値で判定します。ほかの処理の重さも記録します。

### 目標

| 項目 | 目標 | 理由 |
| --- | --- | --- |
| 4スレッドのp95 | 20ms以下 | いちばん余裕のない予算は、入力途中の`miss-prefixes`のp95 45ms。今の内訳のp95は、探索が約20ms、並べ替えと受け渡しが約5msなので、採点に使えるのは20msほど。高性能コアが4つ前後のPCを想定 |
| 1スレッドのp95 | 50ms以下 | 高性能コアが2つのiPhoneや、ほかの処理で混んでいるとき。1スレッドでも、文の変換（`miss-sentence`、p95 90ms）から探索などの約33msを引いた57msに収まる |
| 8スレッドのp95 | 15ms以下 | 今のAccelerate（8スレッド、15ms）と同じ。ここまで来れば、macOSでも純粋なRustを選べる |
| Accelerate、8スレッドのp95 | 10ms以下 | 今のMLX（GPU）の9.6msとほぼ同じ |
| プロセスのメモリ（peak footprint） | 100MB以下 | 今の純粋なRustは64〜74MB。探索のプロセス（予算130MB）と一つにまとめても、今の並べ替えのプロセスの半分以下にする |
| 採点の作業メモリ | 64MiB以下 | 今の予算のまま |
| 起動（読み込みと検査） | 60ms以下 | 今は42〜50ms。速くするための準備（重みの並べ替えなど）で、体感できるほど遅くしない |

- 費用は、上の「事前に決めた許容誤差」に収めます。
- 先頭の計算を共有した結果は、純粋なRustでは、共有しない計算とビット単位で同じにします。Accelerateは行列の大きさで足し算の順番が変わるので、同じ許容誤差に収めます。
- どちらの経路も、同じ機械とビルドなら、スレッド数を変えて費用が変わらないことを目指します。純粋なRustでは必須とします。

## 対応環境と、使えないとき

| 環境 | 状態 |
| --- | --- |
| macOS（Apple silicon） | ビルド、テスト、一致、計測を確認。Accelerateも |
| macOS（Intel） | 確認していません |
| iOS・iOSシミュレーター | `cargo check`が通ることだけ確認（`accelerate`ありも）。実機での速さとメモリは未確認 |
| Windows x64 | `cargo check`が通ることだけ確認。`accelerate`は無視され、純粋なRustだけ。動作は未確認 |
| Linux・そのほか | 確認していません |

- 確認していない環境には、既定で配りません。
- モデルが読めない・壊れている・予算を超えるときは、`RustBackend`を作れません。v2はモデルなし（`NoBackend`）で動き、並べ替えはデコーダーの順番のままです。v2そのものが答えられないときは、今までどおりv1が答えます。
- Python workerとMLX（GPU）がある環境では、今までどおりそれが既定です。

## まだしていないこと

- v2の並べ替え・妥当性判定から`RustBackend`を使うこと（#82のあと）。
- 採用するv2のモデルが決まってからの、最終の一致と性能の判定。そのモデルの形と演算がここと違えば、改めて調べます。
- 表記の比較（`orthography.py`、MeCab形式の辞書）はRustに移していません。解析器と[妥当性判定](rust-validity.md)は作ってありますが、どの経路からも使っていません。
- Accelerate以外の加速（Metal、WindowsのDirectML）。速さがMLXに届かないので、加速が要るかどうかは採用するモデルで決めます。
- 速くする余地: Accelerateで出力の積とexpをまとめる、注意の計算を行列にまとめる、F16や量子化（品質を測ってから）。
