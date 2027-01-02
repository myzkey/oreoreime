# 変換候補の品質ツール（ime-quality）

v1とv2を比べるための、公開の文章から作る文の組と、その使用の記録は、[評価用の文の組](quality-datasets.md)にあります。

人が確かめた負例・正例のデータv1と、言語モデルがレビューしたv2の説明（件数、出どころ、レビューの方法、偏り、作り直し方）は、[自前の負例・正例データ v1・v2](negative-dataset.md)にあります。

候補の品質を測り、不自然な候補を集めて直すための、開発者用のコマンドです。アプリには入りません。

## 準備

プログラムは`ime-quality-rs`（Rust、`Packages/IMEQuality`）の1つです。リポジトリの中で実行します。先に作っておきます。

```sh
cargo build --release --locked --manifest-path Packages/IMEQuality/Cargo.toml
Packages/IMEQuality/target/release/ime-quality-rs --help
```

このページのほかに、[`probe`、`explain`、`diagnose`、`sentences`、`sentence-sets`、`fresh-sentences`](quality-probe.md)、[`ab`](v2-ab.md)、[`dataset`](quality-datasets.md)、[`proper-nouns`、`place-names`、`name-list`、`proper-noun-entries`](proper-nouns.md)の命令があります。

前はPythonで書いた`ime-quality`でした（[#141](https://github.com/myzkey/oreoreime/issues/141)）。そのデータベース、測定ファイル、基準、書き出したラベル、記入中の表は、そのまま使えます。`generate`の出す中身、収集のID、規則の版と提案のIDも同じです。違うのは次の点です。

- 手元の言語モデルに聞く分類（`classify --strategy hybrid`、`llm`）はありません。前に付けたモデルの提案が残っていれば、`proposals`と`review`には出ます。
- 使い方を間違えたときの説明の文。終了コードは同じ2です。
- `--output`を`--out`のように縮めては書けません。`collect`の`--stage`、`--mode`、`--split`のほかは、同じオプションを2回書くと断ります。
- 割合の分子が0か1のとき、JSONとページに`false`や`true`と出ることがありました。いつも数を出します。測定ファイルの中身とハッシュは変わりません。
- `sentence-sets`と`fresh-sentences`は、`fugashi`の入ったPythonがなくても動きます。UniDicの読みは、`build/data/engine/orthography`の辞書を直接読んで付けます。結果は同じです。
- `collect`、`diagnose`、`ab`は、Rustの変換の本体で動きます（[詳しく](v2-ab.md#変換の本体)）。
- 新しい収集の記録（`manifests`）に、Pythonの版は入りません。
- `collect`の`--timeout`に0以下を書くと、始める前に断ります。前は、始めてから落ちました。
- 壊れたbzip2のファイルと、同じ監査をもう一度出そうとしたときの終了コードは、6ではなく3と4です。

Pythonの`Tools/IMEQuality`は、テストも含めて消しました。最後に残っていた`stages.py`は、変換の本体がPythonのときの`diagnose`だけが使っていました（[#134](https://github.com/myzkey/oreoreime/issues/134)）。道具も、Pythonの本体の設定（`EngineRuntime.json`）は受け取りません。

残っていたデータの`datasets.json`と`vocabulary.tsv`は、`Data/quality/`に移しました。古い場所の`Tools/IMEQuality/...`と書いたファイルは、書き換えていません。

- `dataset-plan.json`と`dataset-manifest.json`: 作った組が計画のハッシュを持っているので、変えると組を作り直すことになります。`Tools/IMEQuality/vocabulary.tsv`は、道具が`Data/quality/vocabulary.tsv`と読み替えます。
- `v2-adoption.json`の説明文にある`ab.py`: 今は`ime-quality-rs ab`です。このファイルは、それだけのプルリクエストでしか変えません。

入力の生成器はRustだけです（`generate.rs`、`keys.rs`）。Pythonのほうは、使っていた学習がなくなったので消しました。

今あるのは、データベース、入力の生成、[変換の途中の観測](quality-probe.md)と[消えた段階と原因の診断](quality-probe.md#段階ごとにどこでなぜ消えたかを診断する)、候補の収集、規則による分類、レビューと書き出し、除外リストへの反映、評価と比較、変更ごとの自動検査です。

## 使い方

```sh
Packages/IMEQuality/target/release/ime-quality-rs init                  # 作業用データベースを作る（build/quality/quality.sqlite3）
Packages/IMEQuality/target/release/ime-quality-rs import --repository   # 今の除外リスト、正例、許容表記を取り込む
Packages/IMEQuality/target/release/ime-quality-rs validate              # 誤りと矛盾を探す（何も変えない）
Packages/IMEQuality/target/release/ime-quality-rs validate --repository # データベースなしで、リポジトリのファイルだけを調べる
Packages/IMEQuality/target/release/ime-quality-rs status                # 件数
Packages/IMEQuality/target/release/ime-quality-rs backup FILE           # 新しいファイルに写す
Packages/IMEQuality/target/release/ime-quality-rs restore FILE          # 写しに戻す。今のデータベースは別の名前で残る
Packages/IMEQuality/target/release/ime-quality-rs migrate               # 前の版のデータベースを新しくする。元のファイルは残る
Packages/IMEQuality/target/release/ime-quality-rs schema                # 表の定義
```

どのコマンドでも`--database`、`--config`、`--json`が使えます。設定ファイルはJSONで、今は`{"database": "…"}`だけを書けます。終了コードは`--help`にあります。

## 入力を作る

```sh
Packages/IMEQuality/target/release/ime-quality-rs generate --count 1000 --seed 42 --include-prefixes   # 小さな確認用
Packages/IMEQuality/target/release/ime-quality-rs generate --count 10000 --seed 42 --include-prefixes --output build/quality/inputs-10000.jsonl
Packages/IMEQuality/target/release/ime-quality-rs import inputs build/quality/inputs.jsonl
```

- `Data/quality/vocabulary.tsv`の、このプロジェクトのために書いた語を組み合わせます。既存の正例と許容表記も使います。保留中の表記は答えに入れません。
- 種類は、一般語、外来語、IT・業務用語、固有の英字名、地名と人名、同音異義、会話、複合語、文、打ち間違い、数・日付・計算、記号です。内訳は`….manifest.json`に残ります。
- `--include-prefixes`を付けると、3割が入力の途中になります。途中のものには答えを付けません。かなになっていない英字は`unfinished`に分けます。
- `accepted`は「正しいとわかっている表記」です。ここにない候補が誤りとは限りません。打ち間違いでは、打とうとした語が入ります。
- 機械的に組み合わせるので、不自然な文もあります。日本語としての自然さを測る材料には向きません。
- 同じ版・`--seed`・`--count`なら、いつも同じ内容です。確認用の1,000件は`Tests/Fixtures/quality-inputs-smoke.manifest.json`と比べてテストします。
- 取り込むときは、もう一度作って1文字ずつ比べます。書き足したファイルは断ります。

### 学習・開発・holdout

語のまとまり（表記ゆれ、同じ読み、ほかの語を含む語）ごとに、`train`、`development`、`holdout`のどれかに分けます。文は、同じ側の語だけで作ります。`--seed`を変えても、語の属する側は変わりません。

**`holdout`は最後の比較にだけ使います。** 分類、除外リスト選び、学習には使いません。今の除外リストは既存の正例を見ながら選んだので、それに関わる語はすべて`train`です。

作った後に、同じ読み・表記・語・途中の入力が2つの側にまたがっていないかを別に調べ、見つかれば出力しません。3文字未満の短い語が、たまたまほかの読みに含まれる場合は調べません。

## 候補を集める

```sh
swift build -c release --product QualityProbe      # 先に、観測用のプログラムを作る
Packages/IMEQuality/target/release/ime-quality-rs collect --input build/quality/inputs.jsonl            # 1,000件
Packages/IMEQuality/target/release/ime-quality-rs collect --input build/quality/inputs-10000.jsonl      # 10,000件
Packages/IMEQuality/target/release/ime-quality-rs collect --input build/quality/inputs-10000.jsonl --resume  # 止めた後の続き
Packages/IMEQuality/target/release/ime-quality-rs runs                  # これまでの収集の一覧。IDを付けると、その内訳
```

- 受け付けるのは、`generate`が作ったファイルだけです。取り込みと同じ照合をします。実際に打った文、入力履歴、ほかのIMEの出力は使えません。
- 1つの入力の結果は、まとめて1回で保存します。途中で止めても、強制終了しても、書きかけは残りません。`--resume`で残りだけを集めます。
- `--resume`は、エンジン、モデル、辞書、設定、コード、入力、オプションがすべて同じときだけ続けられます。違えば、何が変わったかを示して断ります。前の結果に混ざることはありません。同じ条件でもう一度集めるときは`--again`を付けます。
- 失敗した入力は`--retries`回（標準は2回）やり直し、だめなら失敗として残して先へ進みます。5件続けて失敗すると、エンジンの異常とみなして止まります。`--resume`は失敗した入力も聞き直します。
- `--limit`は、エンジンに直接聞く`diagnostic`だけの上限です（標準は100）。アプリと同じ経路では、アプリが決めた件数を聞きます。`presented`と`corrected`は、アプリが日付や訂正の候補を足すので、その件数を超えることがあります。
- 「候補なし」は`empty`、「失敗」は`error`として保存します。まだ聞いていないものには行がありません。かなが1文字もない途中の入力は聞くものがないので、内訳に別に数えます。
- `--stage`、`--mode`、`--split`で範囲を絞れます。`--jobs`はエンジンを同時にいくつ動かすかで、1つごとにモデルをメモリに読み込みます。
- 開発に使っているMacでは、1,000件で約1分、データベースは約80 MBでした。10,000件は、その10倍ほどを見込んでください（未計測）。空き容量を確かめてから始めます。
- 終了コードは、失敗した入力が残れば1、途中で止めたときは130です。

## 候補を分類する

```sh
Packages/IMEQuality/target/release/ime-quality-rs classify                          # 最後に集めた候補に、分類の提案を付ける
Packages/IMEQuality/target/release/ime-quality-rs proposals --label invalid          # 先に見るべき順に一覧にする
Packages/IMEQuality/target/release/ime-quality-rs proposals --reason conflict        # 正例と食い違うもの
```

**付けるのは提案だけです。** 人が承認したラベル、除外リスト、アプリの動作は変わりません。承認済みの候補には提案を付けません。

| 理由 | 提案 | 意味 |
| --- | --- | --- |
| `accepted`、`accepted-variant`、`listed` | `valid`など | 正例、許容表記、アプリの外来語・人名・絵文字の一覧にある |
| `excluded` | `invalid` | 今の除外リストに当てはまる |
| `conflict` | `unknown` | 正しいとされているのに、除外リストや下の規則に当たる。人が見る |
| `held` | `unknown` | 保留中 |
| `split-loanword` | `invalid` | 1語の外来語を漢字などで割り、語にならないかなが残る（でーた → デー多、さーばー → サー馬ー） |
| `split-loanword-into-words` | `low_quality` | 1語の外来語を、別の語の並びに割っている |
| `number-changed` | `invalid` | かなが数字になり、打った数が変わる（1がつ10にち → 1月102血） |
| `mixed-kana` | `low_quality` | 1語の中で、ひらがなとカタカナが混ざる（せみなー → セミなー） |
| `loanword`、`dictionary-word`、`dictionary-spelling`、`as-typed` | `valid`など | エンジンの辞書にある1語、または打ったままのかな |
| `same-reading`、`other-word-in-place` | `context_dependent` | 同じ読みの別の語（円陣と猿人）、または正しい文の一部を別の語にしたもの |
| `made-by-…` | `context_dependent` | 計算、日付、住所、絵文字、記号、訂正など、アプリが作った候補。否定はしない |
| `composed`、`rare-word`、`not-in-dictionary`、`typed-letters` | `unknown` | 規則では決められない |

- 辞書にない、めったに使わない、文字種が混ざっている、というだけでは`invalid`にしません。
- 根拠（割れた語、分け方など）は`evidence`に残ります。確からしさの数値は、測っていないので付けません。
- 規則、辞書、正例などから版を決めます。同じ版でやり直しても、何も増えません。版が変わると新しい提案を足し、前の提案も残します。規則を変えたときは、`classify.rs`の`VERSION`を上げます。
- `holdout`の読みは、分類にも根拠にも使いません。打ちかけの英字が付いた読み（あさからs）も同じです。
- 並び順は、正例との食い違い、除くかもしれない候補、表示される位置、出てきた入力の数の順です。
- 正例・許容表記・外来語・人名の一覧を1つも否定しないことを、エンジンがある環境のテストで確かめています。

## 人が確認する

```sh
# 表で確認する。件数が多いときに向く
Packages/IMEQuality/target/release/ime-quality-rs review --write build/quality/review.tsv --label invalid --sort reading --limit 500
Packages/IMEQuality/target/release/ime-quality-rs review --read build/quality/review.tsv --reviewer NAME
# 端末で1件ずつ確認する
Packages/IMEQuality/target/release/ime-quality-rs review --reviewer NAME --label invalid
# これまでの判断を見る、取り消す
Packages/IMEQuality/target/release/ime-quality-rs history でーた
Packages/IMEQuality/target/release/ime-quality-rs history --withdraw ID --reviewer NAME --reason 理由
```

表では、左の4列だけを書き込みます。UTF-8のタブ区切りのまま保存してください。

| 列 | 書くもの |
| --- | --- |
| `decision` | `approve`（提案どおり）、`relabel`（別のラベルにする）、`reject`（提案は誤り）、`abstain`（決められない）。空なら後回し |
| `label` | `relabel`のときの新しいラベル |
| `scope` | `invalid`と`low_quality`を、どこで効かせるか。`everywhere`（すべての変換）、`suggestions`（入力中の候補だけ）、`ranking`（順位を下げるだけ）。空なら未決定で、**どこにも使いません** |
| `reason` | 理由。`approve`では省けます |

- 1行でも誤りがあれば、表の全体を取り込みません。同じ表を2回読んでも、二重にはなりません。
- 表を書き出した後に、その候補の判断や提案が変わっていたら断ります。
- 正例、許容表記、保留中の候補は、`invalid`や`low_quality`として承認できません。除外リストにある候補は、`valid`として承認できません。
- 判断は追記だけで、書き換えも削除もしません。取り消しも、1つの記録として残ります。
- `--reviewer`には、メールアドレスではなく短い呼び名を使います。書き出したファイルにも載ります。

## 承認したものを書き出す

```sh
Packages/IMEQuality/target/release/ime-quality-rs export --output build/quality/export     # 新しいフォルダに書き出す
Packages/IMEQuality/target/release/ime-quality-rs import labels build/quality/export       # 別のデータベースに取り込む
```

- `labels.train.jsonl`、`labels.development.jsonl`、`labels.holdout.jsonl`に、承認したラベルだけが入ります。提案だけのもの、却下、未決は入りません。
- `protected.jsonl`は、除いてはいけない候補（正例、許容表記、保留中）です。
- `manifest.json`に、件数、ハッシュ、出典とライセンス、分類に使った規則の版が入ります。同じ判断からは、いつも同じ内容ができます。
- 公開できない出典の候補は書き出さず、件数だけを`left_out`に残します。
- 取り込むときはハッシュを照合し、取り込み先に違う判断があれば、全体を断ります。取り消しなどの履歴は書き出しません。履歴ごと移すには`backup`を使います。

## 除外リストに反映する

```sh
Packages/IMEQuality/target/release/ime-quality-rs build-filter            # 何が増えるかを見る。何も書き換えない
Packages/IMEQuality/target/release/ime-quality-rs build-filter --write    # 除外リストと、そこから作るSwiftのファイルを書き換える
git diff Data Packages/IMECore/Sources/Domain
```

- 加えるのは、人が`invalid`、`everywhere`として承認した候補と、`invalid`か`low_quality`、`suggestions`として承認した候補だけです。いつも、読みと表記の完全一致で加えます。
- 除外リストの`scope`列が、効く場所です。`everywhere`の行は、どの変換でも出しません。`suggestions`の行は、入力中の候補とライブ変換で出さないだけで、変換キーや↓を押せば候補に戻ります。そのとき選んでいた候補は、選ばれたままです。
- 範囲が`suggestions`の行は、`import`で品質のデータベースに取り込みません。変換キーで出せば正しい表記なので、誤りとしては扱いません。
- `low_quality`で範囲が未決定のもの、`ranking`、`holdout`の読み、すでに除外されているものは加えず、件数だけを示します。
- 正例、許容表記、保留中の候補、アプリのテストが期待する表記、外来語・人名・絵文字の一覧にあるもの、読みそのものが混ざっていれば、何も書かずに止まります。
- 手で書いた行は、順番も内容も変えません。このツールが加えた行の`source`は`ime-quality:`と判断のIDです。`history`で経緯をたどれます。
- 判断を取り消してからもう一度実行すると、その行だけが消えます。
- 2つのファイルは、両方書けたときだけ置き換わります。このページのほかの命令がリポジトリの中に書くのは、`gate --record`の記録だけです。
- 反映は、差分を見てからプルリクエストで行います。アプリでは、利用者が固定・登録・許可した表記が、この除外より優先されます。`suggestions`の行は、利用者が一度でも選んだ表記や、優先にした表記も隠しません。

## 使ってよいデータ

- 自作の入力と、利用条件を確かめたデータだけを使います。**実際に打った文字、学習履歴、ほかのIMEの出力は使いません。**
- `~/Library`（Windowsでは`AppData`）の中は、読み書きを断ります。OreoreIMEのユーザ辞書や学習履歴もここにあります。
- 自分が作ったデータベースかどうかを、開く前にファイルの先頭で確かめます。
- リポジトリの中で書き込めるのは`build/`だけです。Gitには入りません。
- リポジトリの外のファイルを取り込むときは、`--license`と`--origin`が要ります。

これらは間違いを防ぐためのものです。別の場所へ写した個人のデータまでは見分けられません。

## 保存するもの

| 表 | 中身 |
| --- | --- |
| `sources` | データの出典、利用条件、公開してよいか、ファイルのSHA-256 |
| `source_records` | 出典に書いてあるとおりの内容。原文も残す |
| `inputs` | 変換に使う入力 |
| `runs` | 1回の実行と、エンジン・モデル・辞書・設定・コード・入力のハッシュ |
| `retrievals` | 1回の問い合わせと結果。行がない＝まだ聞いていない、`empty`＝候補なし、`error`＝失敗 |
| `observations` | 返ってきた候補。順位は1から |
| `proposals` | 規則による分類の提案 |
| `reviews` | 人の判断。足すだけで、書き換えも削除もできない |
| `manifests` | 実行などの条件の記録 |

- 候補は「読み×表記」で数えます。読みのそろえ方はアプリの`CandidateKey`と同じで、`Tests/Fixtures/reading-normalization.json`を使って両方をテストします。表記はNFCにそろえるだけで、`Ａ`と`A`は別のものとして扱います。
- 段階（`decoder`、`ranked`、`presented`、`corrected`）と聞き方（`diagnostic`、`suggestion`、`conversion`、`handover`）の意味は[こちら](quality-probe.md)にあります。
- 同じ結果をもう一度入れても増えません。同じ条件で違う結果は断ります。失敗だけは、後から成功した結果に置き換えられます。

## ラベル

`valid`（正しい）、`valid_variant`（許容する表記）、`invalid`（誤り）、`low_quality`（不自然）、`context_dependent`（文脈による）、`unknown`（わからない）の6つです。

**提案は、人が承認するまで何にも使いません。** 正例や許容表記にある候補は、`invalid`や`low_quality`として承認できません。

取り込んだファイルはラベルにしません。正例は`accepted`、許容表記は`variant`、判断を保留しているもの（`deferred-do-not-delete`）は`held`、除外リストは`excluded`として、そのまま置きます。

## 検査の内容

ファイルの破損、表の定義、参照先のない行、改行や制御文字、読みのそろえ方、順位の抜け、重複した除外、正例・許容表記・保留と除外の衝突、承認したラベルとの矛盾を調べます。誤りがあれば終了コード1、警告だけなら0です。

## 上限

ファイルは64MiB、1つのファイルの記録は100万件、1つの文字列は1,000文字までです。

## 表を変えるとき

`Packages/IMEQuality/src/store.rs`の`MIGRATIONS`の末尾に足します。前の項目は変えません（変えればテストが落ちます）。知らない版のデータベースは、開かずに断ります。

## 評価して比べる

```sh
Packages/IMEQuality/target/release/ime-quality-rs evaluate --dataset benchmark-v1                    # 最後の収集を測り、測定ファイルに残す
Packages/IMEQuality/target/release/ime-quality-rs baseline previous build/quality/measurement-….json.gz   # 比較の基準として名前を付ける
Packages/IMEQuality/target/release/ime-quality-rs compare build/quality/measurement-….json.gz --baseline previous
Packages/IMEQuality/target/release/ime-quality-rs report build/quality/measurement-….json.gz --baseline previous --format html --output build/quality/report.html
```

`benchmark-v1`は、`generate --count 1000 --seed 42 --include-prefixes`と同じ1,000件です。`Data/quality/datasets.json`にハッシュを固定しています。生成器や語彙を変えて中身が変わったときは、測るのを断るので、新しい名前を付けます。

### 数字の読み方

- どの割合にも分子と分母が付きます。分母が0なら割合は出しません。
- **誤りの割合は、判定済みの候補だけで計算します。** 誰も判定していない候補の数は`+n?`で示します。未判定が多いうちは、誤りの割合が低くても「誤りが少ない」とは言えません。「Known in the first 8」が、判定済みの割合です。
- 除外リストに足した候補は、足した後に0件になって当然です。効果を見るときは、正解の順位、候補不足、holdoutも合わせて見ます。
- 正解の割合の分母には、エラーと候補なしも入ります。候補が消えて良くなったように見えることはありません。
- 「Right answer」は、その入力の答えが出たかです。答えのない途中の入力は分母に入りません。答えの一覧にない正しい表記は、外れとして数えます。
- 「Right ones taken away by the app」は、エンジンが返した正しい候補のうち、アプリが一覧から外した割合です。
- 3つの列は、入力中の自動表示（automatic）、変換キー（manual）、自動表示から変換に移ったとき（automatic, then manual）です。訂正候補がある場合は、足した後の一覧を見ます。エンジンだけの結果と途中の段階、種類ごとの内訳は、レポートと`--json`にあります。
- アプリが出すのは30件ほどなので、「100件以内」を文字どおりに見られるのは、エンジンだけの結果（engine alone）です。
- 時間は、読み込みが終わったエンジンに、それぞれの読みを初めて聞いたときのものです。起動直後の時間は含みません。速さの合否は[性能の測り方](performance.md)で決めます。

### 比べ方

- データセットか収集のオプションが違えば、比べずに断ります。エンジン、モデル、辞書、設定、コードの違いは、何が変わったかを示して比べます。測った環境が違うか分からないときは、時間を比べられないと書きます。
- 判定は、両方とも新しい側のラベルで行います。ラベルを足しただけで、良くなったり悪くなったりはしません。
- 次のどれかがあれば悪化とし、終了コードを1にします。誤りと分かっている候補が上位8件に入った、上位8件の正しい候補が消えた、答えが上位8件から外れた、1位の正解が減った、候補がなくなった、エラーか失敗が増えた。
- 新しく出た未判定の候補と、誤りが消えて繰り上がった候補は、一覧にするだけです。良し悪しは人が見て決めます。
- **`holdout`は別に集計し、変わった候補は件数だけを出します。** 中身を見て除外を選ばないためです。

基準は`build/quality/baselines/`に置かれます。`baseline`でしか作れず、同じ名前には上書きできません。環境変数`CI`があるとき、失敗した入力が残る測定、途中で止めた収集からは作れません。測定ファイルは、書いた後に変わっていれば読みません。

## 表示される不正な候補を見積もる

評価に使う負例は、アプリの除外リストと同じです。そのため、表示された候補は、それで判定すると不正なものが必ず0件になります。除外リストに入っていない不正な候補が、どれだけ表示されているかを見積もるには、まだ判定されていない候補を無作為に選び、人が判定します。

```sh
Packages/IMEQuality/target/release/ime-quality-rs sample MEASUREMENT --output build/quality/evaluation-labels/v1-conversion.tsv
# labelの列に valid、invalid、unsure のどれかを書く。空の行は判定していないものとして扱う
Packages/IMEQuality/target/release/ime-quality-rs estimate MEASUREMENT --labels build/quality/evaluation-labels/v1-conversion.tsv
```

`sample`は、表示された先頭8件のうち判定されていない場所から、どの場所も同じ確率で選びます。同じ候補は1回だけ出します（既定は300件）。`estimate`は、既知の不正な候補に、標本で見つかった不正の割合を判定されていない場所の数に掛けたものを足し、Invalid@8の推定値とその95%の範囲（Wilsonの方法）を出します。`unsure`は割合の計算から外し、件数だけを示します。

この判定は測るためだけに使います。`build/quality/evaluation-labels/`のファイルは、除外リストを作る処理（`build-filter`、`export`、`review`、`import`）のどれも読みません。ここで不正と分かった候補を除外したいときは、通常の手順で別に確認します。そうしないと、測ったものを消すことになり、また見積もりが0に近づいてしまいます。

## 変更のたびに調べること

| 何を | どこで | 何が分かるか |
| --- | --- | --- |
| `ime-quality-rs validate --repository` | CI（`Scripts/test.sh`） | 除外リストと正例の矛盾、重複、形の誤り |
| `cargo xtask generate-default-exclusions --check` | CI | 除外リストと、アプリに入るSwiftのファイルの食い違い |
| `ime-quality-rs gate` | CI | アプリの変更で、誤りの候補が戻る、正しい候補が消える、候補が減る |
| `ime-quality-rs ab --fixed` | CI | CorpusIME v2がv1より1件も悪くなっていないか、v1に戻せるか（[比較と切り替え](v2-ab.md)） |
| `ime-quality-rs ab --behaviour`、`--ablation` | エンジンのあるMac、手動 | v1とv2（と段階を1つずつ変えたv2）の、入力途中の安定性、起動、取り消し、fallback、メモリ。開発用の文だけ（[ふるまい](v2-behaviour.md)） |
| `Scripts/test-quality.sh` | エンジンのあるMac | エンジン、モデル、辞書を変えたときの候補の質 |

速さとメモリの上限は[性能の測り方](performance.md)のとおりです。

### CIでの検査（gate）

CIにはモデルも辞書もありません。そこで、前にエンジンが返した答えを200件分`Tests/Fixtures/quality-gate/engine.jsonl`に残し、それを本物のアプリのコードに流します。結果を`expected.json`と比べます。4秒ほどで終わり、ネットワークも利用者のデータも使いません。

- **エンジン自体の良し悪しは、ここでは分かりません。** エンジン、モデル、辞書を変えたときは、`Scripts/test-quality.sh`を実行してください。CIが通っても、その代わりにはなりません。
- 毎回同じ結果になるので、許容差はありません。1件でも悪くなれば不合格です。次のどれかで不合格になります。
  - 誤りと分かっている候補が、上位8件に入った
  - 上位8件の正しい候補が消えた、答えが上位8件から外れた、1位・8件以内・一覧内の正解が減った
  - 候補がなくなった、8件に満たない入力が増えた、アプリが外した正しい候補が増えた
  - 正例または除外から項目を消した（除外から正例に移すのはかまいません）
- 除外を消しても、その候補は「誤り」のまま判定します。除外を消すだけで検査をすり抜けることはできません。
- ファイルの欠損や破損、観測用プログラムがない場合、答えのない入力がある場合も不合格です。
- 記録したのは生成した入力だけで、`holdout`は入れていません。どちらも読み込むたびに確かめます。
- 訂正候補と、入力途中の英字が残る場合は、記録した答えだけでは再現できないので調べません。
- 結果は`build/qa/quality-gate.html`に出ます。CIでは成果物として30日残ります。

意図した変更で不合格になったときは、記録し直してPRに含めます。理由と、`git diff`で見た変化をPRに書いてください。CIからは記録できません。

```sh
Scripts/test-quality.sh                                                      # 今のエンジンの答えを集める
Packages/IMEQuality/target/release/ime-quality-rs gate --record --database build/quality/runs/…/quality.sqlite3
git diff Tests/Fixtures/quality-gate
```

### 実際のエンジンでの測定

```sh
Scripts/test-quality.sh                       # 1,000件。約2分
Packages/IMEQuality/target/release/ime-quality-rs baseline before-change build/quality/runs/…/measurement.json.gz
Scripts/test-quality.sh --baseline before-change     # 変更した後に、もう一度
```

- エンジンがなければ終了コード6で止まり、合格にはなりません。
- 1回ごとに`build/quality/runs/日時/`へ、データベース、入力、測定、レポートを残します。約80 MBあり、自動では消えません。比べ終わったら、フォルダごと消してかまいません。基準にしたものは`build/quality/baselines/`に別に残ります。
- 同じエンジン、同じコードなら、時間以外は同じ結果になります。コミットとハッシュは測定に入っています。
- 10,000件では`benchmark-v1`にない入力も集めます。[候補を集める](#候補を集める)のコマンドを使ってください。`evaluate`が測るのは、そのうち`datasets.json`にあるデータセットの分だけです。
