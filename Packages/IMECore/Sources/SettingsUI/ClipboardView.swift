import SwiftUI
import AppKit
import Domain
import SettingsFeature

/// The copies kept for typing, and how they are shown.
struct ClipboardView: View {
    let clipboard: ClipboardModel?
    var body: some View {
        SettingsPage {
            if let clipboard { ClipboardHistoryCards(clipboard: clipboard) }
            else {
                Text("この環境ではコピー履歴を使えません。")
                    .font(.callout).foregroundStyle(.secondary).accessibilityIdentifier("settings.clipboard.unavailable")
            }
        }
    }
}

private struct ClipboardHistoryCards: View {
    @ObservedObject var clipboard: ClipboardModel
    @AppStorage(Preferences.clipboardHidesPreview.key) private var hidesPreview = Preferences.clipboardHidesPreview.defaultValue
    var body: some View {
        SettingsCard(title: "コピーの履歴") {
            SettingsToggleRow(title: "コピーの履歴を使う", detail: "オンの間にコピーした文字を、新しい順に\(ClipboardHistory.maximumCount)件、24時間まで覚えます。メモリだけに置き、オフにするかOreoreIMEが終わると消えます。",
                identifier: "settings.clipboard.enabled", value: Binding(get: { clipboard.collects }, set: { clipboard.setCollects($0) }))
            Text("機密の印が付いたコピー、パスワード欄やプライベート入力中のコピーは覚えません。印のないパスワードは見分けられません。")
                .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            if clipboard.collects, !clipboard.readsFreely {
                Label("今は履歴を集められません。「;cp」を一度使ってから、システム設定の「プライバシーとセキュリティ」で、OreoreIMEのペーストを「許可」にしてください。", systemImage: "exclamationmark.triangle")
                    .font(.callout).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true).accessibilityIdentifier("settings.clipboard.blocked")
            }
            Divider()
            SettingsToggleRow(title: "候補に中身を出さない", detail: "画面を見られる場所では、文字数とコピーした時刻だけを出します。", identifier: "settings.clipboard.hides", value: $hidesPreview)
        }
        if !clipboard.history.items.isEmpty {
            let shown = clipboard.shownItems, total = clipboard.history.items.count
            SettingsCard(title: "履歴（\(total)件）") {
                SettingsSearch(label: "コピー履歴を検索", text: $clipboard.search, identifier: "settings.clipboard.search", prompt: "コピーした中身を検索")
                HStack {
                    Text(clipboard.isSearching ? "\(shown.count)件表示 / 全\(total)件" : "全\(total)件")
                        .font(.callout).foregroundStyle(.secondary).accessibilityIdentifier("settings.clipboard.count")
                    Spacer()
                    // It clears the whole history, not only what the search shows.
                    Button(clipboard.isSearching ? "全\(total)件を消す" : "すべて消す", role: .destructive) { clipboard.clear() }
                        .help("検索に関係なく、履歴をすべて消します").accessibilityIdentifier("settings.clipboard.clear")
                }
                if shown.isEmpty {
                    VStack(spacing: 6) {
                        Text("一致するコピーがありません").font(.callout)
                        Text(hidesPreview ? "中身は出しませんが、中身から探しています。" : "別の言葉で検索してください。").font(.caption).foregroundStyle(.secondary)
                        Button("検索をクリア") { clipboard.search = "" }.accessibilityIdentifier("settings.clipboard.clear-search")
                    }.frame(maxWidth: .infinity).padding(.vertical, 12).accessibilityElement(children: .contain).accessibilityIdentifier("settings.clipboard.no-match")
                } else {
                    ScrollView {
                        LazyVStack(spacing: 8) {
                            ForEach(Array(shown.enumerated()), id: \.element.id) { index, item in
                                HStack {
                                    Text(hidesPreview ? "\(item.text.count)文字" : Snippet(name: "", text: item.text).preview(40)).lineLimit(1)
                                    Spacer()
                                    Text(item.age(at: Date())).font(.caption).foregroundStyle(.secondary)
                                    Button(role: .destructive) { clipboard.remove(item.id) } label: { Image(systemName: "trash") }
                                        .buttonStyle(.borderless).help("履歴から消す").accessibilityLabel("\(index + 1)件目を消す").accessibilityIdentifier("settings.clipboard.remove.\(index)")
                                }
                            }
                        }
                    }.frame(maxHeight: 180)
                }
            }
        }
        SettingsCard(title: "呼び出し方") {
            Text("ひらがな入力で「;cp」と打つと、今コピーしている文字を入れられます。定型文に「{{clipboard}}」と書くと、呼び出したときにその位置へ入ります。「{{clipboard:select}}」なら、履歴から選んで入れます。")
                .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }
    }
}
