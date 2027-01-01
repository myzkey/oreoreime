# 変換の途中を観測する（QualityProbe）

作り物の入力をアプリと同じ部品に通し、それぞれの段階で候補がどうなっているかを取り出す、開発者用のプログラムです。変換、並べ替え、除外はここでは行いません。アプリには入りません。

```sh
swift build -c release --product QualityProbe
cargo build --release --locked --manifest-path Packages/IMEQuality/Cargo.toml
Packages/IMEQuality/target/release/ime-quality-rs probe --keys de-ta      # キーを1つずつ打つ
Packages/IMEQuality/target/release/ime-quality-rs probe --reading でーた   # 読みをそのまま入れる
```

変換エンジンの用意（`build/engine/EngineRuntime.json`）が要ります。

## 何を見るか

| 段階（stage） | 中身 |
| --- | --- |
| `decoder` | 探索の結果。モデルで並べる前 |
| `ranked` | エンジンの答え。モデルで並べた後 |
| `presented` | ルールと除外を通し、日付や英字などを足して、最初に見せる候補 |
| `corrected` | 打ち間違いの候補を足して見せ直したもの。変わったときだけ |

| 聞き方（mode） | 中身 |
| --- | --- |
| `diagnostic` | エンジンへ直接、いつも100件 |
| `suggestion` | 入力中の候補 |
| `conversion` | 変換キー。入力中の候補は出さない |
| `handover` | 入力中の候補が出ているときに変換キーを押す |

- `limit`は、エンジンに頼んだ件数です。アプリは30件から始め、使える候補が9件に満たないと60件、100件と頼み直します。
- 候補は順位の順です。`presented`の先頭8件が、最初のページです。画面の描画そのものは`Scripts/test-candidate-panel.sh`で確かめます。
- `handover`では、出ている候補をそのまま引き継ぐので、エンジンには聞きません。
- 由来（origin）は、`search`（探索）、`kana`、`symbol`、`emoji`、`loanword`、`date`、`calculation`、`address`、`kaomoji`、`typed`（打った英字）、`correction`（打ち間違い）です。エンジンの答えで、`diagnostic`の100件にないものは`engine`になります。
- 「kaigis」のように、かなになっていない文字が残るときは、入力中は「かいぎ」、変換キーでは「かいぎs」が対象です。
- 候補が0件なのと、失敗したのは別です。失敗には`error`が付きます。

## いつも同じ結果にするために

- 時計は2026年1月15日12時（日本時間）で止めています。
- 学習、辞書、ルール、定型文はどれも空です。利用者のデータベースは開きません。
- 時間は`diagnostic`だけに付けます。ほかはエンジンが直前の答えを覚えているので、速さとしては使えません。速さは[性能の測り方](performance.md)で測ります。

## やりとりの形

標準入力に1行に1つのJSONを書くと、同じ順で1行ずつ返します。最初の1行は版の知らせです。形は`Tools/QualityProbe/Observation/Messages.swift`にあります。

```json
{"id": "1", "keys": "de-ta", "modes": ["diagnostic", "suggestion"]}
{"cancel": "1"}
```

エンジンが時間内に答えないと、その入力だけを失敗にして次へ進みます。入力を閉じると終わります。品質ツールは`Packages/IMEQuality/src/probe.rs`から使います。

## 欲しい表記がどこで消えたかを見る

```sh
Packages/IMEQuality/target/release/ime-quality-rs explain でーた デー多
```

```text
でーた → デー多
  made of: デー (でー, 1.) | 多 (た, 9.)
  search:  not among 100
  conversion left out by the search, or by a rule of the search
```

作った読みと欲しい表記を1つずつ渡すと、次を順に調べて、聞き方ごとに一番手前で消えた場所を示します。何も保存しません。

| 場所 | 意味 |
|---|---|
| `not-made` | 辞書の語と、読みそのままの字を組み合わせても作れない |
| `not-searched` | 探索が上限で簡単な答えに切り替えたので、どこで消えたかはわからない |
| `search` | 作れるのに、探索の100件に残らない。枝刈りと、探索の中の規則（外来語を割った表記など）は区別しない |
| `ranking` | 探索には残ったが、並べ替えで、聞いた件数より下になった |
| `app` | 並べ替えの後にはあるが、アプリが出さない。除外、利用者のルール、件数の上限など |
| `shown` | 出ている。何番目かも示す |

`made of`は、作れる組み合わせのうち辞書の費用が一番低いものです。探索が実際に選ぶ道とは限りません。かっこ内の番号は、その読みの同音語の中で探索が取る順番です。同音語の数を絞っている設定では、絞らなければ作れるかどうかも示します。

