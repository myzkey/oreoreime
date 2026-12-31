# CorpusIME v1とv2の比較と、切り替え・戻し方

- 関連: #85（このしくみ）、#75（親）、[CorpusIME v2の構成](corpus-ime-v2.md)
- 採用条件: `Data/quality/v2-adoption.json`（測る前に決めたもの）

v2を既定にしてよいかは、v1と同じ条件で並べて測り、事前に決めた条件で判定します。条件を満たさない間は、v1が既定のままです。

## 同じ条件

v1とv2の違いは、エンジンのプロファイルの`"engine"`だけです。`ime-quality ab`は、設定済みのv1の構成（`build/engine/EngineRuntime.json`）を写して、`"engine"`だけを変えた2つの構成を作ります。

- 探索プログラム、モデル、辞書、プロファイル（`"engine"`以外）のハッシュが2つで同じことを確かめます。違えば測りません。
- 入力は、生成したbenchmark-v1と、Tatoebaの文（CC-BY）のうちモデルが見ていない文（開発用・確認用）だけです。利用者の入力、学習履歴、ほかのIMEの出力は使いません。
- 学習データを使わない構成（個人化なし）で測ります。
- 結果には、エンジン・データのハッシュ、設定、環境（機種、コア数）をまとめた`manifest.json`を付けます。手元のパスは書きません。

## 2つの比較

| 何を | いつ | 時間 | 何で |
| --- | --- | --- | --- |
| 固定の小さな比較 | 変更のたび（CI、`Scripts/test.sh`） | 数秒 | `ime-quality ab --fixed` |
| 大きな比較 | 手動、v2を変えたとき | 30分ほど | `ime-quality ab` |

### 固定の小さな比較（CI）

`Scripts/make-test-dictionary.py`の作り物の辞書と、`Tests/Fixtures/v2-ab-fixed.json`の作った読み23件を、探索プログラムにv1とv2として渡します。モデルも本物の辞書もいらず、毎回同じ結果になります。次のどれかで不合格です。

- v2のTop1・Recall@8・Recall@100がv1より少ない。候補なし・8件未満・答えられなかった入力が多い
- v2の答えに、v1が代わりに答えた印（`fallback`）がある。v2が自分で答えていなければ、比較になりません
- どちらかが答えなかった読みがある
- プロファイルの`"engine"`を`"v1"`に戻したとき、探索の引数がv2を選ぶ前と1つでも違う。`--engine v1`を付けたときと付けないときで、答えが1バイトでも違う

速さは記録するだけで、判定しません（作り物の辞書の速さは何も表しません）。結果は`build/qa/v2-ab-fixed.json`に出ます。

### 大きな比較（手動）

```sh
python3 Scripts/configure-engine.py            # v1の構成。"engine"を書かない
swift build -c release --product QualityProbe
Tools/IMEQuality/ime-quality ab --labels build/quality/evaluation-labels/v1-conversion.tsv
```

`build/quality/ab/日時/`に、`report.txt`、`report.json`、`manifest.json`、両方の測定（`benchmark-v1.json.gz`、`benchmark-v2.json.gz`）が残ります。測るもの:

- benchmark-v1をアプリに通したもの: Top1、Recall@8/@100、Invalid@1/@8（判定済みの候補）、empty、short、カテゴリ別、自動・手動別、p50/p95/max
- `--labels`を渡したとき: 人が判定した標本からのInvalid@8の推定（`ime-quality estimate`と同じ）
- Tatoebaの開発用・確認用の文: 完全一致と承認済みの表記違いのTop1、Recall@8/@100、p50/p95/max
- 開発用の文の先頭200件の診断（`ime-quality diagnose`と同じ）: 正解がどの段階で消えたか
- 候補が変わった読みの一覧
- EngineContractTestsのベンチマークを両方で測り、`Tests/Fixtures/performance-budgets.json`の`reference`と比べたもの
- 契約テスト: `test_engine_choice.py`、`cargo test v2`、`Scripts/test-security.sh`（保護入力・プライベート入力を含む）

**確認用の文とbenchmark-v1のholdoutは、件数を数えるだけです。** 変わった読みも、外れた読みも書き出しません。診断も開発用の文だけにします。調整に使えば、確認用ではなくなるからです。

## 採用条件

`Data/quality/v2-adoption.json`に、測る前に書きました。変えるときは、v2を変えるPRとは別のPRで、理由を書いて変えます。

