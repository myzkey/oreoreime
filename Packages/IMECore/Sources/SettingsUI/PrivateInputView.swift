import SwiftUI
import AppKit
import Domain

/// When nothing is learned or offered from before, and what is kept on this Mac.
struct PrivateInputView: View {
    let resources: SettingsResources
    @AppStorage(Preferences.privateInput.key) private var privateEnabled = Preferences.privateInput.defaultValue
    @AppStorage(Preferences.privateApplications.key) private var privateApplications = Preferences.privateApplications.defaultValue
    @AppStorage(Preferences.privateUsesDictionary.key) private var privateUsesDictionary = Preferences.privateUsesDictionary.defaultValue
    @AppStorage(Preferences.privateUsesSnippets.key) private var privateUsesSnippets = Preferences.privateUsesSnippets.defaultValue
    var body: some View {
        SettingsPage {
            SettingsCard(title: "プライベート入力") {
                SettingsToggleRow(title: "プライベート入力にする", detail: "オンの間は学習せず、これまでの履歴も候補に使いません。コピーした内容も出しません。変換はふだんどおりできます。入力メニューや、追加したキーでも切り替えられます。",
                    identifier: "settings.private.enabled", value: $privateEnabled)
                Divider()
                SettingsToggleRow(title: "ユーザ辞書を使う", detail: "オフにすると、プライベート入力中は登録した単語を候補に出しません。", identifier: "settings.private.dictionary", value: $privateUsesDictionary)
                SettingsToggleRow(title: "定型文を使う", detail: "オフにすると、プライベート入力中は「;」で定型文を呼び出せません。", identifier: "settings.private.snippets", value: $privateUsesSnippets)
                Divider()
                Text("いつもプライベート入力にするアプリ").font(.callout.weight(.semibold))
                ForEach(PrivateInput.identifiers(privateApplications), id: \.self) { identifier in
                    HStack {
                        let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: identifier)
                        if let url { Image(nsImage: NSWorkspace.shared.icon(forFile: url.path)).resizable().frame(width: 24, height: 24) }
                        else { Image(systemName: "app").frame(width: 24, height: 24) }
                        Text(applicationName(identifier, url: url))
                        Spacer()
                        Button { privateApplications = PrivateInput.identifiers(privateApplications).filter { $0 != identifier }.joined(separator: "\n") } label: { Image(systemName: "minus.circle") }
                            .buttonStyle(.borderless).accessibilityLabel("\(applicationName(identifier, url: url))を外す").accessibilityIdentifier("settings.private.remove.\(identifier)")
                    }
                }
                Button("アプリを追加…", systemImage: "plus") {
                    Task { @MainActor in
                        let chosen: [String]?
                        if let picker = resources.selectApplications { chosen = await picker() } else { chosen = await chooseApplications() }
                        privateApplications = PrivateInput.identifiers(([privateApplications] + (chosen ?? [])).joined(separator: "\n")).joined(separator: "\n")
                    }
                }.accessibilityIdentifier("settings.private.add")
            }
            SettingsCard(title: "保存とプライバシー") {
                Text("変換はオフラインで動作します。入力全体・周辺文章・キー操作列は保存しません。更新の確認・ダウンロードだけ通信し、入力内容や辞書・学習データは送りません。")
                Button("保存フォルダを開く") { NSWorkspace.shared.activateFileViewerSelecting([resources.storageURL]) }
            }
        }
    }
}
