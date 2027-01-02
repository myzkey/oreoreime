import SwiftUI
import AppKit
import Domain
import SettingsFeature

/// What is learned, where, and the words learned so far, on one page.
struct LearningView: View {
    @ObservedObject var model: SettingsModel
    let resources: SettingsResources
    @State private var resetConfirmation = false
    @State private var showAdvancedApplications = false
    var body: some View {
        SettingsPage {
            SettingsCard(title: "学習") {
                SettingsToggleRow(title: "確定した候補を学習する", detail: "読み・表記と直前の語、選んだ回数・見送った回数を保存します。データはこのMacの中だけに置き、外部には送りません。",
                    identifier: "settings.learning.enabled", value: $model.learning)
                Divider()
                SettingsToggleRow(title: "保存済みの学習を候補の順位に使う", detail: "よく選ぶ候補や、直前の語に続けて選んだ候補を上に、見送った候補を下に並べます。",
                    identifier: "settings.learning.use", value: $model.useLearning)
            }
            SettingsCard(title: "学習するアプリ") {
                SettingsToggleRow(title: "すべてのアプリで学習する", detail: "オフにすると、選んだアプリだけで学習します。パスワード欄などの保護された入力では、どちらでも学習しません。",
                    identifier: "settings.learning.everywhere", value: $model.learnsEverywhere)
                if !model.learnsEverywhere {
                    Divider()
                    ForEach(model.applicationIDs, id: \.self) { identifier in
                        HStack {
                            let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: identifier)
                            if let url {
                                Image(nsImage: NSWorkspace.shared.icon(forFile: url.path)).resizable().frame(width: 24, height: 24)
                            } else { Image(systemName: "app").frame(width: 24, height: 24) }
                            Text(applicationName(identifier, url: url))
                            Spacer()
                            Button { model.removeApplication(identifier) } label: { Image(systemName: "minus.circle") }
                                .buttonStyle(.borderless).accessibilityLabel("\(applicationName(identifier, url: url))を学習対象から外す")
                                .accessibilityIdentifier("settings.learning.remove.\(identifier)")
                        }
                    }
                    if model.applicationIDs.isEmpty {
                        Label("学習対象のアプリが選ばれていません", systemImage: "info.circle")
                            .foregroundStyle(model.learning ? .orange : .secondary)
                        Text("「アプリを追加」から選択してください。未選択の状態では学習しません。")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                    Button("アプリを追加…", systemImage: "plus") {
                        Task { @MainActor in
                            let identifiers: [String]?
                            if let picker = resources.selectApplications { identifiers = await picker() }
                            else { identifiers = await chooseApplications() }
                            for identifier in identifiers ?? [] { model.addApplication(identifier) }
                        }
                    }.accessibilityIdentifier("settings.learning.add")
                    DisclosureGroup("詳細：Bundle IDを編集", isExpanded: $showAdvancedApplications) {
                        TextEditor(text: $model.applications)
                            .font(.system(.body, design: .monospaced)).frame(minHeight: 75)
                            .accessibilityLabel("学習を許可するアプリのBundle ID").accessibilityIdentifier("settings.learning.applications")
                        Text("Bundle IDを1行に1件入力します。")
                            .font(.caption).foregroundStyle(.secondary)
                    }.accessibilityIdentifier("settings.learning.advanced")
                        .accessibilityAction { showAdvancedApplications.toggle() }
                }
                HStack {
                    if model.learningDirty {
                        Label("未保存の変更があります", systemImage: "pencil.circle")
                            .font(.callout).foregroundStyle(.secondary).accessibilityIdentifier("settings.learning.unsaved")
                        Button("変更を破棄") { model.discardLearningChanges() }.accessibilityIdentifier("settings.learning.discard")
                    }
                    Spacer()
                    Button("変更を保存") {
                        perform { await model.saveLearning() }
                    }.accessibilityIdentifier("settings.learning.save").buttonStyle(.borderedProminent).disabled(!model.available || !model.learningDirty)
                }
                Text("学習データはこのMacに平文で保存します。機密入力の完全な検出は保証できません。")
                    .font(.caption).foregroundStyle(.secondary)
            }
            history
        }
        // Words confirmed since the window was opened are shown without saving anything.
        .task { await model.reload() }
    }
    private var history: some View {
        let entries = model.filteredHistory
        return VStack(alignment: .leading, spacing: 14) {
            Text("学習履歴").font(.system(size: 13, weight: .semibold)).padding(.leading, 4)
                .accessibilityAddTraits(.isHeader)
            HStack(spacing: 12) {
                SettingsSearch(label: "学習履歴を検索", text: $model.historySearch, identifier: "settings.history.search")
                Picker("並び順", selection: $model.historySort) {
                    Text("確定回数が多い順").tag(LearningHistorySort.count)
                    Text("読み順").tag(LearningHistorySort.reading)
                }.frame(width: 220).accessibilityIdentifier("settings.history.sort")
                Button { perform { await model.reload() } } label: { Image(systemName: "arrow.clockwise") }
                    .help("履歴を更新").accessibilityLabel("履歴を更新")
                    .accessibilityIdentifier("settings.history.refresh").disabled(!model.available)
            }
            HStack {
                Text(model.historySearch.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                    ? "全\(model.snapshot.statistics.count)件"
                    : "\(entries.count)件表示 / 全\(model.snapshot.statistics.count)件")
                    .accessibilityIdentifier("settings.history.count")
                Spacer()
                if !model.learning { Text("新しい確定の記録はオフです") }
            }.font(.callout).foregroundStyle(.secondary)
            Table(entries) {
                TableColumn("表記") { Text($0.key.surface).textSelection(.enabled) }.width(min: 110, ideal: 180)
                TableColumn("読み") { Text($0.key.reading).foregroundStyle(.secondary).textSelection(.enabled) }.width(min: 100, ideal: 160)
                TableColumn("確定回数") { Text("\($0.positiveCount)回").monospacedDigit() }.width(70)
                TableColumn("見送り") { Text($0.negativeCount == 0 ? "–" : "\($0.negativeCount)回").monospacedDigit().foregroundStyle(.secondary) }.width(55)
                TableColumn("") { entry in
                    Button(role: .destructive) { perform { await model.resetStatistics(key: entry.key) } } label: { Image(systemName: "trash") }
                        .buttonStyle(.borderless).help("この語句の学習を削除")
                        .accessibilityLabel("\(entry.key.surface)（\(entry.key.reading)）の学習を削除")
                        .accessibilityIdentifier("settings.history.delete.\(entry.key.reading).\(entry.key.surface)")
                        .disabled(!model.available)
                }.width(30)
            }.alternatingRowBackgrounds(.disabled).scrollContentBackground(.hidden).overlay {
                if entries.isEmpty {
                    ContentUnavailableView {
                        Label(model.snapshot.statistics.isEmpty ? "学習履歴がありません" : "一致する履歴がありません", systemImage: "clock.arrow.circlepath")
                    } description: {
                        Text(model.snapshot.statistics.isEmpty ? "学習がオンのときに候補を確定すると表示されます。" : "別の読みや表記で検索してください。")
                            .accessibilityIdentifier(model.snapshot.statistics.isEmpty ? "settings.history.empty" : "settings.history.no-match")
                    } actions: {
                        if !model.snapshot.statistics.isEmpty {
                            Button("検索をクリア") { model.historySearch = "" }
                                .accessibilityIdentifier("settings.history.clear-search")
                        }
                    }
                }
            }
            .frame(height: min(340, max(220, CGFloat(entries.count) * 32 + 32)))
            .settingsSurface()
            Text("「見送り」は、下にある別の候補を選んだ回数です（最大3回）。その語を選ぶと0に戻ります。入力日時や文章全体は保存していません。")
                .font(.caption).foregroundStyle(.secondary)
            HStack {
                Spacer()
                Button("学習データをすべて消去…", role: .destructive) { resetConfirmation = true }
                    .accessibilityIdentifier("settings.learning.reset-all")
                    .disabled(model.snapshot.statistics.isEmpty || !model.available)
                    .confirmationDialog("学習データを消去しますか？", isPresented: $resetConfirmation) {
                        Button("学習データを消去", role: .destructive) { UserDefaults.standard.removeObject(forKey: SnippetUses.preferenceKey); perform { await model.resetAllStatistics(confirmed: true) } }
                            .accessibilityIdentifier("settings.learning.confirm-reset")
                        Button("キャンセル", role: .cancel) { }.accessibilityIdentifier("settings.learning.cancel-reset")
                    } message: { Text("すべての学習履歴と確定回数を消去します。変換ルールとユーザ辞書は残ります。") }
            }
        }
    }
    private func perform(_ action: @escaping @MainActor () async -> Void) {
        Task { @MainActor in await action() }
    }
}