| 条件 | 内容 |
| --- | --- |
| benchmark-v1のholdout | 自動・手動とも、Top1・Recall@8・Recall@100が減らない。エラーと候補なしが増えない。答えられなかった入力がない |
| 開発用の文 | 完全一致・承認済み表記とも、Top1・Recall@8・Recall@100が減らない。答えられなかった文が増えない |
| 確認用の文 | 同上 |
| 速さ | アプリを通した時間で、p50が1.25倍かつ2ミリ秒、p95が1.35倍かつ4ミリ秒を超えて遅くならない。ベンチマークが予算（`reference`）に収まる |
| 契約テスト | 上の3つが通る |
| 既定にする理由 | 確認用の文で、承認済み表記のTop1がv1より多い |

- **測らなかった条件、失敗した条件は、合格に数えません。** `--no-engine-benchmark`や`--no-contracts`で省いた条件も不合格です。
- すべて満たし、かつ確認用の文で良くなったときだけ、判定は「v2を既定にする」です。それ以外は「v1を既定のまま」です。
- 判定が「v2を既定にする」でも、既定を切り替えるのは別のPRです。報告をPRに付けます。

## 切り替えと戻し方

切り替えも戻しも、プロファイルの1項目です。

```sh
# 試す: build/engine/profile.json（またはData/engine-profile.json）に足す
"engine": "v2"
# 戻す: "v1"にするか、項目ごと消す
```

- `"engine": "v1"`と、項目がない状態は同じです。探索プログラムに渡す引数が、v2を入れる前と1つも変わらないことを`Tests/CorpusToolsTests/test_engine_choice.py`が確かめます。
- 設定、ユーザー辞書、学習データの形式はv1とv2で同じです。戻しても、データを変換する必要はありません。
- アプリに入るのは`build/engine/profile.json`の写しです。変えたら`Scripts/build.sh`とインストールをやり直します。
- 要求ごとにv1へ戻る経路もあります。v2が答えられないとき（約束違反、時間切れ、段階の失敗）は、v1が答えます（[v2の構成](corpus-ime-v2.md)の5）。

v2を既定にしたあとで問題が出たときは、まず`"engine": "v1"`に戻して出荷し、その後で`ime-quality ab`で原因を調べます。

## 記録

### 2026-12-31: v2の骨格（#118）

Apple M4 Pro・メモリ24GB、コミット13c326c（このPRの変更を含む）、`--labels`あり・診断200件で測りました。いまのv2はv1の探索をそのまま呼ぶので、**差がないのが正しい結果です。** 差が0であることは、比較のしくみが同じ条件を作れていることの確認にもなります。

| 測ったもの | v1 | v2 |
| --- | --- | --- |
| benchmark-v1 holdout、手動（Top1 / R@8 / R@100、124件） | 106 / 115 / 115 | 106 / 115 / 115 |
| benchmark-v1 holdout、自動 | 106 / 115 / 115 | 106 / 115 / 115 |
| benchmark-v1 holdout、empty / short（手動、193件） | 0 / 6 | 0 / 6 |
| benchmark-v1 open、手動（576件） | 485 / 540 / 541 | 485 / 540 / 541 |
| Invalid@8の推定（手動、標本から） | 50.8%（45.3〜56.0%） | 50.8%（45.3〜56.0%） |
| 開発用の文、承認済み表記（1,500文） | 1236 / 1461 / 1488 | 1236 / 1461 / 1488 |
| 確認用の文、承認済み表記（2,576文） | 2045 / 2503 / 2548 | 2045 / 2503 / 2548 |
| 確認用の文、完全一致 | 1994 / 2499 / 2547 | 1994 / 2499 / 2547 |
| 診断（開発用200文）、正解が消えた段階 | 表示1位170、特徴量28、neural 2 | 同じ |
| アプリを通した時間、確認用の文（p50 / p95 / max） | 62.7 / 90.8 / 448.2 ms | 62.8 / 92.2 / 448.4 ms |
| ベンチマーク`miss-sentence` p95 | 40.2 ms | 40.9 ms |

- 候補が変わった読み: benchmark-v1 0件、開発用の文 0件、確認用の文 0件。診断の段階が変わった文 0件。
- 失敗・未実行の条件: なし。契約テスト（`test_engine_choice.py`、`cargo test v2`、`Scripts/test-security.sh`）は通りました。両方ともベンチマークの予算に収まりました。
- 判定: **v1を既定のまま。** 退行はありませんが、確認用の文で良くなっていないので、切り替える理由がありません。
- 探索、生成器、Validator、Rankerを入れ替えたとき（#78〜#84）に、もう一度測ります。段階ごとのablationは、その段階が入ってからです。
- アプリを通る経路では、v2が自分で答えたか（`fallback`）は見えません。CIの固定の比較で確かめています。
