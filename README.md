# OreoreIME

macOS向けの日本語入力メソッドです。辞書の探索から候補の並べ替えまで、独自のRustの変換エンジンで行います。変換はこのMacの中の辞書とモデルだけで行い、通信はしません。

- 状態: 開発段階です。変換の品質を改善している途中で、一般的な入力メソッドと同じ精度はまだ保証しません。
- 対応OS: macOS 15以降
- 配布: 単体のアプリとしてはまだ配布していません。手元でビルドして入れます（[ビルドとインストール](#ビルドとインストール)）。

## 特長

- 変換はすべてローカルです。入力した文字を外部に送りません。
- 候補ごとに固定・除外・優先度を変えられます。候補を選んだまま⌃⌫で除外でき、⌃Zで戻せます。
- 学習は、選んだ回数だけでなく、直前の語とのつながりも見ます（「質問に」の後の「かいとう」は「回答」）。
- パスワード欄では学習しません。人に見せる文書などを書くときは、「プライベート入力」で学習と履歴を止められます。
- ターミナルやコードを書くアプリなど、アプリごとに動きを変えられます。
- `;`で呼び出す定型文と、コピーした文字の呼び出しがあります。
- 計算、日付、郵便番号、英語の綴り、打ち間違いの「もしかして」などを候補に出します。
- 辞書・ルール・設定を、暗号化した1つのファイルにバックアップできます。

## ビルドとインストール

### 必要なもの

- macOS 15以降
- Xcode（Swift 6.1以降）
- Rust（CIでは1.91.0）
- 変換に使う辞書とモデル（下の「データの準備」）。リポジトリには入っていません。

### データの準備

辞書とモデルは、リポジトリの外から取得して`build/data/engine`に作ります。取得元・版・ハッシュは[Data/sources.lock.json](Data/sources.lock.json)に固定しています。作ったものが記録と同じかは、[Data/engine-assets.lock.json](Data/engine-assets.lock.json)と比べます（`cargo xtask supply-chain assets`）。

```sh
cargo xtask prepare-engine-data   # UniDicとNWJCを取得して、辞書と語の頻度を作る
```

ふつうの構成では、ほかに次のものを使います（[Data/engine-profile.json](Data/engine-profile.json)）。

| 場所（`build/data/engine/`の下） | 中身 | 作り方 |
| --- | --- | --- |
| `dictionary`、`frequency` | 辞書と語の頻度 | `cargo xtask prepare-engine-data` |
| `everyday` | 語のつながりのモデル | Wikipediaから作ったモデルに、Tatoebaの文を足す（[手順](docs/trainer.md#エンジンのデータの準備)） |
| `neural` | 候補を採点する文字のモデル | `oreoreime-trainer character-model`（[手順](docs/character-model-trainer.md)） |
| `orthography` | 形態素解析に使うUniDicの辞書 | UniDicの配布物から |
| `validity/lexicon.bin` | 候補の判定に使う語の表 | `Scripts/build.sh`が、ないときに作る（[詳細](docs/rust-worker.md#語彙の表)） |
| `proper-nouns/entries-v2.tsv` | よく知られた名前 | `Scripts/build.sh`が、取得したWikidataのページ（`build/data/proper-nouns/v2/raw`）から作る。取得は`ime-quality-rs proper-noun-entries --fetch`（[詳細](docs/proper-nouns.md)） |

`everyday`のもとになるWikipediaのモデル、文字のモデルの学習データ、`orthography`は、一から作る手順がまだ1つにまとまっていません。足りないものがあると、`Scripts/build.sh`は`Missing runtime data`と出して止まります。

辞書だけで試すときは、`--lattice`を付けてビルドします。必要なのは`cargo xtask prepare-engine-data`の辞書だけです。文字のモデルなどで候補を並べ替えないので、変換の品質は下がります。開発用のビルドでだけ使えます。

### インストール

```sh
Scripts/install.sh             # ビルドして ~/Library/Input Methods に入れる
Scripts/install.sh --lattice   # 辞書だけで試すとき
```

- `Scripts/install.sh`は、`Scripts/build.sh`で`build/OreoreIME.app`を作ってから入れます。ビルドだけなら`Scripts/build.sh`を使います。
- 前のアプリは`build/install-backups`に残します。途中で失敗したときは、前のアプリに戻します。
- 入れ替えの前に、動いているOreoreIMEを終わらせます。入力中の文字を確定し、ほかの入力ソースに切り替えてから実行してください。

### 入力ソースの切り替え

インストールすると、入力ソースとして登録し、有効にします。メニューバーの入力メニューからOreoreIMEを選ぶと使えます。メニューに出ないときは、システム設定の「キーボード」→「入力ソース」の「編集」で追加してください。

## 基本の操作

| 操作 | キー |
| --- | --- |
| 変換・次の候補 | Space、Tab、↓、⌃N |
| 前の候補 | Shift＋Space、Shift＋Tab、↑、⌃P |
| 次・前のページ | PageDown・PageUp、Shift＋↓・Shift＋↑ |
| 候補を番号で確定 | 1〜8 |
| 確定 | Enter |
| 変換をやめる | Esc |
| 文節を選ぶ・長さを変える | ←→、Shift＋←→ |
| 選んだ文節までを確定 | ⌃Enter |
| ひらがな・カタカナ・半角カタカナ・全角英字・半角英字 | F6・F7・F8・F9・F10 |
| 候補を固定する・上げる・下げる | ⌃⌥P、⌃⌥↑、⌃⌥↓ |
| 選んだ候補を除外する・直前の変更を戻す | ⌃⌫、⌃Z |
| 確定した直後に取り消す | ⌃⌫ |
| 選んだ文字を再変換する | ⌃⇧R |
| 校正の候補を出す（設定でオンのとき） | ⌃⌥K |
| 一時的な英字入力 | Shift＋英字 |

キーは設定の「入力」で追加できます。文節、再変換、記号の直接入力などの細かな動きは[入力と変換の細かな動き](docs/input.md)にあります。

## できること

### 入力の便利機能

- 入力中の候補サジェストと、ライブ変換（「オフ」「学習した語だけ」「常に」）を選べます。
- 英単語、カタカナ語の英語の綴り（「よっと」→`yacht`）、計算（「1280*1.1=」→1408）、数字の桁区切り（1234567→1,234,567）、日付、郵便番号、顔文字、絵文字、記号を候補に出します。
- 読みが間違っていそうなときは、「もしかして」と付けて正しい語を加えます。自動では置き換えません。
- 「頭痛が痛い」などの直し方を、理由つきで出せます。はじめはオフです（[校正の候補](docs/proofreading.md)）。
- 同じ入力欄にある識別子や英単語（`loadInvoiceDetails`）を、`loadinv`や`lid`とTabで呼び出せます。はじめはオフで、保存しません（[入力欄の語の補完](docs/field-words.md)）。
- 閉じかっこを変換すると、『確認事項（案）』の』のように、直前に開いたかっこに対応するものを先に出せます。はじめはオフです（[対応する閉じかっこ](docs/closing-brackets.md)）。
- 句読点、記号、ローマ字の綴りは、設定の「ローマ字と記号」で変えられます。
- 詳しくは[入力と変換の細かな動き](docs/input.md)にあります。

### 候補の調整とユーザ辞書

- 候補の固定・除外・優先度を、変換中のキーか、設定の「変換ルール」で決めます。読みと表記が完全に一致するものに効きます。
- 不自然な表記には、標準の除外リストを使います（読み「でーた」の「デー他」など）。ユーザ辞書への登録や、明示した許可で上書きできます。
- ユーザ辞書には、読み・表記・注釈を登録します。CSV・TSV（UTF-8）、SKK辞書（UTF-8かEUC-JP）、Appleのユーザ辞書から書き出した`.plist`を取り込めます。取り込む前に内容と件数を確かめられ、登録済みの単語は残ります。CSVに書き出せます（[候補につく印](docs/user-dictionary.md)、[取り込みの制限](docs/importing.md)）。
- 公開辞書を取り込むときは、出典・版・ライセンスも記録します。Appleの辞書との自動同期や、Apple側への書き戻しはしません。

### 定型文とコピー履歴

- よく書く文章を設定の「定型文」に登録し、ひらがな入力で`;`から呼び出します。`;review`のようなコマンドも付けられます（[定型文](docs/snippets.md)）。
- `;cp`で、今コピーしている文字を呼び出せます。定型文に`{{clipboard}}`と書いて埋め込むことも、`{{cursor}}`で入れた後の位置を決めることもできます。
- コピーの履歴は、設定の「コピー履歴」でオンにしたときだけ覚えます。メモリだけに置き、ファイルには書きません（[コピーした内容の呼び出し](docs/clipboard.md)）。

### 学習とプライバシー

- 学習は、はじめからオンです。確定した読み・表記と、選んだ回数・見送った回数を覚え、候補の順位と補完に使います。
- 直前に確定した語との組み合わせも覚えます（[直前の語による学習](docs/context-learning.md)）。
- 最後に使ってから400日たった語と、10万語を超えた分の古い語は、自動で消します。
- 設定の「学習」で、検索・並べ替え・個別の削除・全消去ができます。学習をオフにしたり、学習するアプリを絞ったりもできます。
- パスワード欄などの保護された入力では、学習せず、個人の候補も出しません（[保護された入力欄](docs/protected-input.md)）。
- 入力メニューの「プライベート入力」で、学習と履歴の利用を一時的に止められます。アプリごとに、常にオンにもできます（[プライベート入力](docs/private-input.md)）。
- ターミナルではライブ変換を切る、のように、アプリごとに設定を変えられます（[アプリごとの設定](docs/application-profiles.md)）。
- 履歴とユーザ辞書は、このMacのSQLiteに、本人だけが読める権限で保存します。外部には送りません（[保存データの守り方](docs/storage-protection.md)、[入力先のアプリから読むもの](docs/access.md)）。

### バックアップ

- 設定の「バックアップ」で、ユーザ辞書・変換ルール・設定を1つのJSONファイルに書き出し、別のMacなどで復元できます。学習履歴は、選んだときだけ含めます。
- ファイルは、はじめからパスフレーズで暗号化します（AES-256-GCM）。暗号化しない形式も選べますが、手に入れただれでも読めます。
- 復元の前に、今のデータとの違いを確かめられます。追加するか、すべて置き換えるかを選びます。途中で失敗したときは、元のデータのままです（[保存データの守り方](docs/storage-protection.md)）。

## 設定画面

左の一覧は、4つのまとまりに分かれています。

| まとまり | 項目 | 主な内容 |
| --- | --- | --- |
| 入力 | 入力 | 変換のしかた（候補の表示、打ち間違い、校正、ライブ変換）、候補の調整のキー、キー操作、候補の位置追従 |
| | ローマ字と記号 | キーを打ったときに出るかなと記号 |
| | アプリごとの設定 | ターミナルなど、使い方の違うアプリだけの設定 |
| 言葉 | ユーザ辞書 | 単語の登録・取り込み・書き出し |
| | 変換ルール | 候補の固定・除外・優先度 |
| | 定型文 | `;`から呼び出す文章 |
| データとプライバシー | 学習 | 学習のオン・オフと、覚えた語の管理 |
| | コピー履歴 | コピーの履歴のオン・オフと削除 |
| | プライベート入力 | 学習や履歴を使わずに入力する場面 |
| | バックアップ | 書き出しと復元 |
| その他 | 見た目 | 候補パネルの透明度、アニメーション |
| | アップデート | 更新の確認 |

## 変換エンジンとデータ

変換は独自のRustのエンジン（[Packages/CorpusIME](Packages/CorpusIME)）が行います。辞書を探して候補を作り、接続の費用を計算し、文字のモデルなどで並べ替えます。アプリは、これを別のプロセスとして起動します（[Rustだけで動く変換worker](docs/rust-worker.md)）。辞書だけの構成（`--lattice`）とは、変換の品質が違います。

次のデータを使います。条件と帰属の詳細は[利用条件と帰属](Licenses/README.md)にあります。

| データ | 用途 |
| --- | --- |
| 公式UniDic 2025.12 | 語彙・読み・形態の情報、語彙の費用、接続の費用 |
| NWJC公開表層1-gram | 表記の頻度と、読みごとの言葉の珍しさ。文章ではなく頻度の表です。 |
| [Tatoeba](https://tatoeba.org)の日本語例文（CC BY 2.0 FR） | 日常の文での言葉のつながり。回数だけを使い、文は含めません。 |
| 日本語Wikipediaの2023-11-01アーカイブの一部 | 自前の言語モデルの学習 |
| Unicode CLDR 48の日本語アノテーション | 絵文字の読み（`Data/emoji.tsv`）。「ねこ」「たんじょうび」などで絵文字を出し、「えもじ」では代表的な絵文字を並べます。 |
| 日本郵便の郵便番号データ | 郵便番号から住所への変換（`Data/postal-codes.tsv`）。更新手順は`Tools/xtask/src/postal_codes.rs`の冒頭にあります。 |
| UniDicの外来語の語源表記 | カタカナ語の読みから英語の綴りへの変換（`Data/loanwords.tsv`）。作り方は`Tools/xtask/src/loanwords.rs`の冒頭にあります。 |
| Wikidataのよく知られた名前（CC0） | 人・作品・施設・組織・地名の表記と読み（`build/data/engine/proper-nouns/entries-v2.tsv`）。取得した日とハッシュは`Data/proper-nouns.json`にあります（[詳細](docs/proper-nouns.md)）。 |
| `Data/names.tsv`（独自に作成） | 有名な製品・サービス・会社名の表記。「すらっく」で「スラック」と「Slack」の両方を出します。 |
| `Data/everyday.tsv`（独自に作成） | 日常語の読みと、ふつう先頭に来る表記。「きのせい」で「気のせい」を最初に出します。 |
| `Data/candidate-validity.json`（独自に学習） | 2番目以降の候補が、壊れた日本語に見えるかの判定。疑わしい候補を1ページ目の後ろへ回します（[詳細](docs/candidate-validity.md)）。 |
| `Data/validity-next.json`（独自に学習） | 上の判定を、TatoebaとWikipediaの文も使って作り直したもの。切り替える決まりがまだ案なので、頼んだとき（`configure-engine --judge next`）だけ使います（[詳細](docs/validity-next.md)）。 |
| `Data/preference-next.json`（独自に学習） | 日本語として読める候補のうち、どれを先にするか。まだ採用していないので、頼んだとき（`configure-engine --preference next`）だけ使います（[詳細](docs/preference.md)）。 |

元データ、作った辞書、学習したモデルは、リポジトリに入れていません。今のアプリは開発環境の`build/data`を読むので、アプリだけを別のMacにコピーしても使えません。

## 開発者向け

### テスト

```sh
Scripts/test.sh            # RustとSwiftの両方
Scripts/test.sh --rust     # Rustのcrateと、ソースの検査だけ（Swiftのビルドは要らない）
Scripts/test.sh --swift    # Swiftのテストと、性能・品質の確認
Scripts/test.sh --ui       # 候補パネルと設定画面の画面テストも
Scripts/test.sh --engine   # 本物のエンジンでの確認も（OREOREIME_ENGINE_CONFIGが要る）
```

Rustのcrate（`CorpusIME`、`IMEQuality`、`Trainer`）は、`Packages/Cargo.toml`の1つのworkspaceです。ビルドしたものは`Packages/target`に入ります。`cargo xtask`（[Tools/xtask](Tools/xtask)）は別にビルドし、チェックやビルドの手順を受け持ちます。`cargo xtask help`で一覧が出ます。

`Scripts/test.sh --rust`は、使っていない依存を`cargo shear`で確かめます。先に`cargo install cargo-shear --version 1.9.1 --locked`で入れてください。使っていないコードは消します。`#[allow(dead_code)]`を付けるのは、残す理由をその場のコメントに書くときだけです。

### 品質の道具

- `Scripts/test-quality.sh`: 決まったデータで、本物のエンジンの候補を測ります。
- `ime-quality-rs`: 候補の品質を測り、不自然な候補を集めるための道具です（[変換候補の品質ツール](docs/quality-tool.md)、[評価用の文の組](docs/quality-datasets.md)）。
- 速さとメモリの測り方は[性能の測り方](docs/performance.md)にあります。

### 主な文書

| 文書 | 内容 |
| --- | --- |
| [docs/input.md](docs/input.md) | 入力と変換の細かな動き |
| [docs/rust-worker.md](docs/rust-worker.md) | 変換worker（エンジンの本体） |
| [docs/trainer.md](docs/trainer.md) | モデルの学習と、エンジンのデータの準備 |
| [docs/security.md](docs/security.md) | 守るものと確かめ方 |
| [docs/supply-chain.md](docs/supply-chain.md) | 依存するものの管理 |
| [docs/portable-core.md](docs/portable-core.md) | ほかのOSと共有する部分 |

脆弱性の報告のしかたは[SECURITY.md](SECURITY.md)にあります。

## アンインストール

```sh
Scripts/uninstall.sh --dry-run       # 消すものと残すものを表示するだけ
Scripts/uninstall.sh                 # アプリだけを消す
Scripts/uninstall.sh --delete-data   # 学習履歴・ユーザ辞書・設定も消す
```

学習履歴・ユーザ辞書・設定は、`--delete-data`を付けたときだけ消します（[詳細](docs/uninstall.md)）。

## ライセンス

独自のコードは[MITライセンス](LICENSE)です。第三者のコードとデータには、それぞれの条件が適用されます。[利用条件と帰属](Licenses/README.md)を見てください。
