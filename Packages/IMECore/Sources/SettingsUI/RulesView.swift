import SwiftUI
import Domain
import SettingsFeature

struct RulesView: View {
    @ObservedObject var model: SettingsModel
    @FocusState private var focusesReading: Bool
    private var filteredRules: [CandidateRule] { model.filteredRules }
    var body: some View {
        SettingsPage {
            SettingsSearch(label: "変換ルールを検索", text: $model.ruleSearch)
            VStack(alignment: .leading, spacing: 0) {
                HStack {
                    Text("登録済みのルール").font(.system(size: 13, weight: .semibold))
                    Spacer()
                    Text("\(filteredRules.count)件").font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                }.padding(16)
                Divider().opacity(0.5)
                if filteredRules.isEmpty {
                    SettingsEmptyState(title: model.ruleSearch.isEmpty ? "変換を、あなた好みに" : "一致するルールがありません",
                        detail: model.ruleSearch.isEmpty ? "気になる候補を除外したり、よく使う表記を先頭に固定できます。" : "別の読みや表記で検索してください。",
                        symbol: "line.3.horizontal.decrease.circle", tint: .blue,
                        actionTitle: model.ruleSearch.isEmpty ? "最初のルールを作る" : nil,
                        actionID: "settings.rule.start", action: { focusesReading = true })
                } else {
                    Table(filteredRules) {
                        TableColumn("表記") { Text($0.key.surface) }.width(min: 80, ideal: 120)
                        TableColumn("読み") { Text($0.key.reading).foregroundStyle(.secondary) }.width(min: 80, ideal: 100)
                        TableColumn("動作") { rule in
                            Text(title(rule.kind) + (rule.weight > 0 ? "（\(rule.weight)）" : ""))
                        }.width(min: 90, ideal: 115)
                        TableColumn("有効") { rule in
                            Toggle("\(rule.key.surface)のルールを有効にする", isOn: Binding(get: { rule.enabled }, set: { enabled in
                                perform { await model.setRuleEnabled(rule, enabled: enabled) }
                            })).labelsHidden().toggleStyle(.checkbox)
                        }.width(36)
                        TableColumn("") { rule in
                            HStack(spacing: 12) {
                                Button { model.edit(rule) } label: { Image(systemName: "pencil") }
                                    .accessibilityIdentifier("settings.rule.edit.\(rule.id)").help("ルールを編集").accessibilityLabel("\(rule.key.surface)のルールを編集")
                                Button(role: .destructive) { perform { await model.removeRule(rule.id) } } label: { Image(systemName: "trash") }
                                    .accessibilityIdentifier("settings.rule.delete.\(rule.id)").help("ルールを削除").accessibilityLabel("\(rule.key.surface)のルールを削除")
                            }.buttonStyle(.borderless)
                        }.width(55)
                    }
                    .alternatingRowBackgrounds(.disabled).scrollContentBackground(.hidden)
                    .frame(height: min(280, max(130, CGFloat(filteredRules.count) * 32 + 32)))
                }
            }
            .settingsSurface()
            SettingsCard(title: model.editingRule == nil ? "ルールを追加" : "ルールを編集") {
                VStack(spacing: 12) {
                    Form {
                        TextField("読み", text: $model.reading, prompt: Text("例：そしき")).accessibilityIdentifier("settings.rule.reading").focused($focusesReading)
                        TextField("表記", text: $model.surface, prompt: Text("例：組織")).accessibilityIdentifier("settings.rule.surface")
                        Picker("動作", selection: $model.kind) {
                            ForEach(RuleKind.allCases, id: \.self) { Text(title($0)).tag($0) }
                        }
                        if model.kind == .boost || model.kind == .demote {
                            Picker("強さ", selection: $model.level) { ForEach(1...3, id: \.self) { Text("\($0)").tag($0) } }
                        }
                    }.formStyle(.columns).textFieldStyle(.roundedBorder)
                    HStack {
                        Button("直前のルール変更を元に戻す") { perform { await model.undoRule() } }.accessibilityIdentifier("settings.rule.undo").disabled(!model.canUndoRule || !model.available)
                        Spacer()
                        if model.editingRule != nil { Button("キャンセル") { model.clearRuleDraft() } }
                        Button(model.editingRule == nil ? "追加" : "変更を保存") {
                            perform { await model.saveRule() }
                        }.accessibilityIdentifier("settings.rule.save").buttonStyle(.borderedProminent).disabled(model.reading.isEmpty || model.surface.isEmpty || !model.available)
                    }
                }
            }
            Text("読みと表記の完全一致に適用します。除外は辞書や学習より優先されます。")
                .font(.caption).foregroundStyle(.secondary)
        }
    }
    private func title(_ kind: RuleKind) -> String {
        switch kind { case .block: "除外"; case .pin: "ピン留め"; case .boost: "優先度を上げる"; case .demote: "優先度を下げる" }
    }
    private func perform(_ action: @escaping @MainActor () async -> Void) {
        Task { @MainActor in await action() }
    }
}
