# 日常入力のシナリオ

打ったキーと、その後に見えるべきものを並べた回帰テストです（#284）。読みを1つ渡して候補を測る[品質の道具](quality-tool.md)とちがい、未確定の表示・候補の選択・確定・アプリの切り替えまで、キーの順に確かめます。

- データ: `Tests/Fixtures/input-scenarios.json`
- 実行するもの: `Tests/InputScenarios`（`swift test`と`EngineContractTests`の両方から使います）

## 何を確かめるか

本番と同じ`InputSession`に、アプリと同じ境界からキーを渡します。見るのも、アプリと候補ウインドウに届いたものだけです。

| 見るもの | 意味 |
| --- | --- |
| `marked`・`phrases` | 入力中の文字と文節。直している文節は`[ ]`で囲みます |
| `panel`・`candidates`・`includes`・`excludes`・`selected` | 候補ウインドウ。`candidates`は先頭から順に比べます |
| `committed`・`text` | アプリに入った文字の列と、入力欄の全文 |
| `calls` | エンジンに尋ねた読み。続けて同じ読みを尋ねた分は1回と数えます |
| `learned` | 覚えた確定の数。保護された入力欄の確定は数えません |
| `mode`・`direct`・`latin`・`private` | メニューバーの表示、直接入力、一時的な英字入力、プライベート入力 |
| `handled` | 最後のキーを使ったか、アプリに渡したか |

手順の書き方は次のとおりです。

- `type`: 文字を続けて打ちます。大文字はShiftと一緒です。途中で答えを待たないので、速い入力になります。
- `keys`: `space`、`shift+left`、`control+shift+r`のような名前を空白で区切ります。1つごとに、始まった処理が終わるのを待ちます。
- `choose`: その表記の候補まで↓・↑で進みます。
- `app`: 別のアプリの新しい入力欄に移ります。`secure`・`private`: 保護された入力欄、プライベート入力を切り替えます。
- `hold`・`asked`・`release`: エンジンの答えを止め、尋ねられるのを待ち、読みごとに返します。答えの届く順を決めるためのものです。

カバーする場面（`covers`）は、短文・長文・日英混在・編集中の削除・候補選択・部分確定・文節の伸縮・再変換・高速入力・非同期の完了順・アプリの切り替え・保護入力・プライベート入力・ライブ変換・数字・定型文・取り消し・モードの切り替え・記号・計算です。どの場面にもシナリオがあることを、テストが確かめます。

## 2つの実行

| | エンジン | 実行 |
| --- | --- | --- |
| 小さな決まったデータ | シナリオに書いた語を返す代わりのエンジン（`"engine": "mock"`、既定） | `swift test`（`Scripts/test.sh --swift`） |
| 本物のエンジン | アプリと同じworker（`"engine": "real"`） | `Scripts/test.sh --engine`、または`swift run -c release EngineContractTests --scenarios Tests/Fixtures/input-scenarios.json --output build/qa/input-scenarios.json` |

本物のエンジンには、`cargo xtask configure-engine`で作った設定を`OREOREIME_ENGINE_CONFIG`で渡します。辞書とモデルが要るので、CIでは動かしません。

## 失敗の分け方

違いは`composition`（入力中の文字）・`candidates`・`commit`・`engine`・`learning`・`mode`・`key`・`timing`（5秒たっても終わらない）・`scenario`（書いたとおりに進められない）に分けて、手順の番号と一緒に出します。

まだできないことは`known`に、Issueの番号・予想する失敗の種類・理由を書きます。

- そのとおりに失敗すれば、テストは通ります。成功としては数えません。
- 別の種類で失敗したとき、または通るようになったときは、テストが失敗します。通るようになったら`known`を消してください。

今の`known`は、かな入力で打ったパス（`./src/api.ts`）と、日本語の中の英語の名前（#266）です。

回帰を見逃さないことも確かめています。

- シナリオの最後の確定の期待を1つずつ書き換えると、どれも`commit`の失敗になります。
- キーを落とす壊れた入力メソッドでは、失敗が出ます。

## 配布文書の入力例

`documented`には、文書のファイルと、その文書にある文をそのまま書きます。テストは、その文が文書に残っていることを確かめます。入力例を文書から消したり言い換えたりしたときは、シナリオも直します。今は`docs/input.md`・`docs/snippets.md`・`docs/private-input.md`の例を確かめています。

## 対象と、確かめていない範囲

- 対象: macOS 15以降。入力メソッドの中身（`InputSession`）と、アプリ側の入力欄の動き（文書・選択範囲・置き換え）を模したものです。
- 実機のアプリとの間（IMKit、入力ソースの切り替え、標準のパスワード欄）は`Scripts/test-input-method.sh`が受け持ちます。
- ブラウザ、ターミナル、Electronのアプリ、他社製アプリのパスワード欄は、自動では確かめていません。置き換えに対応しないアプリでの確定の取り消しと再変換も、ここでは確かめていません。
- 候補ウインドウの見た目は`Scripts/test-candidate-panel.sh`が確かめます。

## シナリオの足し方と変え方

1. 文はすべて自分で作ります。実際に誰かが入力した文、ログ、個人の情報は使いません。
2. `Tests/Fixtures/input-scenarios.json`にシナリオを足します。`id`は重ならないようにし、`covers`は上の場面から選びます。
3. `swift test --filter InputScenarioTests`で確かめます。本物のエンジンのシナリオを変えたときは、`EngineContractTests --scenarios`も流します。
4. 期待を変えるのは、動きを意図して変えたときだけです。理由をPRに書きます。まだ直せない違いは、期待を変えずに`known`にします。

テストの出力と`build/qa/input-scenarios.json`に入るのは、データにある作った文だけです。