探索のプログラムには、トレースを付けた要求に`"explain": "表記"`を加えたときだけ、この調べを頼めます。通常の変換では何もしません。

## 段階ごとに、どこで、なぜ消えたかを診断する

```sh
Packages/IMEQuality/target/release/ime-quality-rs diagnose でーた --expect デー多
Packages/IMEQuality/target/release/ime-quality-rs diagnose --set build/quality/sentences/development.json --output build/quality/diagnosis.json
```

```text
でーた → デー多
  lost at: search-rule: taken away by a rule of the search
  cause:   fragment-composition: made of fragments: a piece of katakana and a single kanji (whole borrowed words)
  path:    デー (でー, dictionary, 名詞-普通名詞) | 多 (た, dictionary, 形容詞-一般)
  search:  not among 8; held to it, it costs 106.1, the last kept 204.1
  ranks:   search -, features -, neural -, orthography -, consensus -, validity -, worker -, app -
  first:   データ [search] データ (でーた, dictionary, 名詞-普通名詞); one-word
  costs:   98.9 against 28.3; more for lexical +23.8, spelling +19.5, neural +17.1
  limits:  beam 512, heldBeam 8192, pool 512, nodes 1000000, budgetMilliseconds 20000, neural 128
```

`explain`より細かく、次の段階を順に調べます。何も保存しません（`--output`を付けたときだけ、`build/`の下の新しいファイルに結果を書きます）。作った読みか、`--set`で渡した[読み, 表記]の組だけを使います。アプリの入力や履歴は読みません。

| 段階 | 調べ方 |
|---|---|
| `lattice` | 辞書の語と読みそのままの字で作れるか（`explain`と同じ） |
| `search` | 探索が並べ替えに渡す候補（`pool`、512件まで）に残るか |
| `features` | 並べ替えの重みのうち、探索の特徴量の分だけで並べた順 |
| `neural` | それにニューラルの費用を足した順 |
| `orthography`、`consensus` | 表記をまとめる処理と、合議の後の順 |
| `validity` | 妥当性の判定（`validity.py`）で後ろに回した後の順 |
| `worker` | 名前、記号、絵文字を入れた後。エンジンの答え |
| `app` | アプリが変換で最初に見せる候補（プローブ） |

`features`から`worker`までは、変換の本体がPythonだったとき、`stages.py`が`worker.py`の関数を同じ順に呼んで再現していました。Pythonの本体は消したので、今はこの道を通りません。再現した答えがエンジンの答え（プローブの`diagnostic`の`ranked`）と違うときは、`ranking`として段階を分けません。Rustの本体で動かしているときは、途中の順を外から見る方法がないので、`features`の次は`worker`です。その間で消えたものは`ranking`とします。

探索の段階では、通常の探索のあと、同じ読みをもう一度、欲しい表記だけを作る道に絞って探します（幅は8192）。こうすると、表記の費用（語ごと、特徴量ごと）がわかり、次を区別できます。

- `beam`：探索が残した最後の候補より安いのに残らなかった。枝刈りで消えた
- `search-rule`：最後まで届いたが、探索の規則（外来語を割った表記、1字だけのカタカナ）で除かれた
- `search-score`：探索が残すどの候補よりも高い

探索が時間（`--budget`、標準で最大の20秒）か作業の上限に届いたときは、`unknown`（`limit-reached`）とし、どこで消えたかは言いません。使った上限は`limits`に出します。

原因（`cause`）は次のどれかです。

| 原因 | 意味 |
|---|---|
| `missing-entry` | 辞書にない語（未知語）。カタカナを辞書にない字で作るときもこれ |
| `reading-mismatch` | 語は辞書にあるが、別の読み |
| `homophone-limit` | 探索が取る同音語の数を超える |
| `fragment-composition` | カタカナの断片と漢字1字の組み合わせ（デー多、サー馬ー） |
| `segmentation-connection` | 切り方が違い、接続の費用で負けた |
| `homophone-context` | 切り方は同じで、語が違う。文脈で区別できなかった同音語 |
| `spelling-variant` | 書き方の違い。かなと漢字、または`Data/orthographic-variants.tsv`で提案中の書き換え |
| `score` | 切り方が違い、接続以外の費用で負けた |
| `beam`、`search-rule` | 上の探索の段階と同じ |
| `display-policy` | エンジンは1位にしたが、アプリが出さないか、下げた |
| `limit-reached` | 上限に届いたのでわからない |

`Data/orthographic-variants.tsv`で承認された書き換えをした表記は、正解として扱います（`sentences`と同じ）。

