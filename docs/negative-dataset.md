# 自前の負例・正例データ v1・v2・v2.1

変換エンジンが実際に出した候補のうち、人が「誤り」と確かめたもの（負例）と、除いてはいけないもの（正例）をまとめたデータの説明です（[#70](https://github.com/myzkey/oreoreime/issues/70)）。件数とハッシュは[`negative-dataset-v1.json`](../Data/quality/negative-dataset-v1.json)にあります。道具の使い方は[変換候補の品質ツール](quality-tool.md)にあります。

**v2とv2.1のラベルは、人ではなく言語モデルが付けたものです**（[v2](#v2)、[v2.1](#v21)）。v1のラベルは人が承認したもので、ファイルも別です。

公開の文章から作る評価用の文の組（[評価用の文の組](quality-datasets.md)）とは別のものです。

## 今の状態（2027-01-01）

- 1,000件の入力で1回集め、規則で提案を付け、200件を人が見て、154件を負例として承認しました。
- 154件は、すべて除外リスト（`Data/default-candidate-exclusions.tsv`）に入り、アプリに効いています（[683d861](https://github.com/myzkey/oreoreime/commit/683d861)）。
- 10,000件の収集と、そのレビューはv2で行いました。レビューは言語モデルがしたもので、除外リストには入れていません（[v2](#v2)）。
- 固定のholdoutでの比較は、2027-01-02に済ませました（[固定holdoutでの比較](#固定holdoutでの比較70)）。v2.1の負例を足しても、holdoutの候補は1件も変わりませんでした。benchmark-v1のholdoutは局所コストの判断に使ったので、その読みは組から外しています。
- 公開してよいかのレビューは、v1・v2・v2.1のすべての行で済ませ、外したものは0件です（[公開してよいかのレビュー](#公開してよいかのレビューv1v2v212027-01-02)）。
- リポジトリの外（Hugging Faceなど）には出していません。

## 中身

1つの単位は「読み×表記」です。読みのそろえ方はアプリの`CandidateKey`と同じです。

| ファイル | 中身 | 件数 |
| --- | --- | --- |
| `labels.train.jsonl` | 人が承認した負例のうち、`train`の読み | 136 |
| `labels.development.jsonl` | 同じく`development`の読み | 18 |
| `labels.holdout.jsonl` | 同じく`holdout`の読み。holdoutはレビューしないので空 | 0 |
| `protected.jsonl` | 除いてはいけない候補。正例、許容表記、保留中、入力の答え | 1,650行（読み×表記で1,562） |
| `manifest.json` | 件数、ハッシュ、出典と利用条件、規則の版 | |

この5つは`ime-quality-rs export`で作り、`Data/quality/negative-dataset-v1/`に置いています。同じ判断からはいつも同じファイルができ、2回作って1バイトも違わないことを確かめました。負例の154件は、除外リストの`source`が`ime-quality:`で始まる154行と同じものです（レビューのIDが一致します）。

各行の形は[承認したものを書き出す](quality-tool.md#承認したものを書き出す)のとおりです。負例の行には、読み、表記、ラベル、効かせる範囲、元の提案と根拠、レビューのID・日時・レビューした人の呼び名、出典、分け方（split）が入ります。

### ラベル

`valid`、`valid_variant`、`invalid`、`low_quality`、`context_dependent`、`unknown`の6つです（[ラベル](quality-tool.md#ラベル)）。v1で人が承認したのは`invalid`（範囲は`everywhere`）だけです。

## 出どころと利用条件

| 出どころ | 種類 | 利用条件 |
| --- | --- | --- |
| `generate --count 1000 --seed 42 --include-prefixes`で作った入力（benchmark-v1） | このプロジェクトで作ったもの | MIT |
| `Data/default-candidate-exclusions.tsv`（取り込んだときの191行） | リポジトリ | MIT |
| `Tests/Fixtures/suggestion-positive-v1.json`（276ケース） | リポジトリ | MIT |
| `Tests/Fixtures/suggestion-accepted-variants-v1.json`（115ケース、保留の44を含む） | リポジトリ | MIT |
| 変換エンジンの出した候補の表記 | エンジンの出力（コミット`35bb39a`） | 下の「公開のライセンス」 |

- 入力は`Data/quality/vocabulary.tsv`の、このプロジェクトのために書いた語の組み合わせです。実際に打った文字、入力の履歴、ほかのIMEの出力、外の文章は入っていません。
- 書き出しで「公開できない」として外した候補は0件です（`left_out`が空）。
- 言語モデルが付けたラベルは入っていません。v1のラベルは、すべて規則の提案を人が承認したものです。

### 公開のライセンス

MITです。リポジトリと同じライセンスで、このリポジトリの中で公開します（2027-01-02、持ち主が決めました）。Hugging Faceなど、GitHubの外には出しません。

- 入力と、元にしたリポジトリのファイルはMITです。
- 負例の表記は、エンジンが語を割って作った短い文字列です（アクセ巣、サービ巣など）。エンジンのモデルは外の文章で学習していますが、候補はその文章の写しではありません。
- リポジトリの中では、同じ154件がすでに除外リストとしてMITで公開されています。

## 集め方

[候補を集める](quality-tool.md#候補を集める)の`collect`で、1回集めました（`run-6a11e6057f0d`、2026-12-30）。エンジン、モデル、辞書、設定、コード、入力のハッシュは`negative-dataset-v1.json`の`run`にあります。

| | 件数 |
| --- | --- |
| 入力 | 1,000（失敗0） |
| 観測（返ってきた候補の行） | 350,730 |
| 違う読み×表記 | 108,344 |
| そのうち、アプリが表示した（`presented`か`corrected`） | 33,656 |

段階と聞き方ごとの件数は`ime-quality-rs runs run-6a11e6057f0d`で出ます。表示された候補の順位は、1位が1,109、2〜8位が7,686、9〜30位が23,662、31位以下が1,176でした。

### 入力の種類ごと

1つの候補が2つの種類に出ることがあるので、違う読み×表記の合計は108,344より大きくなります。

| 種類 | 入力 | 観測 | 違う読み×表記 | 承認した負例 |
| --- | --- | --- | --- | --- |
| 複合語 `compound` | 136 | 48,445 | 15,600 | 13 |
| 会話 `conversation` | 20 | 7,373 | 2,400 | 0 |
| 既存の正例 `fixture` | 70 | 24,350 | 7,461 | 95 |
| 一般語 `general` | 64 | 22,115 | 6,838 | 0 |
| 同音異義 `homophone` | 25 | 8,756 | 2,723 | 0 |
| 英字名 `latin` | 12 | 3,969 | 1,071 | 1 |
| 外来語 `loanword` | 24 | 7,979 | 2,364 | 31 |
| 地名・人名 `name` | 56 | 20,249 | 6,521 | 0 |
| 数・日付 `number` | 61 | 13,219 | 3,427 | 0 |
| 文 `sentence` | 428 | 157,781 | 49,326 | 11 |
| 記号 `symbol` | 7 | 380 | 44 | 0 |
| IT・業務用語 `technical` | 27 | 9,173 | 2,784 | 3 |
| 打ち間違い `typo` | 70 | 26,941 | 8,084 | 0 |

## 判定済みの割合

「判定済み」は、人が承認したラベルがあるか、出どころ（正例・許容表記・保留・除外リスト）にある候補です。

| | 違う読み×表記 | 承認 | 出どころにある | 判定済み | 割合 |
| --- | --- | --- | --- | --- | --- |
| 集めたすべて | 108,344 | 154 | 1,048 | 1,202 | 1.11% |
| 表示されたもの | 33,656 | 154 | 980 | 1,134 | 3.37% |

出どころにある1,048件の内訳は、正例990、正例かつ許容表記15、除外38、保留5です。

**ほとんどが未判定です。** 誤りの割合をこのデータだけで言うことはできません。

## 規則の提案

規則（`rules 1-c59c8836b57082b4`）の提案の数です。提案は何にも使っていません。

| 提案 | 違う読み×表記 |
| --- | --- |
| `unknown` | 71,248 |
| `context_dependent` | 6,033 |
| `invalid` | 4,282 |
| `low_quality` | 3,631 |
| `valid_variant` | 924 |
| `valid` | 921 |
| 提案なし（holdoutの読み） | 21,305 |

`invalid`の内訳は、外来語を割ったもの（`split-loanword`）3,919、打った数が変わるもの（`number-changed`）325、除外リストにあるもの38です。

## レビューの方法

[人が確認する](quality-tool.md#人が確認する)の表を使いました。

1. `invalid`の提案から200件を表に書き出しました（`review --write … --label invalid`）。書き出したときの並べ方と件数の指定は、記録に残っていません。
2. 表の200件は、`split-loanword`が154件、`number-changed`が46件でした。
3. `split-loanword`の154件を`approve`（`invalid`、`everywhere`）にし、`number-changed`の46件は空欄（後回し）にしました。却下と取り消しは0件です。
4. 表を1回で取り込みました（2026-12-30 05:53〜05:54 UTC、レビューした人の呼び名は`myzkey`）。理由の欄は「提案どおり、一覧としてまとめて承認」です。
5. `build-filter --write`で除外リストに加え、差分を見てコミットしました。

道具は、正例・許容表記・保留中の候補を`invalid`として承認することを断ります。154件の中に、それらは1件もありません。

### 負例の性質

- 54の外来語、68の読みです。多いのはリリース7、アルゴリズム・エラー・チーム各6、コーヒー・テーマ各5です。
- 表示された中での一番よい順位は、2〜8位が51件、9〜30位が103件でした。1位のものはありません。
- 152件は1つの入力だけに、2件は2つの入力に出ました。何度も出る（再現性の高い）負例は、1,000件の入力ではほとんど見つかりません。

## 分け方（train・development・holdout）

入力は、語のまとまりごとに`train`、`development`、`holdout`に分けてあります（[学習・開発・holdout](quality-tool.md#学習開発holdout)）。候補もこの分け方に従い、2つの側にまたがる候補はありません。

| | 入力 | 観測 | 違う読み×表記 | 承認した負例 |
| --- | --- | --- | --- | --- |
| train | 626 | 219,020 | 67,564 | 136 |
| development | 181 | 63,089 | 19,475 | 18 |
| holdout | 193 | 68,621 | 21,305 | 0 |

- holdoutの読みには提案を付けず、レビューもしていません。除外リストにも加えません（`build-filter`が断ります）。
- 除外リストを作る前からある正例・許容表記に関わる語は、すべて`train`です。
- 承認した負例（除外リストに入ったもの）は、`train`と`development`だけです。developmentの18件（8つの読み）は除外リストに入っているので、除外の効果を測る材料としては使えません。測るときはholdoutか、まだ使っていない組を使います。
- `protected.jsonl`には、holdoutの入力の答え216行も入ります。除いてはいけないものを守るためで、ラベルではありません。

### 採用済みの除外との関係

| | 件数 |
| --- | --- |
| 除外リストの行 | 345 |
| そのうち設計時からの行 | 191 |
| そのうちv1の負例（`source`が`ime-quality:`） | 154 |

`build-filter`をもう一度実行しても、加える行は0件です（154件はすべて加え済み）。

## 評価の範囲

このデータで言えるのは、次のことだけです。

- 変換エンジンのコミット`35bb39a`の版（v1）が、benchmark-v1の1,000件に出した候補についてのこと。v2の候補は入っていません。
- 外来語を割った表記のうち、154件が誤りであること。ほかの種類の誤りは、まだ人が見ていません。
- 候補の「正しさ」だけです。文脈で選ぶべき候補の順番は扱いません。

## 知られている偏り

- **負例の種類が1つだけです。** 154件すべてが外来語を割った表記です。数が変わるもの（46件は後回し）、`low_quality`、`context_dependent`は、人が1件も承認していません。
- **入力が偏っています。** 95件は既存の正例から作った入力（`fixture`）に出たものです。入力は語を機械的に組み合わせたもので、不自然な文もあります。
- **レビューはまとめて1回です。** 1人が、200件の表を1回で取り込みました。1件ずつどこまで見たかは、記録からはわかりません。2人目の確認もしていません。
- **判定済みが少ないです。** 表示された候補の3.37%だけです。
- **順位の高い負例がありません。** 1位に出た負例は0件で、大半は9位以下です。
- **同じ収集が1回だけです。** エンジンを変えると、候補は変わります。

## 作り直し方

```sh
cargo build --release --locked --manifest-path Packages/IMEQuality/Cargo.toml
Q=Packages/target/release/ime-quality-rs
swift build -c release --product QualityProbe

$Q init
$Q import --repository
$Q generate --count 1000 --seed 42 --include-prefixes --output build/quality/inputs.jsonl
$Q import inputs build/quality/inputs.jsonl
$Q collect --input build/quality/inputs.jsonl      # エンジンとモデルが要る
$Q classify
$Q review --write build/quality/review.tsv --label invalid --limit 200   # v1の並べ方の指定は記録にない
# 表に判断を書く
$Q review --read build/quality/review.tsv --reviewer NAME
$Q export --output build/quality/export
```

- 入力は、同じ版・`--seed`・`--count`ならいつも同じです（SHA-256 `abb9742b…`、`Data/quality/datasets.json`と同じ）。
- 候補は、同じエンジン・モデル・辞書・設定・コードでなければ同じになりません。ハッシュは`negative-dataset-v1.json`の`run`にあります。
- 人の判断は作り直せません。判断ごと移すには、`ime-quality-rs backup`でデータベースを写すか、`export`したファイルを`import labels`で取り込みます。
- 除外リストのとおりの判断をもう一度付けるだけなら、除外リストの`ime-quality:`の行が、その一覧です。

## SHA-256

| ファイル | SHA-256 |
| --- | --- |
| `labels.train.jsonl` | `42672d8f652ad1567387f7f0b389af7cc4d7fd506b8bdf813cead8f339af4e05` |
| `labels.development.jsonl` | `5cb29384dfedc7d48c2e625400172a243558dc916485ce0bd4c6fb4f2d38e879` |
| `labels.holdout.jsonl`（空） | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `protected.jsonl` | `85d0ede127729cf7fe7ba4f58709c5d6adc1bd687985ce5a83d322cd69020cbb` |
| `manifest.json` | `584f8be66cfc9a314bfbadf57c6161acb458dc1119944cfa7835cc46c71091df` |
| 入力 `build/quality/inputs.jsonl` | `abb9742bda1bec536e6439b7aa13854f27e04db466078fcf059400c073d2edf4` |
| `Tests/Fixtures/suggestion-positive-v1.json` | `3954c0c684ae31011e0dd5953ce211b182a9abe99720ecd29483eb7163eaa6f1` |
| `Tests/Fixtures/suggestion-accepted-variants-v1.json` | `c67c10904a595b367a6cbad46c148a4a7d9728f92d569f1c15100824c6793a03` |
| `Data/default-candidate-exclusions.tsv`（取り込んだとき） | `cf8258938e08e995b10e63b3210eb833881a434196a180375023a84456633f7e` |

## 入れていないもの

- `build/quality/evaluation-labels/v1-conversion.tsv`：言語モデルが付けた300件のラベルです。Invalid@8を見積もるためだけに使い、除外リストには使いません。
- 妥当性の判定のために言語モデルが付けたラベル（[候補の妥当性](candidate-validity.md)、[新しい判定](validity-next.md)）。
- [評価用の文の組](quality-datasets.md)。
- 全候補の作業用データベース（`build/quality/quality.sqlite3`、約110 MB）。公開しません。

## v2

10,000件の入力で集め直し、規則の提案を**言語モデル**がレビューしたものです（2027-01-02）。件数とハッシュは[`negative-dataset-v2.json`](../Data/quality/negative-dataset-v2.json)にあり、ファイルは`Data/quality/negative-dataset-v2/`にあります。

**v2のラベルは、人が確かめたものではありません。** 候補のレビューを人の代わりにClaudeがしてよいと、このプロジェクトの持ち主が2027-01-02に決めました。それに従い、モデル（`claude-opus-5-5`）が付けました。

- どの行も、`review.reviewer`が`claude-model-review`で、`review.reason`が`model review (claude-opus-5-5, 2027-01-02)`で始まります。人の呼び名（`myzkey`）は使っていません。
- v1の人が承認したラベルとは、データベースもファイルも分けています。v2のデータベース（`build/quality/negative-v2/quality.sqlite3`）にv1のラベルは取り込んでいません。v1の154件は、除外リストの行（`excluded`）として出どころに入るだけです。
- 範囲（`scope`）は、すべて未決定（`null`）にしました。`build-filter`は、どの行も除外リストに加えません。
- **除外リスト（`Data/default-candidate-exclusions.tsv`）には、1件も入れていません。** 入れるとアプリが変わります。入れるかどうかは、閉じた組で前もって決めた確認をしてから、持ち主が決めます。

### v2の中身

| ファイル | 中身 | 件数 |
| --- | --- | --- |
| `labels.train.jsonl` | モデルが付けたラベルのうち、`train`の読み | 807 |
| `labels.development.jsonl` | 同じく`development`の読み | 103 |
| `labels.holdout.jsonl` | holdoutはレビューしないので空 | 0 |
| `protected.jsonl` | 除いてはいけない候補。正例、許容表記、保留中、入力の答え | 13,724行（読み×表記で13,287） |
| `manifest.json` | 件数、ハッシュ、出典と利用条件、規則の版 | |

ラベルは`invalid` 753、`unknown` 91、`context_dependent` 66です。`low_quality`、`valid`、`valid_variant`は付けていません。2回書き出して、1バイトも違わないことを確かめました。利用条件はv1と同じMITで、このリポジトリの中だけで公開します。GitHubの外には出しません。

### v2の集め方

| | |
| --- | --- |
| 入力 | `generate --count 10000 --seed 2027 --include-prefixes`（SHA-256 `6b7b80dd…`）。v1の`--seed 42`とは別の種です。語の分け方は種によらず同じです |
| 入力の分け方 | train 5,678、development 2,280、holdout 2,042。3,000件が入力の途中 |
| 収集 | `run-43a295bf98ae`（2027-01-02）。標準の設定（`Data/engine-profile.json`、Rustの変換の本体）、段階ごとに最大100件、失敗0 |
| データベース | `build/quality/negative-v2/quality.sqlite3`。v1の`build/quality/quality.sqlite3`には書いていません。レビューの前の写しを`quality-before-review.sqlite3`に取りました |

| | 件数 |
| --- | --- |
| 観測（返ってきた候補の行） | 3,320,047 |
| 違う読み×表記 | 1,062,875 |
| そのうち、アプリが表示した | 313,740 |

表示された候補の一番よい順位は、1位が11,059、2〜8位が76,097、9〜30位が216,700、31位以下が9,884でした。

| 種類 | 入力 | 観測 | 違う読み×表記 | `invalid` | `context_dependent` | `unknown` |
| --- | --- | --- | --- | --- | --- | --- |
| 複合語 `compound` | 1,224 | 413,029 | 134,256 | 138 | 24 | 6 |
| 会話 `conversation` | 39 | 13,764 | 4,372 | 1 | 1 | 0 |
| 既存の正例 `fixture` | 319 | 79,581 | 23,388 | 422 | 5 | 36 |
| 一般語 `general` | 141 | 47,512 | 15,203 | 13 | 1 | 7 |
| 同音異義 `homophone` | 92 | 31,194 | 10,232 | 1 | 0 | 0 |
| 英字名 `latin` | 19 | 5,436 | 1,705 | 10 | 0 | 1 |
| 外来語 `loanword` | 37 | 9,137 | 2,629 | 61 | 1 | 0 |
| 地名・人名 `name` | 289 | 98,439 | 32,095 | 7 | 15 | 4 |
| 数・日付 `number` | 572 | 112,307 | 32,248 | 0 | 0 | 0 |
| 文 `sentence` | 6,496 | 2,247,853 | 727,870 | 182 | 17 | 26 |
| 記号 `symbol` | 14 | 808 | 96 | 0 | 0 | 0 |
| IT・業務用語 `technical` | 58 | 17,392 | 5,659 | 1 | 1 | 0 |
| 打ち間違い `typo` | 700 | 243,595 | 77,171 | 1 | 1 | 11 |

1つの候補が2つの種類に出ることがあるので、列の合計は全体の数より大きくなります。

| | 入力 | 観測 | 違う読み×表記 | `invalid` |
| --- | --- | --- | --- | --- |
| train | 5,678 | 1,884,446 | 602,175 | 692 |
| development | 2,280 | 757,555 | 243,387 | 61 |
| holdout | 2,042 | 678,046 | 217,313 | 0 |

### v2の判定済みの割合

「判定済み」は、モデルが`unknown`以外のラベルを付けたか、出どころ（正例・許容表記・保留・除外リスト）にある候補です。

| | 違う読み×表記 | モデルのラベル | 出どころにある | 判定済み | 割合 |
| --- | --- | --- | --- | --- | --- |
| 集めたすべて | 1,062,875 | 819 | 11,300 | 12,119 | 1.14% |
| 表示されたもの | 313,740 | 737 | 10,876 | 11,613 | 3.70% |

出どころにある11,300件の内訳は、正例11,211、正例かつ許容表記68、除外14、保留7です。モデルのラベルと出どころが重なる候補は0件です。`unknown`のラベルは91件（表示されたもの89件）で、判定済みには数えていません。

**ほとんどが未判定です。** 誤りの割合をこのデータだけで言うことはできません。

### v2の規則の提案

規則（`rules 1-1db0f1dfabefe070`）の提案です。v1の規則とは版が違います。

| 提案 | 違う読み×表記 |
| --- | --- |
| `unknown` | 752,457 |
| `context_dependent` | 68,565 |
| `valid` | 9,192 |
| `valid_variant` | 7,896 |
| `low_quality` | 4,629 |
| `invalid` | 2,823 |
| 提案なし（holdoutの読み） | 217,313 |

`invalid`の内訳は、外来語を割ったもの（`split-loanword`）2,809、除外リストにあるもの14です。v1にあった`number-changed`は、この版の候補には出ませんでした。

### v2のレビューの方法

表（`review --write … --sort impact`）を2つ書き出し、モデルが1行ずつ読んで判断を書き、`review --read … --reviewer claude-model-review`で取り込みました。

| 表 | 行 | 判断した | 空欄 | 選び方 |
| --- | --- | --- | --- | --- |
| `--label invalid` | 2,823 | 700 | 2,123 | アプリが表示したものすべて（616）と、2つの入力に出たものすべて（84） |
| `--label low_quality` | 4,629 | 210 | 4,419 | 1〜8位に表示されたものすべて |

空欄は、1つの入力だけに出て表示されなかった`invalid`の提案2,109件、除外リストにある14件、`low_quality`の残り4,419件です。`context_dependent`、`unknown`、`valid`の提案は見ていません。

| 判断 | 件数 |
| --- | --- |
| `invalid`の提案を承認（`invalid`） | 650 |
| `invalid`の提案を`unknown`に | 47 |
| `invalid`の提案を`context_dependent`に | 3 |
| `low_quality`の提案を`invalid`に | 103 |
| `low_quality`の提案を`context_dependent`に | 63 |
| `low_quality`の提案を`unknown`に | 44 |

却下、保留（`abstain`）、取り消しは0件です。`low_quality`として承認したものもありません。

モデルが従った決まり：

- `invalid`にするのは、日本語として明らかに成り立たないものか、明らかに壊れた分け方だけです（デー多、込んてなー、エディた、サンド一致、足たプルリクエスト）。
- 同音異義語、まれでも正しい語、表記ゆれ、固有名詞、文脈によるものは負例にしません。迷えば`unknown`か`context_dependent`にしました。
- 語のあとに長音を付けただけのもの（作家ー、隙ー、目盛ー）、名前（江良ー、加恋だー、多久市ー）、くだけた形（枯れんだー、可憐だー）は`invalid`にしていません。
- かなの語に助詞・だ・さんが付いたもの（キムら、オカだ、フジさん、でパート、でバッグ、アサから）、わざとカタカナで書く形（確認しマシた、手伝いマス、からクル、イイですか）は`context_dependent`にしました。
- 打ち間違いの入力と、入力の途中の短い読みは、多くを`unknown`にしました。
- 道具は、正例・許容表記・保留中の候補を`invalid`として取り込むことを断ります。断られたものはありませんでした。

### v2の負例の性質

- 753件、163の読みです。内訳は、外来語を割ったもの650、1語の中でひらがなとカタカナが混ざるもの80、外来語を別の語の並びに割ったもの23です。
- 表示された中での一番よい順位は、2〜8位が148件、9〜30位が487件、31位以下が36件、表示されなかったもの82件です。1位のものはありません。
- 654件は1つの入力だけに、99件は2つの入力に出ました。

### v2の知られている偏り

- **ラベルはモデルが付けたものです。** 人は1件も確かめていません。2人目の確認は、同じ系統のモデルによる抜き取り（次の節）だけです。誤りが混じっている可能性があります。
- **見たのは提案の一部です。** 表示された`invalid`の提案と、上位8件の`low_quality`の提案が中心です。規則が`unknown`や`context_dependent`とした候補（82万件あまり）は見ていません。規則が拾わない誤りは入っていません。
- **種類が偏っています。** 753件すべてが語を割った表記か、文字種の混ざった表記です。数の誤りはありません。422件は既存の正例から作った入力（`fixture`）に出たものです。
- **同じ読みが多いです。** もじゅー、すきー、そふぁーなど、少ない読みに多くの候補が集まっています。
- **順位の高い負例がありません。** 1位に出た負例は0件です。
- **同じ収集が1回だけです。** エンジンを変えると、候補は変わります。

### v2の抜き取り確認（2027-01-02、モデル）

`invalid`のラベルを無作為に50件選び、ラベルを見ずに判断してから突き合わせました。**確かめたのはモデル（Claude、claude-opus-5-5）で、人ではありません。** 持ち主が、人の代わりにClaudeが確かめてよいとしました。ラベルを付けたのも同じ系統のモデル（`claude-model-review`）なので、独立した確認ではありません。結果は`Data/quality/negative-dataset-v2/audit-2027-01-02.json`にあります。ラベルは1件も変えていません。

選び方（seed `20270102`）：

- 対象は`labels.train.jsonl`と`labels.development.jsonl`の910件です（`invalid` 753件、それ以外157件）。holdoutなどの閉じた組は開いていません。
- 各レコードに、`"20270102|分け方|読み|表記"`（分け方は`train`か`development`）のSHA-256（16進の小文字）を付け、昇順に並べます。
- `invalid`のものを先頭から50件、それ以外（`context_dependent`・`unknown`）を先頭から20件、対照として選びます。
- 判断する表は、`"blind|キー"`のSHA-256の昇順に70件を並べ、読みと表記だけを載せました。組、ラベル、scope（ラベルがわかるため）、提案、根拠、レビューの理由は載せていません。
- 道具は`jq`と`shasum -a 256`だけです。

```sh
cd Data/quality/negative-dataset-v2
for s in train development; do
  jq -r --arg s $s '[$s, .reading, .surface, .label] | @tsv' labels.$s.jsonl
done | while IFS=$'\t' read -r s r w l; do
  printf '%s\t%s\t%s\t%s\t%s\n' "$(printf '%s' "20270102|$s|$r|$w" | shasum -a 256 | cut -c1-64)" "$l" "$s" "$r" "$w"
done | LC_ALL=C sort > /tmp/keyed.tsv
awk -F'\t' '$2=="invalid"' /tmp/keyed.tsv | head -50   # 50件
awk -F'\t' '$2!="invalid"' /tmp/keyed.tsv | head -20   # 対照20件
```

判断を1件1行で先に書いて保存し、そのあとでラベルを読みました。

| 組 | 件数 | 一致 | 一致率 |
| --- | --- | --- | --- |
| `invalid` | 50 | 50 | 100%（Wilsonの95%区間 92.9〜100%） |
| 対照 | 20 | 4 | 20% |

対照の内訳は、`context_dependent`→`context_dependent` 4件、`context_dependent`→`invalid` 6件、`unknown`→`invalid` 10件です（左がラベル、右が伏せた判断）。

読み方：

- 選んだ`invalid`の中に、伏せた判断で「使ってよい」とされたものはありませんでした。
- ただし伏せた判断はレビューより厳しく、対照20件のうち16件を`invalid`としました。なので「`invalid`を付けすぎていない」ことの裏付けにはなりますが、対照の中にまだ負例が残っているかどうかはわかりません。

食い違い（16件、すべて対照）：

| 表記 | ラベル | 伏せた判断の理由 | ラベルの理由 |
| --- | --- | --- | --- |
| タナか、でパート周辺、でバッグを手伝いマス、でパートにも取りましょう | `context_dependent` | 語を文字種で割った壊れた表記 | 助詞が付いた形として読める |
| 確認しマシた、設定しマシた | `context_dependent` | 語尾の中にカタカナが混ざる | わざとカタカナで書く形 |
| 作歌ー、須岐ー | `unknown` | 外来語に漢字を当てた | 語・名前に長音を付けた形 |
| 会議たとんウ者、出張炭ウ者、スレとラン周辺、タンまt、朝日ラボr | `unknown` | 表記が壊れている（朝日は「あさひ」で読みとも合わない） | 打ち間違いか入力の途中 |
| ムズか、ドットねっと、覇悪怒ウェア | `unknown` | 語として成り立たない | 語かもしれない、迷う |

どれも、レビューの決まり（「迷えば`unknown`か`context_dependent`」）と、伏せた判断の厳しさの違いです。ラベルを見たあとでも、覇悪怒ウェアと朝日ラボrは`invalid`がよいと考えますが、変えていません。

### v2の作り直し方

```sh
Q=Packages/target/release/ime-quality-rs
D=build/quality/negative-v2/quality.sqlite3
$Q --database $D init
$Q --database $D import --repository
$Q generate --count 10000 --seed 2027 --include-prefixes --output build/quality/negative-v2/inputs-10000.jsonl
$Q --database $D import inputs build/quality/negative-v2/inputs-10000.jsonl
$Q --database $D collect --input build/quality/negative-v2/inputs-10000.jsonl --jobs 4   # 約5分
$Q --database $D classify
$Q --database $D review --write build/quality/negative-v2/review-invalid.tsv --label invalid --sort impact --limit 5000
$Q --database $D review --write build/quality/negative-v2/review-low.tsv --label low_quality --sort impact --limit 5000
# 表に判断を書く（v2ではモデルが書いた）
$Q --database $D review --read build/quality/negative-v2/review-invalid.tsv --reviewer claude-model-review
$Q --database $D review --read build/quality/negative-v2/review-low.tsv --reviewer claude-model-review
$Q --database $D export --output build/quality/negative-v2/export
```

- 入力は、同じ版・`--seed`・`--count`ならいつも同じです。
- 候補は、同じエンジン・モデル・辞書・設定・コードでなければ同じになりません。ハッシュは`negative-dataset-v2.json`の`run`にあります。
- 判断ごと移すには、`Data/quality/negative-dataset-v2/`を`import labels`で取り込みます。v1のラベルと同じデータベースに取り込むと、人とモデルのラベルが混ざるので、別のデータベースを使ってください。

### v2のSHA-256

| ファイル | SHA-256 |
| --- | --- |
| `labels.train.jsonl` | `70bd3e254589cccd3399ccbeb3de4502918e019436b1927e69832e72ee1fe395` |
| `labels.development.jsonl` | `abf34fab102a08855bbc9f8b3bc757ea9639601531ed49dae9f312739281c27b` |
| `labels.holdout.jsonl`（空） | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `protected.jsonl` | `551b7dda1aa7bbfde09b1b2a3627c2d1bdd57531617a9d2ef2cdf916ed304811` |
| `manifest.json` | `da795265a2bb5df9e251da800db6e738b6e5c8ef1cc9c6890e8104a76cd52fe9` |
| 入力 `build/quality/negative-v2/inputs-10000.jsonl` | `6b7b80dd726e96d553b4da333d72b0fd32b868ab4cb37bb58a201beeb4997a34` |
| `Data/default-candidate-exclusions.tsv`（取り込んだとき、345行） | `d158063e4100546842e7efbe23e21199c3e63b6514fc72d8edf654e67004c012` |

### v2の次の一歩

- モデルが付けた`invalid`を除外リストに入れるかどうか。入れる前に、閉じた組（holdoutなど、まだ使っていないもの）で何を確かめるかを前もって決め、その結果を見て持ち主が決めます。このプルリクエストでは入れていません。
- 人が一部を確かめるかどうか（たとえば無作為に選んだ100件）。モデルによる50件の抜き取りは済んでいます（上の「v2の抜き取り確認」）。
- 表示されなかった`invalid`の提案2,109件と、残りの`low_quality`の提案のレビュー。

## v2.1

v2のうち`invalid`でない157件（`context_dependent` 66件、`unknown` 91件）を、**言語モデル**がもう一度レビューした版です（2027-01-02）。件数とハッシュは[`negative-dataset-v2.1.json`](../Data/quality/negative-dataset-v2.1.json)にあり、ファイルは`Data/quality/negative-dataset-v2.1/`にあります。v2（`Data/quality/negative-dataset-v2/`）は比べるために1バイトも変えずに残しています。

**v2.1のラベルも、人が確かめたものではありません。** 候補のレビューを人の代わりにClaudeがしてよいと、持ち主が2027-01-02に決めています。それに従い、モデル（`claude-opus-5-5`、`claude-model-review`）がレビューしました。v2のラベルを付けたのも同じ系統のモデルなので、独立した確認ではありません。

### v2.1で変えた理由

v2の抜き取り確認（上の「v2の抜き取り確認」）で、対照20件のうち16件が、ラベルを見ない判断では`invalid`でした。v2のレビューは「迷えば`unknown`か`context_dependent`」としていたので、負例を控えめに付けすぎていました。

### v2.1のレビューの方法

- 対象はv2の`labels.train.jsonl`と`labels.development.jsonl`のうち、`invalid`でない157件すべてです。holdoutなどの閉じた組は開いていません。
- 157件を`"blind21|分け方|読み|表記"`のSHA-256の順に並べ、読みと表記だけを見て、1件1行でラベルと理由を先に書いて保存しました。そのあとでv2のラベル、提案、根拠を読んで突き合わせました。読んだあとで変えた判断は0件です。
- 道具は`jq`と`shasum -a 256`だけです。
- 1件ずつの判断（v2のラベル、伏せた判断、最後の判断、理由）と決まりは、`Data/quality/negative-dataset-v2.1/rereview-2027-01-02.json`にあります。

決まり：

- `invalid`：その読みに対して出してはいけない変換。語を文字種や別の語で割ったもの（でパート、でバッグ、タンま、イン他）、活用の中にカタカナが入ったもの（しマシた、手伝いマス、借りマs）、外来語の代わりに漢字や漢字の語に長音を付けたもの（隙ー、作家ー、目盛ー）、音に漢字を当てたもの（覇悪怒ウェア、朶雲ロード）、読みと表記が合わないもの（「あさか」に朝日）、ローマ字が残ったもの、意味をなさない組み合わせ。
- `context_dependent`：実際の文脈で正しいもの。カタカナの名前や語に助詞・接尾辞・だが付いたもの（キムら、フジさん、ヤマだ、シズか）、人が実際に書く、語全体のカタカナ（イイですか、からクル）、名前に「だー」、くだけた「〜んだー」（加恋だー、枯れんだー）、名字に長音を付けた呼びかけ（江良ー）、カタカナの名字に「家」（アン家）。
- `unknown`：本当に決められないものだけ。

### v2.1で変わったもの

| v2 → v2.1 | 件数 | 例 |
| --- | --- | --- |
| `context_dependent` → `invalid` | 37 | でパート周辺、でバッグを手伝いマス、確認しマシた、涼しいサラだ、タナか、とビラ |
| `unknown` → `invalid` | 79 | 隙ー、作家ー、目盛ー、出張炭ウ者、覇悪怒ウェア、朝日ラボr、借りマs、イン他 |
| `unknown` → `context_dependent` | 11 | 加恋だー、華蓮だー、離れんだー、江良ー、須木ー、明日アン家 |
| 変わらない `context_dependent` | 29 | キムら、フジさん、ヤマだ、どうすればイイですか、東京からクル |
| 変わらない `unknown` | 1 | 一緒にウエ（入力の途中で、ウエブのはじめかもしれない） |

| | v2 | v2.1 |
| --- | --- | --- |
| `invalid` | 753 | 869 |
| `context_dependent` | 66 | 40 |
| `unknown` | 91 | 1 |
| 合計 | 910 | 910 |

- 116件が`invalid`になりました。提案の内訳は、`low_quality`の`mixed-kana` 70、`invalid`の`split-loanword` 36、`low_quality`の`split-loanword-into-words` 10です。
- 負例は869件、230の読みになりました。trainが775、developmentが94です。理由の内訳は、外来語を割ったもの686、1語の中でひらがなとカタカナが混ざるもの150、外来語を別の語の並びに割ったもの33です。
- v2で`invalid`だった753件と`protected.jsonl`は、1バイトも変えていません。
- 見直した157行は、どれも新しい`review.id`を持ち、`review.reason`が`model review (claude-opus-5-5, 2027-01-02), v2.1 re-review:`で始まり、v2のラベルで終わります。
- 範囲（`scope`）はすべて未決定（`null`）のままです。**除外リストには1件も入れていません。** 入れるかどうかは、閉じた組で前もって決めた確認をしてから、持ち主が決めます。
- 新しく加わった116件の表示順位は測っていません。

### v2.1の作り方

v2のファイルの157行を、判断の表から`jq`で置き換えて書き出しました。行の形は道具の書き出し（`export`）と同じで、`manifest.json`の`id`も同じ方法（`id`を除いたmanifestの正規形のSHA-256）で計算しました。`ime-quality-rs import labels Data/quality/negative-dataset-v2.1`で910件を取り込めることを確かめています。v2とv2.1は同じ読み×表記に別のラベルを持つので、同じデータベースには取り込めません。

### v2.1のSHA-256

| ファイル | SHA-256 |
| --- | --- |
| `labels.train.jsonl` | `50381f18309e00aff057d92f8cdd499e886c575c1aaed9fcf19cfe57cb2e617d` |
| `labels.development.jsonl` | `4c24ef56b6fbda6b3cf788ca2506d9df97e0a5b0da7953197919ec4afa0d704c` |
| `labels.holdout.jsonl`（空） | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `protected.jsonl`（v2と同じ） | `551b7dda1aa7bbfde09b1b2a3627c2d1bdd57531617a9d2ef2cdf916ed304811` |
| `manifest.json` | `55082ce2f5a1ed7a456932639efe3c9f84029d625ec21b063c2fb572e97f6c1b` |
| `rereview-2027-01-02.json` | `3fbb490cebfa14bc0e77e09fd76d21b11ad1ba6f7f1f34481582ac01927cbd43` |

## 固定holdoutでの比較（#70）

#70の完了条件の「固定holdoutで既存版と比べる」です。v2・v2.1を作るときに、holdoutは決めていませんでした（`labels.holdout.jsonl`は空で、holdoutの読みには提案もレビューもありません）。そこで、**測る前に**、比べる組と、比べ方と、どうなれば良いとするかをここに書き、この節だけを先にコミットしました。結果はこの下の「結果」に書き、ここは書き換えません。

### 前もって決めたこと（2027-01-02、測る前）

**組（固定holdout）**

- v2の入力（`generate --count 10000 --seed 2027 --include-prefixes`、SHA-256 `6b7b80dd…`）のうち、`split`が`holdout`の2,042件から、benchmark-v1（`--seed 42`の1,000件）のどれかと読みが同じ入力を除いたものです。benchmark-v1のholdoutの部分は、局所コストの判断にもう使っているためです（[局所コスト](local-costs.md)）。
- 候補は、v2の収集（`run-43a295bf98ae`）で、その入力に人へ見せた一覧（`suggestion`、`conversion`、`handover`）の先頭8件です。
- この組は、v1・v2・v2.1のどれを作るのにも使っていません。holdoutの読みは分類もレビューもせず、ラベルもありません。語の分け方は種によらず同じなので、v2.1の負例（すべて`train`か`development`の読み）と同じ読み×表記は、作りの上では出ないはずです。
- 入力はこのプロジェクトで作った語の組み合わせで、validity-nextのrelease・closedの組（公開の文章から取った文）とは出どころが違います。それらの組は開いていません。
- 入力の一覧（`build/quality/negative-v2/holdout/holdout.json`）を、`Data/quality/dataset-uses.json`に`release`の組として記録し、この比較に1回だけ使います。

**比べるもの**

- **既存版（A）**：今のアプリの状態です。除外リスト`Data/default-candidate-exclusions.tsv`（345行、SHA-256 `d158063e…`。v1の負例154件を含む）と、今の妥当性の判定（`Data/candidate-validity.json`）。v2の収集はこの状態で行ったので、集めた一覧がそのままAです。
- **新しい版（B）**：Aに、v2.1の`invalid` 869件を、読みと表記の完全一致で、範囲`everywhere`として足したもの（仮に足したとき）。Aの一覧からその候補を抜き、後ろの候補を繰り上げた先頭8件をBとします。実際の除外リストには足しません。

**測るもの**

1. Bが先頭8件から抜く場所の数と、違う候補の数（3つの見せ方ごと）。入力の`family`ごとにまとめたブートストラップ（`stats::bootstrap`、seed 70、1,999回、95%）で、場所あたりの割合の範囲を付けます。
2. 害：抜いた場所のうち、その入力の答えか、正例・許容表記・保留中の候補（`protected.jsonl`と同じ出どころ）にあるもの。
3. 効き目：抜いた場所のうち、下の判定で`invalid`のもの。
4. 背景：`conversion`の先頭8件の、まだ判定されていない場所から`sample`と同じ方法で無作為に選んだ300候補（seed 70）を判定し、Aの上位8件の不正の割合（Invalid@8）を`estimate`と同じ方法（Wilsonの95%区間）で出します。標本で`invalid`とした候補のうち、Bが抜くものの割合もWilsonの区間付きで出します（Aは集めた一覧がすでにAなので、作りの上で0です）。

**判定**

- 判定するのは、人ではなく言語モデル（Claude、`claude-opus-5-5`）です。持ち主が、#70の判断をClaudeがしてよいとしました（2027-01-02）。
- 表には読みと表記だけを載せ、どちらの版が抜くかは載せません。Bが抜く候補（あれば）は標本の300候補に混ぜ、同じ表で判定します。ラベルは`valid`、`invalid`、`unsure`です。判定を書いて保存してから、突き合わせます。
- この判定は測るためだけのものです。除外リストにも、負例のデータにも入れません。

**どうなれば良いとするか**

- **Bが良い**：害が0件で、抜いた場所に`valid`と判定したものがなく、効き目が1件以上。
- **Bが悪い**：害が1件以上か、抜いた場所に`valid`と判定したものがある。
- **差がない**：Bが抜く場所が0件か、抜いたものがすべて`unsure`。
- 作りの上では「差がない」になると見込んでいます。完全一致の負例は、その読みの外には効かないためです。
- どの結果でも、除外リストには何も足しません。足すかどうかは持ち主が決めます。

### 結果（2027-01-02）

`ime-quality-rs negative-holdout`で測りました。結果のファイルは[`negative-dataset-holdout.json`](../Data/quality/negative-dataset-holdout.json)です。

**判定は「差がない」です。** 前もって決めたとおりで、見込みとも同じでした。

| | |
| --- | --- |
| 組 | holdoutの2,042件から、benchmark-v1と読みが同じ78件を除いた1,964件（241の`family`）。`holdout.json`のSHA-256 `401bc7ca9d0a6f3fffb1f04ddc6c14d27962aac9db18fbd62750261be4dcdba7` |
| 台帳 | `Data/quality/dataset-uses.json`に`release`の組として記録し、この比較の1回で`finished`にしました。もう決めるためには使えません |

| 見せ方 | 先頭8件の場所 | Bが抜く場所 | 違う候補 | 害 | 場所あたりの割合（ブートストラップ95%） | 繰り上がって入る候補 |
| --- | --- | --- | --- | --- | --- | --- |
| `suggestion` | 12,739 | 0 | 0 | 0 | 0/12,739（0〜0） | 0 |
| `conversion` | 15,420 | 0 | 0 | 0 | 0/15,420（0〜0） | 0 |
| `handover` | 15,420 | 0 | 0 | 0 | 0/15,420（0〜0） | 0 |

背景として、`conversion`の先頭8件のうち、まだ判定されていない13,382か所から300候補を選んで判定しました（言語モデルによる判定、読みと表記だけを見て）。

| | 件数 |
| --- | --- |
| `invalid` | 144 |
| `valid` | 126 |
| `unsure` | 30 |

- **Aの上位8件の不正（Invalid@8）は46.3%（Wilsonの95%区間 41.1〜51.4%）と見積もりました。** 判定済みの不正の場所は0か所で、残りの13,382か所に標本の割合（53.3%、47.4〜59.2%）を掛けたものです。#75の固定1,000件の見積もり（49.1%）と近い値です。
- 標本で`invalid`とした144候補のうち、Bが抜くものは0件（Wilsonの95%区間 0〜2.6%）です。Aも、作りの上で0件です。
- 不正の多くは、同音の漢字で文の意味が壊れたもの（麻から、来襲ログ、機能部屋）、語の途中で漢字やカタカナに割れたもの（皆おしましょう、見直しマス、7800エン）、数のあとの字の誤り（8月7に血、12字45分、58任）でした。v2.1の負例の中心である外来語を割った表記は、ほとんどありませんでした。

読み方：

- v2.1の負例は、読みと表記の完全一致でしか効きません。holdoutの読みには1件も当たらず、足しても、見たことのない読みの候補は良くも悪くもなりません。負例のデータの値は、その読みの中にしかありません。
- 害もありませんでした。足すことで、holdoutの答えや正例が消えることはありません。
- 見たことのない読みの不正（holdoutの上位8件の約半分）を減らすには、完全一致の除外ではなく、一般化する方法（妥当性の判定や、規則）が要ります。
- この結果で、除外リストには何も足していません。

判定の表（`build/quality/negative-v2/holdout/sample.judged.tsv`、SHA-256 `ff9303c333d4cce6cc7d3a5623f5a527b124b9d29149e4f9f5454348575b11d9`）は、測るためだけのもので、Gitには入れていません（`build/quality/evaluation-labels/`と同じ扱い）。

作り直し方：

```sh
Q=Packages/target/release/ime-quality-rs
D=build/quality/negative-v2/quality.sqlite3
$Q --database $D negative-holdout draw --run run-43a295bf98ae   # 組を台帳に記録して開き、判定の表を書く
# build/quality/negative-v2/holdout/sample.tsv の label に valid、invalid、unsure を書く
$Q negative-holdout compare --labels build/quality/negative-v2/holdout/sample.judged.tsv
```

この組は使い終わったので、`draw`はもう一度は開きません（台帳が断ります）。

## 公開してよいかのレビュー（v1・v2・v2.1、2027-01-02）

#70の完了条件の「公開可否のレビューを済ませ、未知・疑義のあるデータは公開から除外する」です。v1では書き出しのときに済ませていました（上の「出どころと利用条件」）。v2とv2.1も含めて、ファイルの**すべての行**を見直しました。レビューしたのは言語モデル（Claude、`claude-opus-5-5`）で、持ち主が#70の判断をClaudeがしてよいとしています。

| | 行 | 出どころが1つ以上ある行 | manifestにない出どころ | 出どころの種類と利用条件 | 外した行 |
| --- | --- | --- | --- | --- | --- |
| v1 | 1,804（ラベル154、守る候補1,650） | 1,804 | 0 | 自作の入力1つと、リポジトリのファイル3つ。すべてMIT | 0 |
| v2 | 14,634（ラベル910、守る候補13,724） | 14,634 | 0 | 同じ（入力は`--seed 2027`のもの）。すべてMIT | 0 |
| v2.1 | 14,634（ラベル910、守る候補13,724） | 14,634 | 0 | v2と同じ。すべてMIT | 0 |

- 出どころは、ラベルの行では`sources`、守る候補の行では`source`です。どの行の出どころも、そのフォルダの`manifest.json`の`sources`にあり、種類は`synthetic`か`repository`、利用条件はすべてMITです。`licensed`（外から取り込んだもの）はありません。
- 書き出しで外した候補（`left_out`）は、3つとも0件です。
- 行の中に、メールアドレス、`/Users/`などの個人のパス、URLはありません（`@`、`/Users`、`/private`、`http`を探して0件）。レビューした人の呼び名は、v1が`myzkey`（154行）、v2・v2.1が`claude-model-review`（910行ずつ）だけです。
- 実際に打った文字、入力の履歴、ほかのIMEの出力、外の文章はありません。入力は`Data/quality/vocabulary.tsv`の語の組み合わせで、候補の表記はエンジンの出力です（上の「公開のライセンス」）。
- `audit-2027-01-02.json`と`rereview-2027-01-02.json`にも、個人のパスやメールアドレスはありません。

**出どころが不明なもの、利用条件に疑いのあるものはありませんでした。公開から外したものは0件です。** ラベルが`unknown`の行（v2で91、v2.1で1）は「モデルが決められなかった」というラベルで、出どころや権利の疑いではないので、そのまま残しています。

確かめ方（どのフォルダでも同じ）：

```sh
d=Data/quality/negative-dataset-v2.1
cat $d/labels.*.jsonl $d/protected.jsonl | jq -r '(.sources // [.source])[]' | sort | uniq -c
jq -r '.sources[] | [.name, .kind, .license] | @tsv' $d/manifest.json
cat $d/labels.*.jsonl $d/protected.jsonl | grep -c -E '@|/Users|/private|https?://'   # 0
```

## #70の完了条件

| 条件 | 状態 |
| --- | --- |
| 実際のrun | 済み。1,000件（`run-6a11e6057f0d`）と10,000件（`run-43a295bf98ae`、v2） |
| 承認済みの負例・正例データv1 | 済み。負例154件、守る候補1,562件。v2はモデルのレビューで、負例753件。v2.1はv2の残り157件をモデルが見直し、負例869件（どちらも除外リストには入れていない） |
| データカード、manifest | この文書と`negative-dataset-v1.json`、`negative-dataset-v2.json`、`negative-dataset-v2.1.json` |
| ライセンス | MIT。`Data/quality/negative-dataset-v1/`、`Data/quality/negative-dataset-v2/`、`Data/quality/negative-dataset-v2.1/`に置いた |
| 件数の実測 | 済み（この文書）。2027-01-02に、v1・v2・v2.1のファイルの行数がmanifestの件数と同じこと（1,804、14,634、14,634行）と、各ファイルのSHA-256がmanifestのものと同じことを確かめた |
| 固定holdoutで前の版と比べる | 済み（2027-01-02）。測る前に比べ方を決めてコミットし、v2のholdoutから作った1,964件の組で、v2.1を足した版（B）と今のアプリ（A）を比べた。判定は「差がない」（Bが抜く場所0、害0、標本の不正144件のうちBが抜くもの0件、Wilsonの95%区間 0〜2.6%）。組は台帳に記録して使い終えた（上の「固定holdoutでの比較」） |
| 公開してよいかのレビュー | 済み。v1・v2・v2.1のすべての行の出どころを確かめ、manifestにないもの、MITでないもの、個人の情報は0件。外した行は0件。GitHubのリポジトリで公開し、外には出さない（持ち主が決めた）（上の「公開してよいかのレビュー」） |

前にできていたもの：収集（[#63](https://github.com/myzkey/oreoreime/issues/63)）、規則の分類（[#64](https://github.com/myzkey/oreoreime/issues/64)）、レビューと書き出し（[#66](https://github.com/myzkey/oreoreime/issues/66)）、除外リストへの反映と154件の追加（[#67](https://github.com/myzkey/oreoreime/issues/67)）、評価と比較（[#68](https://github.com/myzkey/oreoreime/issues/68)）、CIの検査（[#69](https://github.com/myzkey/oreoreime/issues/69)）。言語モデルに聞く分類（[#65](https://github.com/myzkey/oreoreime/issues/65)）は、Rustに移したときになくなりました。v1のラベルには使っていません。
