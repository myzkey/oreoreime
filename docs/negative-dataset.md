# 自前の負例・正例データ v1

変換エンジンが実際に出した候補のうち、人が「誤り」と確かめたもの（負例）と、除いてはいけないもの（正例）をまとめたデータの説明です（[#70](https://github.com/myzkey/oreoreime/issues/70)）。件数とハッシュは[`negative-dataset-v1.json`](../Data/quality/negative-dataset-v1.json)にあります。道具の使い方は[変換候補の品質ツール](quality-tool.md)にあります。

公開の文章から作る評価用の文の組（[評価用の文の組](quality-datasets.md)）とは別のものです。

## 今の状態（2027-01-01）

- 1,000件の入力で1回集め、規則で提案を付け、200件を人が見て、154件を負例として承認しました。
- 154件は、すべて除外リスト（`Data/default-candidate-exclusions.tsv`）に入り、アプリに効いています（[683d861](https://github.com/myzkey/oreoreime/commit/683d861)）。
- 10,000件の収集と、そのレビューはまだです。
- 固定のholdoutで、前の版と比べることはしていません。benchmark-v1のholdoutは、局所コストの判断に2回使っています（[局所コスト](local-costs.md)）。もう一度使うかどうかは、このプロジェクトの持ち主が決めます。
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
Q=Packages/IMEQuality/target/release/ime-quality-rs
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

## #70の完了条件

| 条件 | 状態 |
| --- | --- |
| 実際のrun | 済み。1,000件（`run-6a11e6057f0d`）。10,000件はまだ |
| 承認済みの負例・正例データv1 | 済み。負例154件、守る候補1,562件 |
| データカード、manifest | この文書と`negative-dataset-v1.json` |
| ライセンス | MIT。`Data/quality/negative-dataset-v1/`に置いた |
| 件数の実測 | 済み（この文書） |
| 固定holdoutで前の版と比べる | まだ。holdoutの使い方を持ち主が決める |
| 公開してよいかのレビュー | 済み。出どころはすべてMITで、外した候補は0件。GitHubのリポジトリで公開し、外には出さない（持ち主が決めた） |

前にできていたもの：収集（[#63](https://github.com/myzkey/oreoreime/issues/63)）、規則の分類（[#64](https://github.com/myzkey/oreoreime/issues/64)）、レビューと書き出し（[#66](https://github.com/myzkey/oreoreime/issues/66)）、除外リストへの反映と154件の追加（[#67](https://github.com/myzkey/oreoreime/issues/67)）、評価と比較（[#68](https://github.com/myzkey/oreoreime/issues/68)）、CIの検査（[#69](https://github.com/myzkey/oreoreime/issues/69)）。言語モデルに聞く分類（[#65](https://github.com/myzkey/oreoreime/issues/65)）は、Rustに移したときになくなりました。v1のラベルには使っていません。