最初に見せた候補が違うときは、それがどう作られたかも示します。語ごとの読みの範囲、品詞、由来（`dictionary`、`kana`、`kana-run`、`as-typed`、`number`、探索以外の`kana`・`symbol`・`emoji`やアプリの由来）と、特徴量×重みとニューラルの費用です。品詞は、表記全体を形態素解析辞書で読んだときのもので、切り方が違う語はその語だけで読んだものです。Rustの本体では出ません。

`--set`では、段階と原因ごとの件数と、違う候補の形（`fragment`、`dictionary-words`、`not-dictionary`など）を数えます。1,500文で数分かかります。

探索のプログラムには、トレースを付けた要求に`"explain"`を加えたときだけ、この絞った探索を頼めます（`"budget"`でミリ秒を指定）。通常の変換では、探索がこれを使っていないかを確かめるだけで、記録もしません。

## 日常の文をまとめて測る

```sh
Packages/IMEQuality/target/release/ime-quality-rs sentence-sets
Packages/IMEQuality/target/release/ime-quality-rs sentences build/quality/sentences/development.json
```

`sentence-sets`は、モデルの学習から外したTatoebaの20分の1（`oreoreime-trainer everyday-models`と同じ決め方）から、読みが4〜16字で漢字を含む文を選び、2つに分けて`build/quality/sentences/`に書きます。

- `development.json`（1,500文）：原因の分析と改善の方針を決めるのに、すでに使った文です。
- `holdout.json`（残り）：まだ誰も見ていない文です。変更を採用するかどうかを最後に決めるときだけ使い、外れた文を見て直すことはしません。

確認用の文を一度判断に使ったあとは、まだ使っていない文で決め直せるよう、`fresh-sentences`で新しい確認用の組を作れます。

```sh
Packages/IMEQuality/target/release/ime-quality-rs fresh-sentences \
  --used build/quality/sentences/development.json build/quality/sentences/holdout.json build/data/local-costs/training.json
```

同じ20分の1のうち、`sentence-sets`が取らない読み（4字未満と17〜24字）の文から選びます。4字未満はすべて、17〜24字は`--count`文（標準3,000）を`--seed`（標準2027）で選びます。`--used`に渡した組と、読み・文のどちらかが同じものは入れず、重なれば何も書かずに止まります。`build/quality/sentences/fresh-holdout.json`と、出どころ（Tatoebaの番号、元のファイルと除いた組のSHA256、決め方、字数ごとの件数）を書いた`fresh-holdout.manifest.json`を作ります。一度作ったら上書きしません。

新しい確認用の組も、一度判断に使えば使用済みです。次の組は、使った組を`--used`に足し、`--name`で別の名前を付けて作ります（名前には`holdout`を入れます。学習のプログラムは、名前に`holdout`がある組で学びません）。`--longest`で、17字より長い読みの上限を変えられます（標準24字、最大256字）。

```sh
Packages/IMEQuality/target/release/ime-quality-rs fresh-sentences \
  --used build/quality/sentences/development.json build/quality/sentences/holdout.json \
         build/quality/sentences/fresh-holdout.json build/data/local-costs/training.json \
  --name fresh-holdout-2 --longest 256 --count 100000
```

`sentences`は、各文を読みのまま一度に入力し、変換で出た候補を3通りに数えます。Top1、Recall@8、Recall@100です。アプリが見せるのは30件ほどなので（上の`limit`）、ここでのRecall@100は、見せた一覧のどこかに正解があった数です。

| 数え方 | 正解とするもの |
|---|---|
| `exact` | Tatoebaの表記そのものだけ。これまでの数え方と同じです |
| `approved` | それに加えて、`Data/orthographic-variants.tsv`で承認された書き換えをした表記 |
| `proposed` | 提案中の書き換えも含めたもの。参考で、結果としては使いません |

`Data/orthographic-variants.tsv`の1行は、どちらも正しい2通りの書き方です（`下さい`と`ください`など）。書き換えは両向きに、何か所でも組み合わせて行います。`guard`が`not-after-kanji`の行は、漢字の直後では書き換えません（`自分から`の`分から`を`わから`にしないため）。各行に根拠（`basis`）を書き、`status`は人が見て`approved`か`rejected`にします。それまでは`proposed`のままで、`approved`の数には入りません。提案した行のうち、どれが何文の1位を変えるかも示すので、影響の大きい行から見られます。

かなにすると別の語とも読める組は加えません。たとえば`着いた`と`ついた`は、`付いた`とも読めます。同音語の取り違えを、表記の違いとして数えてしまうためです。
