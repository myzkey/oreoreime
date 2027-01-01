# 費用の契約の重みを学ぶ（#79）

- 状態: 学習の道具まで
- 関連: #79（この文書）、[局所コストの特徴量契約](local-cost-contract.md)、[長い読みの順位の重み](ranking-weights.md)、[語ごとの費用の補正](local-costs.md)、#206（打ち間違いの補正のコスト）
- コード: `Packages/Trainer/src/cost_weights.rs`（`cost-pools`・`cost-fit`・`cost-unseen`）、`--v2-correction-cost`（`Packages/CorpusIME/src/v2/mod.rs`）

## 何を学ぶか

[費用の契約](local-cost-contract.md)の重みのうち、並べ替えの10個（探索の9つの特徴とニューラルの費用）を、短い読み（`short_weights`）と長い読み（`long_weights`）に分けて学びます。もう1つ、探索そのものの9個の重み（`--weights`・`--short-weights`）も学び、探索をやり直したときの違いを見ます。

`corrections`（打ち間違いの補正の数）は、普通の文の候補ではいつも0なので、この候補からは学べません。補正のコストは別に、学習用の文から作った打ち間違いで選びます（下の「補正のコスト」）。

## データ

| 使い方 | データ |
| --- | --- |
| 学習（train） | `build/data/local-costs/training.json`（Tatoebaの、モデルの学習から外した20分の1を除いた文。開発用・確認用の読みも除いてある）の先頭18,000文 |
| 設定の選択（select） | 同じファイルの次の2,000文（18,000〜19,999番目）。trainと重ならない |
| 評価（dev） | 下の開発用の組だけ。重みにも設定の選択にも使わない |

- holdout・release・reserve・externalの組と、使い切った確認用の組は開きません（道具の`paths::readable`も断ります）。
- 言語モデルが書いた文（`written_by`が`model`の項目。業務メールなど）は、学習にも選択にも評価にも使いません。
- 利用者の入力、個人のデータは使いません。
- #70の負例（trainの136件）は使いません。154件すべてが除外リストに入っていて、並べ替えの前に消えるため、重みには届きません。

候補は、今のプロファイル（`build/engine/profile.json`）の探索と文字のモデルで作り、今の重みで安い順の128件を残します（正解は必ず残す）。正解は、文の表記と`Data/orthographic-variants.tsv`で承認された書き換えのすべてです。

## 損失（3つを比べる）

| 名前 | 損失 | 今の重みへの引き戻し | 変化のうち取る分 |
| --- | --- | --- | --- |
| `base` | 候補全体のsoftmax（`long-weights`と同じ今の調整） | 0.003 | 半分 |
| `structured` | 候補全体のsoftmax（固定の候補の上のCRF） | selectで選ぶ | すべて |
| `pairwise` | 一番安い正解と、正解でない安い32件それぞれとのロジスティック損失 | selectで選ぶ | すべて |
| `search` | 探索の9つの特徴だけのsoftmax。探索の重みから始める | selectで選ぶ | すべて |

- **正解が複数ある（書き換え、複数の経路）ときは、どれも正解です。** softmaxは正解すべての確率の和、pairwiseは今の重みで一番安い正解を使います（latent）。
- **正解でない候補は、正解と比べるだけです。** 「誤り」の印は付けません。辞書にない語や文脈のわからない候補を負例にしません。正解が候補にない文からは学びません。
- 引き戻しの強さは0.0003・0.001・0.003・0.01・0.03から、selectの固定の候補で1位が一番多いもの（同じなら強いほう）を、短い読みと長い読みで別々に選びます。
- どれも300回の勾配法（学習率0.05）で、最後に今の重みと同じ大きさにそろえます。後の段（表記の圧縮、合意）は費用そのものを使うためです。乱数は使わず、同じ候補から同じ重みになります。
- 記録: 文の組・候補のファイルのSHA-256、プロファイルのSHA-256、費用の契約の版と指紋、学習コード（`manifest::code`）とプログラムのハッシュ、設定を、結果のファイルに書きます。

```sh
T=Packages/Trainer/target/release/oreoreime-trainer
$T cost-pools --set build/data/local-costs/training.json --from 0 --count 18000 --jobs 6 --output build/data/cost-weights/train-pools.json.gz
$T cost-pools --set build/data/local-costs/training.json --from 18000 --count 2000 --jobs 6 --output build/data/cost-weights/select-pools.json.gz
$T cost-fit --train build/data/cost-weights/train-pools.json.gz --select build/data/cost-weights/select-pools.json.gz --output build/data/cost-weights/fit-train-only.json
```

