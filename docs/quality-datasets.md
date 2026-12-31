# 評価用の文の組を作る

変換の良し悪しを測る文の組を、公開されている文章から作る道具です（[#136](https://github.com/myzkey/oreoreime/issues/136)）。Rustで書いた開発用の道具`ime-quality-rs`（`Packages/IMEQuality`）で、アプリには入りません。

- 作った文は`build/quality/datasets/`に置き、Gitに入れません。Gitに入れるのは、取り込み方、入手先、ハッシュ、件数、使った記録です。
- 評価だけに使います。**学習には使いません。**
- 実際の入力、変換の履歴、ほかのIMEの出力は使いません。

## 今の状態（2026-12-31）

- 1回だけ使う組（release）は18,610文です。[採用の条件](../Data/quality/v2-adoption.json)が求める15,762文と、8つの分類それぞれ513文を満たしています。
- **まだ採用の判定には使えません。** `v2-adoption.json`のrelease・regressionのハッシュは空のままです。登録するかどうかは人が決めます。
- 仕事の文は、会議の会話の翻訳と、モデルが書いたメールだけです。人が書いた公開のビジネスメールは見つかっていません。
- releaseとexternalでは、変換エンジンを一度も動かしていません。

## 組の種類

| 組 | 使い方 | 件数 |
| --- | --- | --- |
| `development.json` | 開発中に何度見てもよい | 3,850 |
| `regression.json` | リポジトリの固定の事例。悪くなっていないかを見る | 180 |
| `release-holdout.json` | 採用を決めるときに1回だけ使う | 18,610 |
| `reserve-holdout.json` | 次のreleaseのための残り。まだ使えない | 61,590 |
| `external-holdout.json` | ほかの組と出どころの違う文。別の文章でも同じ結果になるかを見る | 8,257 |
| `inspected.json` | externalと同じ出どころのうち、読みの確認に使った側。評価には使わない | 5,422 |

学習（Train）の組は作りません。外の文章は評価だけに使うと決めたためです。今ある学習用のデータは、重なりを調べる相手として`dataset-plan.json`の`existing`に書いてあります。

`ime-quality ab`が今読むのはdevelopment・regression・releaseだけです。externalを測る仕組みはまだありません。

### 分類ごとの件数

かっこの中は、まとまり（下の「重なりを防ぐ」）の数です。

| 分類 | development | release | external |
| --- | --- | --- | --- |
| 会話 `conversation` | 700 (440) | 2,710 (1,738) | 4,000 (1,884) |
| 仕事 `business` | 250 (29) | 1,800 (104) | 0 |
| 単語 `word` | 450 (443) | 2,200 (2,164) | 0 |
| 一般 `general` | 900 (698) | 4,200 (3,085) | 746 (712) |
| 長文 `long`（読み25字以上） | 500 (447) | 2,600 (2,226) | 2,000 (1,637) |
| 固有名詞・用語 `name` | 450 (402) | 2,300 (1,975) | 111 (111) |
| 打ち間違い `typo` | 250 (250) | 1,100 (1,100) | 600 (600) |
| 英数字・記号の混在 `mixed` | 350 (274) | 1,700 (1,246) | 800 (658) |

足りないところ:

- releaseの会話は、予定の3,000文に290文届きません。
- externalには、仕事と単語がなく、固有名詞も111文だけです。分類ごとの判断には使えません。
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

非商用（NC）・改変禁止（ND）のものは、道具が断ります。

### 個人にかかわる文

RealPersonaChatには、話者の特定となりすましを禁じる条件があります。取り込むのは発言の文だけです。話者の名前・性格・属性のファイルは展開もしません。固有名詞、数、英字を含む発言は外します。

ほかの文章でも、URL・メールアドレス・電話番号のような連絡先と、辞書が人名と読む語を含む文を外します。ただし、人が読みを付けた文（ROHAN・ITAなど）の架空の人名は残ります。

## 作り方

```sh
cargo build --release --locked --manifest-path Packages/IMEQuality/Cargo.toml
Q=Packages/IMEQuality/target/release/ime-quality-rs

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
Tools/IMEQuality/ime-quality generate --count 1000 --seed 42 --include-prefixes --output build/quality/datasets-input/benchmark-v1.jsonl
Tools/IMEQuality/ime-quality generate --count 10000 --seed 7 --output build/quality/datasets-input/made.jsonl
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
- 言語モデルの学習に使ったWikipediaの文とは、作るときには比べていません。後からプログラムで数えると、一字一句同じ文がreleaseに39文（0.2%）、externalに121文（1.5%、すべてGSD）ありました。

## 打ち間違い・途中の入力・記号

元の文と同じ組・同じまとまりの中で、決まった規則から作ります。

- 打ち間違い：かなを1つ、隣と入れ替える・落とす・重ねるなど。正解は元の表記です。
- 記号：読点のある文を、句読点などの付いた元の形に戻します。
- 途中の入力：`development-prefixes.json`と`release-holdout-prefixes.json`に、別に置きます。採用の件数には数えません。

## 読みの正しさ

人の読みがない文には、UniDicで読みを付けています。読みが2通り以上ある語（「方」「町」など）、数え方の変わる数（「30分」など）、辞書にない語を含む文は外します。語の一覧は`Packages/IMEQuality/data/unreliable-readings.tsv`です。

出どころごとに無作為の100文（NTREXは43文）を見て、読みの誤りを数えました。**見たのはモデルで、人は確かめていません。** 見たのはdevelopmentとinspectedの文だけです。

| 出どころ | 誤りのある文 | 主な誤り |
| --- | --- | --- |
| AMI | 4 / 100 | 人部屋（にんへや） |
| JMultiWOZ | 6 / 100 | 駅・商店街・神社の名前 |
| Common Voice | 10 / 100 | 町・村の読み |
| MASSIVE | 1 / 100 | 十分（じゅうぶん） |
| ウィキニュース | 4 / 100 | 人名、地名 |
| ウィキボヤージュ | 8 / 100 | 高山、山や町の名前 |
| ウィキブックス | 6 / 100 | 根抵当権などの専門用語 |
| RealPersonaChat | 1 / 100 | 明太子 |
| GSD | 4 / 100 | 腹鰭、獣など |
| NTREX | 1 / 43 | 縁 |

この後で「町」「村」「高山」「縁」や「30分」などを外す規則を足しました。上の誤りの半分弱は、この規則で外れます。ただし同じ文を見て足した規則なので、**直した後の誤りの割合は測り直していません。** 上の表を多めの見積もりとして使ってください。

人の読みがあるROHANで調べると、規則で外した後も3,607文のうち302文（8.4%）に違いが残りました。ROHANは珍しい読みをわざと集めた文なので、普通の文より多く出ます。

読みの誤りはv1とv2の両方に同じように効きます。どちらかが有利になるより、差が見えにくくなる向きに働きます。

## 使った記録

[`dataset-uses.json`](../Data/quality/dataset-uses.json)に、どの組を、いつ、何のために、どのコミットで使ったかを残します。

- `ime-quality ab`は、releaseを開く直前に記録し、報告を書いた後に「済み」にします。
- 一度使ったreleaseは開きません。記録にない組も開きません。
- 途中で止まった測定だけは、同じコミット・同じ目的・同じエンジンならやり直せます。
- 使い終えた組を開発用に回すときは、`dataset move --sha256 … --reason …`で明示します。

これまでの確認用の3組（`holdout.json`、`fresh-holdout.json`、`fresh-holdout-2.json`）は「使用済み」として書きました。開発用にはまだ回していません。

守れないこと：ファイルを直接読めば、記録は残りません。`ime-quality`のほかの命令（`diagnose`など）にreleaseを渡した場合も、断りません。渡さないでください。

## 文を見ないための決まり

- `dataset sample`は、releaseとreserveとexternalの文を出しません。
- 道具の答えは件数とハッシュだけです。
- 作る途中で目にした文は、`dataset-plan.json`の`looked_at`に番号を書き、まとまりごとdevelopmentかinspectedに回しました。releaseとexternalに残っていないことを、プログラムで確かめました。
- モデルが書いたメールは例外です。リポジトリに全文があるので、「誰も見ていない文」ではありません。`written_by`が`model`の文として、件数を分けて出します。
