import SwiftUI
import Domain
import SettingsFeature

struct SnippetsView: View {
    /// Opens the page of the copies that `{{clipboard}}` puts in.
    let openClipboard: () -> Void
    @AppStorage(Preferences.snippets.key) private var preference = Preferences.snippets.defaultValue
    @AppStorage(Preferences.snippetsByUse.key) private var ordersByUse = Preferences.snippetsByUse.defaultValue
    @State private var editing: UUID?
    @State private var name = ""
    @State private var command = ""
    @State private var text = ""
    @State private var error = ""
    @FocusState private var naming: Bool
    private var library: SnippetLibrary { SnippetLibrary.decode(preference) }
    var body: some View {
        SettingsPage {
            SettingsCard(title: "登録済みの定型文") {
                let snippets = library.snippets
                if snippets.isEmpty {
                    SettingsEmptyState(title: "よく書く文章を、すぐ呼び出す", detail: "署名や依頼文などを登録すると、ひらがな入力で「;」を打って選べます。",
                        symbol: "text.quote", tint: .brown, actionTitle: "最初の定型文を作る", actionID: "settings.snippet.start", action: { naming = true })
                }
                ForEach(snippets) { snippet in
                    HStack(spacing: 12) {
                        VStack(alignment: .leading, spacing: 3) {
                            Text(snippet.name).lineLimit(1)
                            Text(snippet.preview()).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                        }
                        Spacer()
                        if !snippet.command.isEmpty { Text(";" + snippet.command).font(.system(.callout, design: .monospaced)).foregroundStyle(.secondary) }
                        Button { edit(snippet) } label: { Image(systemName: "pencil") }
                            .help("定型文を編集").accessibilityLabel("\(snippet.name)を編集").accessibilityIdentifier("settings.snippet.edit.\(snippet.name)")
                        Button(role: .destructive) { remove(snippet) } label: { Image(systemName: "trash") }
                            .help("定型文を削除").accessibilityLabel("\(snippet.name)を削除").accessibilityIdentifier("settings.snippet.delete.\(snippet.name)")
                    }.buttonStyle(.borderless)
                }
                if snippets.count > 1 {
                    Divider()
                    SettingsToggleRow(title: "よく使う順に候補を出す", detail: "オフにすると登録した順に出し、使った回数を消します。学習しないアプリとプライベート入力では、回数を数えません。", identifier: "settings.snippet.by-use",
                        value: Binding(get: { ordersByUse }, set: { ordersByUse = $0; if !$0 { UserDefaults.standard.removeObject(forKey: SnippetUses.preferenceKey) } }))
                }
            }
            SettingsCard(title: editing == nil ? "定型文を追加" : "定型文を編集") {
                Form {
                    TextField("名前", text: $name, prompt: Text("例：レビュー依頼")).focused($naming).accessibilityIdentifier("settings.snippet.name")
                    TextField("コマンド", text: $command, prompt: Text("例：review（省略できます）")).accessibilityIdentifier("settings.snippet.command")
                }.formStyle(.columns).textFieldStyle(.roundedBorder)
                TextEditor(text: $text).font(.body).frame(height: 130).padding(6)
                    .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(.quaternary))
                    .accessibilityLabel("定型文の内容").accessibilityIdentifier("settings.snippet.text")
                if !error.isEmpty {
                    Text(error).foregroundStyle(.red).font(.callout).fixedSize(horizontal: false, vertical: true).accessibilityIdentifier("settings.snippet.error")
                }
                HStack {
                    Spacer()
                    if editing != nil { Button("キャンセル") { clear() }.accessibilityIdentifier("settings.snippet.cancel") }
                    Button(editing == nil ? "追加" : "変更を保存") { save() }.buttonStyle(.borderedProminent)
                        .disabled(name.isEmpty || text.isEmpty).accessibilityIdentifier("settings.snippet.save")
                }
            }
            SettingsCard(title: "呼び出し方") {
                VStack(alignment: .leading, spacing: 8) {
                    Text("ひらがな入力で、文の最初に「;」を打つと一覧が出ます。「;review」のようにコマンドを続けるか、「;sn」の後に文字を続けて名前を探せます（かなの部分だけ。漢字の読みでは探せません）。")
                    Text("SpaceまたはTabで選び、Returnで入れます。Escapeを押すと、普通の文字に戻ります。")
                    Text("改行を含む定型文は、入力先によっては、入れたときに送信や実行が起きることがあります。パスワードは登録しないでください。内容は暗号化せず、このMacの中だけに保存します。")
                }.settingsNote()
                HStack(alignment: .firstTextBaseline) {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("内容に「{{clipboard}}」「{{clipboard:select}}」と書くと、コピーした文字を入れられます。")
                        Text("「{{cursor}}」と書くと、入れた後にその位置から続けて書けます（一覧では「\(Snippet.caretSymbol)」で示します）。位置を動かせない入力先では末尾のままです。2つ目以降は無視し、「\\{{cursor}}」はそのまま入ります。")
                    }.settingsNote(.caption)
                    Spacer()
                    Button("コピー履歴…") { openClipboard() }.accessibilityIdentifier("settings.snippet.open-clipboard")
                }
            }
        }
    }
    private func edit(_ snippet: Snippet) { editing = snippet.id; name = snippet.name; command = snippet.command; text = snippet.text; error = "" }
    private func clear() { editing = nil; name = ""; command = ""; text = ""; error = "" }
    private func remove(_ snippet: Snippet) {
        store(library.removing(snippet.id))
        if editing == snippet.id { clear() }
    }
    private func store(_ value: SnippetLibrary) { preference = value.snippets.isEmpty ? "" : value.encoded() }
    private func save() {
        do {
            let typed = command.hasPrefix(";") || command.hasPrefix("；") ? String(command.dropFirst()) : command
            store(try library.saving(Snippet(id: editing ?? UUID(), name: name, command: typed, text: text))); clear()
        } catch { self.error = Self.explanation(error) }
    }
    private static func explanation(_ error: SnippetError) -> String {
        switch error {
        case .name: "名前は1〜50文字で、改行を入れずに付けてください。"
        case .command: "コマンドは、半角の英数字・ハイフン・アンダースコアで32文字までです。先頭にハイフンは使えません。"
        case .reserved(let command): "「;\(command)」は決まった使い道があります。別のコマンドにしてください。"
        case .taken(let name): "そのコマンドは「\(name)」で使っています。別のコマンドにしてください。"
        case .text: "内容は\(SnippetLibrary.maximumText.formatted())文字までです。改行とタブ以外の制御文字は使えません。"
        case .tooMany: "登録できるのは\(SnippetLibrary.maximumCount)件、合計\(SnippetLibrary.maximumTotal.formatted())文字までです。"
        }
    }
}
