# ライセンスとデータ出典

独自コード、文書、独自に作成したテストケースはMITです。著作権表示と本文は[LICENSE](../LICENSE)にあります。第三者素材の条件は変更しません。

| 使用する素材 | 条件・通知 |
| --- | --- |
| Sparkle 2.11.1 | MITおよび同梱素材の通知。[完全な通知](Sparkle.txt)。固定版は`Package.resolved`。 |
| Rustの依存クレート | `Packages/Cargo.lock`で固定（そのうち`oreoreime-corpus`が使うもの）。[各クレートの宣言と完全な通知](rust/manifest.json)。 |
| NWJC公開surface 1-gram | CC BY 4.0。National Institute for Japanese Language and Linguistics (2020), NWJC-n-gram (2014-4Q data)。[配布元の通知](https://raw.githubusercontent.com/masayu-a/NWJC/dec7481bf3d038b28885f7837776d767cf2aa39c/NWJC-n-gram/00README.md)、[ライセンス](https://creativecommons.org/licenses/by/4.0/)。頻度を読み・表記ごとに集計して利用。 |
| 公式UniDic 2025.12 | 配布元が認めるBSDの選択肢を使用。[選択条件と著作権](unidic-cwj-202512/COPYING)、[BSD本文](unidic-cwj-202512/BSD)。元の通知一式を保持。辞書を独自のSQLite形式と接続コスト行列に変換。外来語の語源表記のうち英語のものを、`Data/loanwords.tsv`として同梱。 |
| 日本語Wikipedia `20231101.ja` shard 0 | 日本語Wikipediaの執筆者に帰属。[配布データカード](https://huggingface.co/datasets/wikimedia/wikipedia)はCC BY-SA 3.0 / GFDLを記載。[Wikimediaの案内](https://dumps.wikimedia.org/legal.html)はCC BY-SA 4.0 / GFDLを記載。出典・帰属と継承条件を保持し、無条件のデータとは扱わない。[CC BY-SA 3.0本文](CC-BY-SA-3.0.txt)。文章から独自の文字・語言語モデルを学習。 |
| Tatoebaの日本語例文 | CC BY 2.0 FR。Japanese sentences by the contributors of Tatoeba (https://tatoeba.org)。[ライセンス](https://creativecommons.org/licenses/by/2.0/fr/)、[配布元の説明](https://tatoeba.org/en/downloads)。文の中の語と語の並びの回数を数え、独自のモデルの学習に利用。文は同梱も再配布もしない。 |
| Unicode CLDR 48 日本語アノテーション / Emoji 16.0 | Unicode License V3。[著作権と本文](Unicode-3.0.txt)。絵文字の名前・キーワードをUniDicでひらがなの読みに直し、`Data/emoji.tsv`として同梱。 |
| 日本郵便 郵便番号データ | 日本郵便は著作権を主張せず、自由な配布を認めています（[説明](https://www.post.japanpost.jp/zipcode/dl/utf-readme.html)）。町域名の注記を除き、`Data/postal-codes.tsv`として同梱。 |
| Wikidata（よく知られた名前） | CC0 1.0。帰属の条件はありません（[Wikidataのライセンス](https://www.wikidata.org/wiki/Wikidata:Licensing)）。人・作品・施設・組織・地名の日本語のラベルと、かなの読み（P1814）だけを使います。`ime-quality-rs proper-noun-entries`で`build/data/engine/proper-nouns/entries-v2.tsv`を作ります。取得した日と各ページのハッシュは`Data/proper-nouns.json`にあります。 |
| Wikidata（日本語の語彙素） | CC0 1.0。帰属の条件はありません（[Wikidataの著作権](https://www.wikidata.org/wiki/Wikidata:Copyright)）。2026-12-30のダンプから、日本語（Q5287）でひらがなの読みがある語彙素の見出しと読みだけを使います。新しい妥当性の判定を採用するかを決める評価だけに使い、同梱も再配布も学習もしません。JMdictは、読みが同じで別の表記がある語を外すためだけに読みます。入手先とハッシュは[Data/quality/validity-next-sources.json](../Data/quality/validity-next-sources.json)にあります。 |
| 国会会議録（国会会議録検索システム、国立国会図書館） | 著作権法第40条第1項（公開して行われた政治上の演説又は陳述）による利用。ライセンスではありません。2026年6月〜12月（第221回・第222回国会）の委員会などの会議録を[検索用API](https://kokkai.ndl.go.jp/api.html)で取得し、議員と政府の発言の文だけを使います。委員長などの議事の進行、参考人・公述人・証人と国立国会図書館職員の発言、発言者の名前は使いません。同じ人の発言をまとめて使うこともしません。新しい妥当性の判定を採用するかを決める評価だけに使い、同梱も再配布も学習もしません。会議録ID・URL・ハッシュは[Data/quality/validity-next-sources.json](../Data/quality/validity-next-sources.json)にあります。 |
| 厚生労働省・デジタル庁のウェブページ | 公共データ利用規約（第1.0版）（PDL1.0、[本文](https://www.digital.go.jp/resources/open_data/public_data_license_v1.0)）。各サイトの利用規約（[厚生労働省](https://www.mhlw.go.jp/chosakuken/index.html)、[デジタル庁](https://www.digital.go.jp/copyright-policy)）がPDL1.0の適用を定めています。出典：厚生労働省ホームページ、デジタル庁ウェブサイト（各ページのURLは[Data/quality/validity-next-sources.json](../Data/quality/validity-next-sources.json)）。段落の文を取り出し、文に分けて読みを付けるなど加工して作成しました。新しい妥当性の判定を採用するかを決める評価だけに使い、同梱も再配布も学習もしません。 |
| Anthyの評価文章 | 元ファイルはpublic domainを宣言。独立した評価のためJSON化。[出典と変換内容](Anthy-corpus-notice.md)。 |

評価だけに使う外部の文章は、同梱も再配布もせず、学習にも使いません。それぞれのライセンスと帰属は[Data/quality/dataset-sources.json](../Data/quality/dataset-sources.json)と[Data/quality/validity-next-sources.json](../Data/quality/validity-next-sources.json)、説明は[評価用の文の組](../docs/quality-datasets.md)にあります。

取得元・版・ハッシュは[Data/sources.lock.json](../Data/sources.lock.json)に固定しています。原本、生成辞書、モデル本体はGitに含めません。生成物を別途配布するときも、元の通知、生成物の`Licenses/`、記事URL・題名を含む帰属情報とmanifestを保持する必要があります。独自コードのMITをデータの利用条件へ適用することはできません。

変換と順位付けは独自のRustのworkerで行い、Pythonやそのライブラリは使いません（[Rustのworker](../docs/rust-worker.md)）。アプリに入る第三者のコードは、上のSparkleとRustの依存クレートです。ビルドごとの一覧は、アプリの`Contents/Resources/SBOM.cdx.json`にあります（[依存するものの管理](../docs/supply-chain.md)）。バイナリ配布を作る場合は、同梱する依存物の通知も含めてください。
