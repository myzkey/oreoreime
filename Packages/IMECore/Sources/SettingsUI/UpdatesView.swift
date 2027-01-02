import SwiftUI
import AppKit
import SettingsFeature

struct UpdatesView: View {
    @ObservedObject var updates: UpdateModel
    let resources: SettingsResources
    var body: some View {
        SettingsPage {
            SettingsCard(title: "このアプリについて") {
                HStack(alignment: .firstTextBaseline) {
                    Text("OreoreIME").font(.system(size: 21, weight: .semibold))
                    Spacer()
                    Text(resources.versionLabel).font(.system(size: 15, weight: .medium, design: .rounded)).foregroundStyle(.secondary)
                }
                Text("試作版です。変換エンジンの構成によっては、候補の並べ替えにこのMac上で動くニューラルモデルを使います。")
                    .font(.callout).foregroundStyle(.secondary)
                Button("第三者ライセンスを開く") {
                    if let url = resources.licensesURL { NSWorkspace.shared.open(url) }
                }
            }
            SettingsCard(title: "アップデート") {
                SettingsToggleRow(title: "更新を自動確認してダウンロードする", detail: "適用するタイミングは、あとから選べます。",
                    identifier: "settings.updates.automatic", value: Binding(get: { updates.available && updates.automatic }, set: { updates.setAutomatic($0) }))
                    .disabled(!updates.available)
                Divider()
                Label(updates.status, systemImage: updates.isReady ? "checkmark.circle" : "info.circle")
                    .font(.callout).foregroundStyle(.secondary).accessibilityIdentifier("settings.updates.status")
                if updates.isDownloading { ProgressView().controlSize(.small) }
                HStack {
                    Button("更新を確認") { updates.check() }.disabled(!updates.canCheck).accessibilityIdentifier("settings.updates.check")
                    Spacer()
                    if updates.waitingForInput {
                        Button("あとで更新する") { updates.postpone() }.accessibilityIdentifier("settings.updates.postpone")
                    }
                    Button("更新して再起動") { updates.apply() }
                        .buttonStyle(.borderedProminent).disabled(!updates.isReady || updates.waitingForInput)
                        .accessibilityIdentifier("settings.updates.install")
                }
                Text("入力を確定し、英字など別の入力ソースへ切り替えると更新できます。使用中の入力欄を保護するため、OreoreIMEを選択中は再起動しません。")
                    .font(.caption).foregroundStyle(.secondary)
            }
            SettingsCard(title: "通信とデータ") {
                Text("更新の確認とダウンロードだけ通信します。入力内容・変換ルール・ユーザ辞書・学習データは送信しません。")
                    .font(.callout).foregroundStyle(.secondary)
                Text("変換処理はオフラインのままです。更新後も保存済みの設定を引き継ぎます。")
                    .font(.callout).foregroundStyle(.secondary)
            }
        }
    }
}
