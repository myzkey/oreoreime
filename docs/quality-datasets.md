# 評価用の文の組を作る

変換の良し悪しを測る文の組を、公開されている文章から作る道具です（[#136](https://github.com/myzkey/oreoreime/issues/136)）。Rustで書いた開発用の道具`ime-quality-rs`（`Packages/IMEQuality`）で、アプリには入りません。

- 作った文は`build/quality/datasets/`に置き、Gitに入れません。Gitに入れるのは、取り込み方、入手先、ハッシュ、件数、使った記録です。
- 評価だけに使います。**学習には使いません。**
- 実際の入力、変換の履歴、ほかのIMEの出力は使いません。

## 今の状態（2026-12-31）

- 1回だけ使う組（release）は18,343文です。[採用の条件](../Data/quality/v2-adoption.json)が求める15,762文と、8つの分類それぞれ513文を満たしています。
- releaseとregressionは、[採用の条件](../Data/quality/v2-adoption.json)にハッシュで登録しました。releaseは一度しか使えないので、`ime-quality-rs ab`に`--release`を付けたときだけ開きます。**v2の作り直し（[#137](https://github.com/myzkey/oreoreime/issues/137)）が終わり、試すものが決まるまで付けないでください。**
- 仕事の文は、会議の会話の翻訳と、モデルが書いたメールだけです。人が書いた公開のビジネスメールは見つかっていません。
- **モデルが書いたメールは、全文がこのリポジトリで公開されています。学習にも調整にも使ってはいけません。** 計画に書いた学習用のデータにこのメールが入ると、`dataset check`が失敗します。
- releaseとexternalでは、変換エンジンを一度も動かしていません。

## 組の種類

| 組 | 使い方 | 件数 |
| --- | --- | --- |
| `development.json` | 開発中に何度見てもよい | 3,850 |
| `regression.json` | リポジトリの固定の事例。悪くなっていないかを見る | 180 |
| `release-holdout.json` | 採用を決めるときに1回だけ使う | 18,343 |
| `reserve-holdout.json` | 次のreleaseのための残り。まだ使えない | 60,741 |
| `external-holdout.json` | ほかの組と出どころの違う文。別の文章でも同じ結果になるかを見る | 8,183 |
| `inspected.json` | externalと同じ出どころのうち、読みの確認に使った側。評価には使わない | 5,635 |

学習（Train）の組は作りません。外の文章は評価だけに使うと決めたためです。今ある学習用のデータは、重なりを調べる相手として`dataset-plan.json`の`existing`に書いてあります。

新しい判定の採用を決めるための組は、別の集まり（`--collection validity-next`）として作ります。出どころはウィキソース（文）、Wikidataの語彙素（単語）、国会会議録（会話）、厚生労働省とデジタル庁のウェブページ（仕事）で、この表の組とは重なりません。詳しくは[切り替える決まりの案](validity-next-adoption.md#新しい出どころ)にあります。

`ime-quality-rs ab`が読むのは、development・regressionと、`--release`を付けたときのrelease、`--external`を付けたときのexternalです。externalの結果は[参考にするだけ](v2-ab.md#ほかの出どころの文external)で、合否には使いません。

### 分類ごとの件数

かっこの中は、まとまり（下の「重なりを防ぐ」）の数です。

| 分類 | development | release | external |
| --- | --- | --- | --- |
| 会話 `conversation` | 700 (404) | 2,443 (1,474) | 4,000 (1,882) |
| 仕事 `business` | 250 (29) | 1,800 (104) | 0 |
| 単語 `word` | 450 (443) | 2,200 (2,164) | 0 |
| 一般 `general` | 900 (698) | 4,200 (3,093) | 694 (660) |
| 長文 `long`（読み25字以上） | 500 (449) | 2,600 (2,224) | 2,000 (1,637) |
| 固有名詞・用語 `name` | 450 (402) | 2,300 (1,977) | 89 (89) |
| 打ち間違い `typo` | 250 (250) | 1,100 (1,100) | 600 (600) |
| 英数字・記号の混在 `mixed` | 350 (273) | 1,700 (1,245) | 800 (658) |

足りないところ:

- releaseの会話は、予定の3,000文に557文届きません。
- externalには、仕事と単語がなく、固有名詞も89文だけです。分類ごとの判断には使えません。
- releaseの仕事の1,800文のうち、1,663文は会議の会話で、26の会議のまとまりに偏ります。残り137文はモデルが書いたメールです。

## 出どころ

ライセンスは2026-12-31に、それぞれの配布元で確かめました。URL、版、SHA-256、帰属の書き方は[`dataset-sources.json`](../Data/quality/dataset-sources.json)にあります。

| 名前 | ライセンス | 使う先 |
| --- | --- | --- |
| JMultiWOZ | CC BY-SA 4.0 | 会話 |
| Common Voice（Sentence Collectorの文） | CC0 1.0 | 会話 |
| AMI Meeting Parallel Corpus | CC BY 4.0 | 仕事 |
| MASSIVE 1.1 | CC BY 4.0 | 一般 |
| ROHAN4600 | CC0 1.0 | 一般 |
| ITAコーパス | Unlicense（パブリックドメイン） | 一般 |
| ウィキニュース | CC BY 2.5 | 一般 |
| ウィキボヤージュ、ウィキブックス | CC BY-SA 4.0 | 一般 |
| JMdict、JMnedict | CC BY-SA 4.0 | 単語、固有名詞 |
| このプロジェクトのために書いたメール | MIT | 仕事 |
| RealPersonaChat | CC BY-SA 4.0と追加の条件 | external |
| UD Japanese-GSD | CC BY-SA 4.0 | external |
| NTREX-128 | CC BY-SA 4.0 | external |

ウィキニュースは、サイトではCC BY 4.0、[ダンプの案内](https://dumps.wikimedia.org/legal.html)ではCC BY 2.5と書かれています。ここではダンプの案内に従います。

使わないもの:

- **BSD（ビジネスシーン対話）**：CC BY-NC-SA 4.0で、商用に使えません。
- **KWDLC**：元のウェブの文章の権利がはっきりしません。
- **日本語Wikipedia**：言語モデルの学習に使ったので、初めて見る文になりません。

言語モデルの学習に使ったWikipediaの文は、ほかの出どころから来たものでも除きます（下の「重なりを防ぐ」）。

非商用（NC）・改変禁止（ND）のものは、道具が断ります。

### 個人にかかわる文

RealPersonaChatには、話者の特定となりすましを禁じる条件があります。取り込むのは発言の文だけです。話者の名前・性格・属性のファイルは展開もしません。固有名詞、数、英字を含む発言は外します。

ほかの文章でも、URL・メールアドレス・電話番号のような連絡先と、辞書が人名と読む語を含む文を外します。ただし、人が読みを付けた文（ROHAN・ITAなど）の架空の人名は残ります。

## 作り方

```sh
cargo build --release --locked --manifest-path Packages/IMEQuality/Cargo.toml
Q=Packages/target/release/ime-quality-rs

$Q dataset steps                       # 入手の手順をシェルのコマンドで出す
$Q dataset build --corpora DIR         # 組を作る。出力先に組があれば断る
$Q dataset check                       # できた組を、作り方を知らずにもう一度調べる
$Q dataset summary                     # 件数だけを出す
$Q dataset record                      # 目録とハッシュをリポジトリに書く。checkに通らなければ断る
```

比べる相手の組も要ります。次のように用意します。

```sh
mkdir -p build/quality/datasets-input
bunzip2 -kc build/data/raw/tatoeba-jpn-20261230.tsv.bz2 > build/quality/datasets-input/tatoeba.tsv
Packages/target/release/ime-quality-rs generate --count 1000 --seed 42 --include-prefixes --output build/quality/datasets-input/benchmark-v1.jsonl
Packages/target/release/ime-quality-rs generate --count 10000 --seed 7 --output build/quality/datasets-input/made.jsonl
```

同じ入力・計画・辞書からは、同じファイルができます（2回作って、1バイトも違わないことを確かめました）。分け方と件数の予定は[`dataset-plan.json`](../Data/quality/dataset-plan.json)、できた組の件数とハッシュは[`dataset-manifest.json`](../Data/quality/dataset-manifest.json)です。

## 重なりを防ぐ

次のどれかに当たる文は使いません。相手は、今ある学習・開発・確認用の組、固定の事例、Tatoebaの全文です。

- 同じ文、または同じ読み
- 3文字ずつの並びが6割以上同じ文
- 使っている語（名詞・動詞など）の組が同じ文
- 名詞と数を除くと同じになる文（ひな型が同じ文）

新しい文どうしは、語の組・ひな型・会話・記事・会議・メールが同じなら、1つの「まとまり」にします。まとまりは必ず同じ組に入ります。大きくなりすぎる結び付きは、文のほうを捨てます。

限界:

- 言い換えただけの文は、字も語も違えば見つかりません。
- 学習に使ったWikipediaとほとんど同じ文（3文字ずつの並びが6割以上同じ）は、数えるだけで除きません。releaseに156文、externalに49文、reserveに221文、developmentに46文ありました。

### 言語モデルの学習に使った文

学習に使った日本語Wikipediaの文と一字一句同じ文は、どの組にも入れません。空白・句読点・かぎかっこの違いは無視して比べます。同じだった文だけを外し、同じまとまりのほかの文は残します。

- 比べる相手は`dataset-plan.json`の`trained_on`に、SHA-256で固定しています。エンジンの学習に使ったファイルそのものです。
- 作るときに外し、`dataset check`でも別に調べます。
- 辞書から取った単語と固有名詞は対象外です。よく使う言葉なら、Wikipediaの見出しにもあるためです。

## 打ち間違い・途中の入力・記号

元の文と同じ組・同じまとまりの中で、決まった規則から作ります。

- 打ち間違い：かなを1つ、隣と入れ替える・落とす・重ねるなど。正解は元の表記です。
- 記号：読点のある文を、句読点などの付いた元の形に戻します。
- 途中の入力：`development-prefixes.json`と`release-holdout-prefixes.json`に、別に置きます。採用の件数には数えません。

## 読みの正しさ

人の読みがない文には、UniDicで読みを付けています。読みが2通り以上ある語（「方」「町」など）、数え方の変わる数（「30分」など）、辞書にない語を含む文は外します。語の一覧は`Packages/IMEQuality/data/unreliable-readings.tsv`です。

出どころごとに無作為の文を見て、読みの誤りを2回数えました。**見たのはモデルで、人は確かめていません。** 見たのはdevelopmentとinspectedの文だけです。

1回目の後で、「町」「村」「高山」「縁」や「30分」などを外す規則を足しました。2回目は、それまでに見ていない文で測りました。2回目の結果を見て規則を直すことはしていません。かっこの中は95%の信頼区間です。

| 出どころ | 1回目 | 2回目（今の規則） | 2回目に残った誤り |
| --- | --- | --- | --- |
| AMI | 4/100（1.6〜9.8%） | 3/100（1.0〜8.5%） | 人部屋（にんへや）、一人部屋（ひとりへや） |
| JMultiWOZ | 6/100（2.8〜12.5%） | 5/100（2.2〜11.2%） | 駅・店・城の名前 |
| Common Voice | 10/100（5.5〜17.4%） | 2/100（0.6〜7.0%） | 坂町（さかまち）、以て |
| MASSIVE | 1/100（0.2〜5.4%） | 1/100（0.2〜5.4%） | ラシュモア山（やま） |
| ウィキニュース | 4/100（1.6〜9.8%） | 1/88（0.2〜6.2%） | 立会人（りつかいじん） |
| ウィキボヤージュ | 8/100（4.1〜15.0%） | 6/100（2.8〜12.5%） | 広駅、山手線、郡、大田市 |
| ウィキブックス | 6/100（2.8〜12.5%） | 2/100（0.6〜7.0%） | 漢文、古い仮名遣い |
| RealPersonaChat | 1/100（0.2〜5.4%） | 1/100（0.2〜5.4%） | 今帝国 |
| GSD | 4/100（1.6〜9.8%） | 5/85（2.5〜13.0%） | 安全面（やすぜんめん）、石北線、人名の水田 |
| 合計 | 44/900（4.9%、3.7〜6.5%） | 26/873（3.0%、2.0〜4.3%） | |

NTREXは1回目が1/43（0.4〜12.1%）で、2回目に見る新しい文が残っていませんでした。合計は見た文の数で足したもので、組の中の割合に合わせてはいません。

人の読みがあるROHANで調べると、規則で外した後も3,607文のうち302文（8.4%）に違いが残りました。ROHANは珍しい読みをわざと集めた文なので、普通の文より多く出ます。

読みの誤りはv1とv2の両方に同じように効きます。どちらかが有利になるより、差が見えにくくなる向きに働きます。

## 使った記録

[`dataset-uses.json`](../Data/quality/dataset-uses.json)に、どの組を、いつ、何のために、どのコミットで使ったかを残します。

- `ime-quality-rs ab`は、`--release`を付けたときだけreleaseを、`--external`を付けたときだけexternalを開きます。開く直前に記録し、報告を書いた後に「済み」にします。
- 一度使ったreleaseとexternalは開きません。記録にない組も開きません。
- `diagnose`・`sentences`・`estimate`など、`ime-quality`と`ime-quality-rs`のほかの命令は、release・reserve・externalのファイルを断ります。名前ではなく、中身のハッシュで見分けます。使用済みの組も同じです。新しい組と重ならないように比べる`fresh-sentences --used`だけは読めます。
- 途中で止まった測定だけは、同じコミット・同じ目的・同じエンジンならやり直せます。
- 使い終えた組を開発用に回すときは、`dataset move --sha256 … --reason …`で明示します。

これまでの確認用の3組（`holdout.json`、`fresh-holdout.json`、`fresh-holdout-2.json`）は「使用済み」として書きました。開発用には回しません。

守れないこと：ファイルを直接読めば、記録は残りません。`ime-quality`の外の道具（学習のスクリプトなど）も調べません。中身を1バイトでも変えた写しも、見分けられません。

## 文を見ないための決まり

- `dataset sample`は、releaseとreserveとexternalの文を出しません。
- 道具の答えは件数とハッシュだけです。
- 作る途中で目にした文は、`dataset-plan.json`の`looked_at`に番号を書き（読みの確認で見た文も含みます）、まとまりごとdevelopmentかinspectedに回しました。releaseとexternalに残っていないことを、プログラムで確かめました。
- モデルが書いたメールは例外です。リポジトリに全文があるので、「誰も見ていない文」ではありません。`written_by`が`model`の文として、件数を分けて出します。`dataset summary`は、仕事の文を書き手ごとにも数えます。`ab`の結果は、まだ書き手ごとには分かれません。
