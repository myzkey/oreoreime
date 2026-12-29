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
Scripts/compare-benchmarks.py build/qa/benchmark.json \
  --budgets Tests/Fixtures/performance-budgets.json \
  --baseline Tests/Fixtures/performance-baseline.json
```

- 基準値（`performance-budgets.json`の`reference`）は、Apple M4 Pro・メモリ24GBで測った値に余裕を持たせたものです。
- 前回の結果とは、機種・メモリ容量・ビルド・エンジンの構成が同じときだけ比べます。違うときは終了コード2で止まります。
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
| `give-up` | 不要になった長い変換を取り消してから、次の変換を始められるまで。途中で止まれない区間は、辞書探索の1文字分、モデルの64候補分、並べ替え1回分です |
| `history-*` | 学習した語が1万件・10万件のデータベース |
| `stages` | `search`は辞書探索、`neural`はモデル、`rank`は並べ替え、`searchTransport`と`transport`はプロセス間の受け渡し |

メモリの`footprintBytes`は、macOSがそのプロセスの使用量として数える値です。読むだけの辞書ファイル（約1GB）は含みません。`residentBytes`には、ほかと共有するページも含まれるため、プロセス間で足し合わせないでください。

## 実際の入力欄

```sh
Scripts/benchmark-input.sh
```

OreoreIMEのひらがな入力を選んでから実行します。専用のウインドウに約1分間、自動で文字を打つので、その間はキーボードとマウスに触れないでください。ターミナルにアクセシビリティの許可が必要です。結果は`build/qa/input-latency.json`に出ます。

- `key-to-text`: キーを押してから文字が出るまで
- `key-to-panel`: 2文字目が出てから候補のウインドウが現れるまで
- `space-to-conversion`: Spaceから変換結果が入力欄に出るまで
- `return-to-confirmed`: Returnから確定まで
