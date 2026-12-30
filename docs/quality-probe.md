# 変換の途中を観測する（QualityProbe）

作り物の入力をアプリと同じ部品に通し、それぞれの段階で候補がどうなっているかを取り出す、開発者用のプログラムです。変換、並べ替え、除外はここでは行いません。アプリには入りません。

```sh
swift build -c release --product QualityProbe
Tools/IMEQuality/ime-quality probe --keys de-ta      # キーを1つずつ打つ
Tools/IMEQuality/ime-quality probe --reading でーた   # 読みをそのまま入れる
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

エンジンが時間内に答えないと、その入力だけを失敗にして次へ進みます。入力を閉じると終わります。Pythonからは`Tools/IMEQuality/ime_quality/probe.py`を使います。

## 欲しい表記がどこで消えたかを見る

```sh
Tools/IMEQuality/ime-quality explain でーた デー多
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

## 日常の文をまとめて測る

```sh
build/data/wiki-tools/bin/python Tools/IMEQuality/ime-quality sentence-sets
Tools/IMEQuality/ime-quality sentences build/quality/sentences/development.json
```

`sentence-sets`は、モデルの学習から外したTatoebaの20分の1（`add_sentences.py`と同じ決め方）から、読みが4〜16字で漢字を含む文を選び、2つに分けて`build/quality/sentences/`に書きます。

- `development.json`（1,500文）：原因の分析と改善の方針を決めるのに、すでに使った文です。
- `holdout.json`（残り）：まだ誰も見ていない文です。変更を採用するかどうかを最後に決めるときだけ使い、外れた文を見て直すことはしません。

`sentences`は、各文を読みのまま一度に入力し、変換で出た候補を3通りに数えます。Top1、Recall@8、Recall@100です。

| 数え方 | 正解とするもの |
|---|---|
| `exact` | Tatoebaの表記そのものだけ。これまでの数え方と同じです |
| `approved` | それに加えて、`Data/orthographic-variants.tsv`で承認された書き換えをした表記 |
| `proposed` | 提案中の書き換えも含めたもの。参考で、結果としては使いません |

`Data/orthographic-variants.tsv`の1行は、どちらも正しい2通りの書き方です（`下さい`と`ください`など）。書き換えは両向きに、何か所でも組み合わせて行います。`guard`が`not-after-kanji`の行は、漢字の直後では書き換えません（`自分から`の`分から`を`わから`にしないため）。各行に根拠（`basis`）を書き、`status`は人が見て`approved`か`rejected`にします。それまでは`proposed`のままで、`approved`の数には入りません。提案した行のうち、どれが何文の1位を変えるかも示すので、影響の大きい行から見られます。

かなにすると別の語とも読める組は加えません。たとえば`着いた`と`ついた`は、`付いた`とも読めます。同音語の取り違えを、表記の違いとして数えてしまうためです。
