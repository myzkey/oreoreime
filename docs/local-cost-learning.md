# 費用の契約の重みを学ぶ（#79）

- 状態: 学習の道具まで。採用の条件は下（測る前に決めたもの）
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

## 採用の条件（測る前に決めたもの、2027-01-02）

この節は、開発用の組で何も測る前に書いて、単独でコミットしました。測った後で緩めません。

### 比べるもの

重みは`build/data/cost-weights/fit-train-only.json`（trainで学び、selectで設定を選んだもの。開発用の組は見ていない。SHA-256 `107945da8dd17bb5243f5457bcfeead2e32df04b61e0ba6317ed79ea4f974995`）のものを、そのまま使います。

| 名前 | 変えるもの |
| --- | --- |
| 今 | 何も変えない |
| `base`・`structured`・`pairwise` | プロファイルの`short_weights`・`long_weights` |
| `structured+search` | `structured`の`short_weights`・`long_weights`と、`search`の探索の重み（`--short-weights`・`--weights`） |

同じプログラム、同じプロファイル（重み以外）で測ります。

### 測る組（開発用だけ）

| 名前 | 組 |
| --- | --- |
| D1 | `build/quality/sentences/development.json`（1,500文） |
| D2 | `build/quality/datasets/development.json`のうち、名前（`name`）と打ち間違い（`typo`）でなく、言語モデルが書いたものでない項目 |
| R | `build/quality/datasets/regression.json`（180件） |
| U | D1のうち、未見の語を含む文。正解の経路（開発用の候補で一番安い正解）の辞書の語に、漢字を含み、`training.json`の先頭20,000文（trainとselectのすべて）のどの文にも文字列として出てこない語があるもの（`cost-unseen`） |

数え方は`ime-quality-rs sentences`（並べ替えまで、承認した書き換えを正解に含む）の1位・8位以内・100位以内です。

### 既定にしてよい条件（すべて満たすこと）

1. **普通の文で減らない。** D1とD2のそれぞれで、1位が今以上。8位以内の減りが組の0.5%以内（D1では7件まで。[v2の採用](../Data/quality/v2-adoption.json)の`recall@8`の幅と同じ）。100位以内は、並べ替えの重みだけを変えるものは1件も減らない。探索の重みも変えるものは組の0.2%以内（D1では3件まで）。
2. **開発用で良くなる。** D1の1位が今より8件（0.5%）以上多い。
3. **回帰の組で減らない。** Rの1位・8位以内・100位以内が、どれも今以上。
4. **未見の語を守る。** Uの1位と8位以内が、どちらも今以上。
5. **速さとメモリ。** 同じ時間帯に、今と交互に3回ずつ測る。
   - 並べ替えの重みだけを変えるもの: 3回のすべてで、D1を`ime-quality-rs sentences`で通す時間が今の1.10倍以内。
   - 探索の重みも変えるもの: 3回のすべてで、D1の探索（`oreoreime-corpus --corpus`）のp50が今の1.25倍かつ2ミリ秒を超えて遅くならず、p95が1.35倍かつ4ミリ秒を超えて遅くならない（[打ち間違いの生成器](corpus-ime-v2.md)の条件3と同じ）。プロセスのメモリの最大値（`/usr/bin/time -l`）が今の1.05倍以内。

条件を満たすものが複数あれば、D1の1位が一番多いもの（同じならD2の1位が多いもの）を候補にします。

**満たしても、既定は変えません。** 既定を変えるには、まだ使っていない閉じた組で1度だけ確かめる必要があり、どの組を使うかは持ち主が決めます。この作業では、その提案を書くところまでにします。満たさなければ、既定は今のままで、数だけを残します。

### 報告だけで、何も決めないもの

- 固定の候補（開発用の候補のファイル）での1位・8位以内（D1・D2）。探索をやり直したときの数との差を見るためです。
- 補正のコスト（下）と、打ち間違いの組の数。

### 補正のコスト（報告だけ、#206のため）

`--v2-correction-cost X`（費用の契約の`corrections`の重みを、`lexical`の重みに対する比で与えるもの。今は12）を、学習用の文で選びます。

- 選ぶ組: `training.json`の先頭2,000文と、そこから`oreoreime-corpus typos --seed 78`で作った打ち間違い。
- 数え方: `oreoreime-corpus --corpus`（探索まで、正確な表記）に`--engine v2 --v2-corrections on --v2-correction-cost X`を付け、X = 6・9・12・15・18・24・36で、打ち間違いの8位以内と普通の文の1位の和が一番大きいX（同じなら12に近いほう、それでも同じなら小さいほう）。
- 開発用では、D1から種78で作ったローマ字の打ち間違い（§7の組）、D2と同じ決まりで選んだ打ち間違い（`typo`のうち言語モデルが書いたものでないもの）、D1、D2を、`off`、X = 12、選んだXで並べます。

### やらないこと

- 開発用の負例18件で、正しい候補と負例の分かれ方を測ることはしません。18件はすべて除外リストに入っていて並べ替えの前に消えるので、重みの効果が出ません。種類も外来語を割ったもの1つだけで、件数も少なすぎます。新しいラベルも作りません。
