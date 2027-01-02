import SwiftUI
import AppKit
import UniformTypeIdentifiers
import Domain
import SettingsFeature

public enum SettingsSection: String, CaseIterable, Identifiable {
    case privacy, applications, typing, appearance, dictionary, snippets, rules, learning, history, backup, updates
    public var id: Self { self }
    var title: String {
        switch self {
        case .rules: "変換ルール"
        case .dictionary: "ユーザ辞書"
        case .snippets: "定型文"
        case .learning: "学習"
        case .history: "学習履歴"
        case .privacy: "入力とショートカット"
        case .typing: "ローマ字と記号"
        case .applications: "アプリごとの設定"
        case .appearance: "見た目"
        case .backup: "バックアップ"
        case .updates: "アップデート"
        }
    }
    var symbol: String {
        switch self {
        case .rules: "line.3.horizontal.decrease.circle"
        case .dictionary: "book.closed"
        case .snippets: "text.quote"
        case .learning: "brain"
        case .history: "clock.arrow.circlepath"
        case .privacy: "keyboard"
        case .typing: "character.cursor.ibeam"
        case .applications: "square.grid.2x2"
        case .appearance: "circle.lefthalf.filled"
        case .backup: "externaldrive"
        case .updates: "arrow.triangle.2.circlepath"
        }
    }
    var tint: Color {
        switch self {
        case .rules: .blue
        case .dictionary: .purple
        case .snippets: .brown
        case .learning: .orange
        case .history: .mint
        case .privacy: .teal
        case .typing: .cyan
        case .applications: .gray
        case .appearance: .pink
        case .backup: .green
        case .updates: .indigo
        }
    }
    var detail: String {
        switch self {
        case .rules: "候補の除外や優先順位を設定します。"
        case .dictionary: "よく使う単語を変換候補に追加します。"
        case .snippets: "よく書く文章を登録し、セミコロンから呼び出します。"
        case .learning: "このMacに保存する学習を管理します。"
        case .history: "確定した読み・表記と、その確定回数を確認します。"
        case .privacy: "入力操作と、データの保存について。"
        case .applications: "ターミナルなど、使い方の違うアプリだけ変えられます。"
        case .typing: "キーを打ったときに出るかなと記号を選びます。"
        case .appearance: "候補パネルの透け具合・並べ方・動きを選びます。"
        case .backup: "辞書・ルール・設定を書き出し、あとから復元します。"
        case .updates: "更新をダウンロードし、都合のよいときに適用します。"
        }
    }
}

@MainActor public final class SettingsNavigation: ObservableObject {
    @Published public var section: SettingsSection?
    public init(section: SettingsSection = .privacy) { self.section = section }
}

public struct SettingsResources {
    public let storageURL: URL
    public let licensesURL: URL?
    public let versionLabel: String
    public let openPositionPermission: (@MainActor () -> Void)?
    public let positionPermissionGranted: (@MainActor () -> Bool)?
    public let selectApplications: (@MainActor () async -> [String]?)?
    public let selectDictionary: (@MainActor () async -> URL?)?
    public let selectBackup: (@MainActor () async -> URL?)?
    public let selectBackupDestination: (@MainActor () async -> URL?)?
    public let clipboard: ClipboardModel?
    public init(storageURL: URL, licensesURL: URL?, versionLabel: String, selectApplications: (@MainActor () async -> [String]?)? = nil, openPositionPermission: (@MainActor () -> Void)? = nil,positionPermissionGranted: (@MainActor () -> Bool)? = nil, selectDictionary: (@MainActor () async -> URL?)? = nil,
                selectBackup: (@MainActor () async -> URL?)? = nil, selectBackupDestination: (@MainActor () async -> URL?)? = nil, clipboard: ClipboardModel? = nil) {
        self.clipboard = clipboard
        self.storageURL = storageURL; self.licensesURL = licensesURL; self.versionLabel = versionLabel
        self.positionPermissionGranted = positionPermissionGranted
        self.openPositionPermission = openPositionPermission
        self.selectApplications = selectApplications
        self.selectDictionary = selectDictionary
        self.selectBackup = selectBackup; self.selectBackupDestination = selectBackupDestination
    }
}

public struct SettingsView: View {
    @StateObject private var navigation: SettingsNavigation
    @StateObject private var model: SettingsModel
    @StateObject private var updates: UpdateModel
    @AppStorage(Preferences.correctionCandidates.key) private var correctionCandidatesEnabled = Preferences.correctionCandidates.defaultValue
    @AppStorage(Preferences.proofreading.key) private var proofreadingEnabled = Preferences.proofreading.defaultValue
    @AppStorage(Preferences.automaticSuggestions.key) private var automaticSuggestionsEnabled = Preferences.automaticSuggestions.defaultValue
    @AppStorage(Preferences.liveConversion.key) private var liveConversion = LiveConversionMode(preferences: .standard)
    @AppStorage(Preferences.panelTransparency.key) private var panelTransparency = Preferences.panelTransparency.defaultValue
    @AppStorage(Preferences.panelAnimation.key) private var panelAnimation = Preferences.panelAnimation.defaultValue
    @AppStorage(Preferences.panelHorizontal.key) private var panelHorizontal = Preferences.panelHorizontal.defaultValue
    @AppStorage(Preferences.candidateShortcuts.key) private var shortcutPreferences = Preferences.candidateShortcuts.defaultValue
    @AppStorage(Preferences.privateInput.key) private var privateEnabled = Preferences.privateInput.defaultValue
    @AppStorage(Preferences.privateApplications.key) private var privateApplications = Preferences.privateApplications.defaultValue
    @AppStorage(Preferences.privateUsesDictionary.key) private var privateUsesDictionary = Preferences.privateUsesDictionary.defaultValue
    @AppStorage(Preferences.privateUsesSnippets.key) private var privateUsesSnippets = Preferences.privateUsesSnippets.defaultValue
    @State private var shortcutError = ""
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    private var shortcuts: CandidateShortcuts { CandidateShortcuts.decode(shortcutPreferences) }
    @State private var positionGranted = false
    @State private var resetConfirmation = false
    @State private var showAdvancedApplications = false
    @State private var showImportIssues = false
    private enum Field { case ruleReading, dictionaryReading }
    @FocusState private var focusedField: Field?
    private let resources: SettingsResources
    public init(model: SettingsModel, resources: SettingsResources, initialSection: SettingsSection = .privacy, navigation: SettingsNavigation? = nil, updates: UpdateModel? = nil) {
        _model = StateObject(wrappedValue: model)
        _updates = StateObject(wrappedValue: updates ?? UpdateModel())
        _navigation = StateObject(wrappedValue: navigation ?? SettingsNavigation(section: initialSection))
        self.resources = resources
    }
    private var current: SettingsSection { navigation.section ?? .privacy }
    private var filteredRules: [CandidateRule] { model.filteredRules }
    private var filteredEntries: [DictionaryEntry] { model.filteredEntries }
    public var body: some View {
        NavigationSplitView {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 11) {
                    Text("あ").font(.system(size: 23, weight: .medium, design: .rounded))
                        .foregroundStyle(.white).frame(width: 42, height: 42)
                        .background(Color.accentColor.gradient, in: RoundedRectangle(cornerRadius: 12))
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 3) {
                        Text("OreoreIME").font(.system(size: 15, weight: .semibold))
                        Text("日本語入力の設定").font(.caption).foregroundStyle(.secondary)
                    }
                }.padding(.horizontal, 18).padding(.top, 18).padding(.bottom, 24)
                List(SettingsSection.allCases, selection: $navigation.section) { item in
                    HStack(spacing: 10) {
                        SettingsSymbol(name: item.symbol, tint: item.tint, size: 25)
                        Text(item.title).font(.system(size: 12, weight: .medium)).lineLimit(1)
                    }.padding(.vertical, 5).tag(item)
                }
                .listStyle(.sidebar).scrollContentBackground(.hidden)
                Spacer(minLength: 12)
                VStack(alignment: .leading, spacing: 8) {
                    Divider()
                    Label("変換はオフライン", systemImage: "lock.shield")
                        .font(.caption).foregroundStyle(.secondary)
                    Text(resources.versionLabel).font(.caption2).foregroundStyle(.tertiary)
                }.padding(18)
            }
            .navigationSplitViewColumnWidth(min: 195, ideal: 210, max: 240)
            .navigationTitle("OreoreIME")
        } detail: {
            VStack(alignment: .leading, spacing: 0) {
                VStack(alignment: .leading, spacing: 5) {
                    Text(current.title).font(.system(size: 26, weight: .bold)).accessibilityAddTraits(.isHeader)
                    Text(current.detail).font(.callout).foregroundStyle(.secondary)
                }
                .padding(.leading, 4).frame(maxWidth: 680, alignment: .leading)
                .padding(.horizontal, 32).padding(.top, 14).padding(.bottom, 20)
                .frame(maxWidth: .infinity)
                Group {
                    switch current {
                    case .rules: rules
                    case .dictionary: dictionary
                    case .snippets: SnippetsView(clipboard: resources.clipboard)
                    case .learning: learningView
                    case .history: historyView
                    case .privacy: help
                    case .typing: RomanTableView()
                    case .applications: ApplicationsView(resources: resources)
                    case .appearance: appearanceView
                    case .backup: BackupView(model: model, resources: resources)
                    case .updates: updateView
                    }
                }.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                    .id(current)
                    .transition(.asymmetric(insertion: .opacity.combined(with: .offset(y: 8)), removal: .identity))
                    .animation(reduceMotion ? nil : .easeOut(duration: 0.22), value: current)
                if !model.status.isEmpty {
                    Label(model.status, systemImage: model.statusIsError ? "exclamationmark.triangle.fill" : "checkmark.circle.fill")
                        .font(.callout).foregroundStyle(model.statusIsError ? .orange : .secondary)
                        .padding(.horizontal, 14).padding(.vertical, 10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background((model.statusIsError ? Color.orange : Color.green).opacity(0.07), in: RoundedRectangle(cornerRadius: 10))
                        .padding(.horizontal, 24).padding(.bottom, 14)
                        .accessibilityIdentifier("settings.status")
                }
            }.background(Color(nsColor: .windowBackgroundColor))
        }
        .navigationSplitViewStyle(.balanced)
        .frame(minWidth: 780, minHeight: 590)
        .disabled(model.busy)
        .task { await model.reload() }
        .sheet(item: Binding(get: { model.dictionaryImport }, set: { if $0 == nil { model.cancelDictionaryImport() } })) { preview in
            dictionaryImportPreview(preview)
        }
        .onChange(of: model.dictionaryImport?.id) { _, _ in showImportIssues = false }
        .alert("取り込めませんでした", isPresented: Binding(get: { !model.dictionaryImportError.isEmpty }, set: { if !$0 { model.dismissDictionaryImportError() } })) {
            Button("閉じる") { model.dismissDictionaryImportError() }.accessibilityIdentifier("settings.dictionary.import-error-close")
        } message: { Text(model.dictionaryImportError) }
        .task(id: current) { if current == .history { await model.reload() } }
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.didBecomeKeyNotification)) { notification in
            guard (notification.object as? NSWindow)?.identifier?.rawValue == "OreoreIMESettings" else { return }
            Task { await model.reload() }
        }
    }
    private var rules: some View {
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
                        actionID: "settings.rule.start", action: { focusedField = .ruleReading })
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
                        TextField("読み", text: $model.reading, prompt: Text("例：そしき")).accessibilityIdentifier("settings.rule.reading").focused($focusedField, equals: .ruleReading)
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
    private var updateView: some View {
        SettingsPage {
            SettingsCard(title: "現在のバージョン") {
                HStack(alignment: .firstTextBaseline) {
                    Text("OreoreIME").font(.system(size: 21, weight: .semibold))
                    Spacer()
                    Text(resources.versionLabel).font(.system(size: 15, weight: .medium, design: .rounded)).foregroundStyle(.secondary)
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
    private var dictionary: some View {
        SettingsPage {
            SettingsCard(title: "単語をまとめて取り込む・書き出す") {
                Text("ほかの日本語入力や表計算ソフトのCSV・TSVファイル（UTF-8）、SKK辞書（UTF-8かEUC-JP）、Appleのユーザ辞書の.plistを読み込めます。Appleの辞書は「システム設定 → キーボード → ユーザ辞書」で単語を選び、デスクトップへドラッグすると書き出せます。")
                    .font(.callout).foregroundStyle(.secondary)
                HStack {
                    Button("ファイルを選択…", systemImage: "doc.badge.plus") {
                        Task { @MainActor in
                            let url: URL?
                            if let select = resources.selectDictionary { url = await select() }
                            else { url = await chooseDictionary() }
                            if let url { await model.prepareDictionaryImport(from: url) }
                        }
                    }.accessibilityIdentifier("settings.dictionary.import").disabled(!model.available)
                    Button("CSVに書き出す…", systemImage: "square.and.arrow.up") {
                        Task { @MainActor in if let url = await chooseExport() { await model.exportDictionary(to: url) } }
                    }.accessibilityIdentifier("settings.dictionary.export").disabled(!model.available || model.snapshot.dictionary.isEmpty)
                }
                if model.formulaCount > 0 {
                    HStack(alignment: .firstTextBaseline) {
                        Text("「=」や「@」などで始まる語が\(model.formulaCount)件あり、表計算ソフトでは数式として扱われます。表計算ソフトで開くときは、先頭に「'」を付けた専用のファイルを使ってください（取り込み直しには使えません）。")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        Spacer()
                        Button("表計算ソフト用に書き出す…") {
                            Task { @MainActor in if let url = await chooseExport(forSpreadsheets: true) { await model.exportDictionary(to: url, forSpreadsheets: true) } }
                        }.accessibilityIdentifier("settings.dictionary.export-spreadsheet").disabled(!model.available)
                    }
                }
            }
            if !model.dictionarySources.isEmpty { importedSources }
            SettingsSearch(label: "ユーザ辞書を検索", text: $model.dictionarySearch)
            VStack(alignment: .leading, spacing: 0) {
                HStack {
                    Text("登録済みの単語").font(.system(size: 13, weight: .semibold))
                    Spacer()
                    Text("\(filteredEntries.count)件").font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                }.padding(16)
                Divider().opacity(0.5)
                if filteredEntries.isEmpty {
                    SettingsEmptyState(title: model.dictionarySearch.isEmpty ? "いつもの言葉を、すぐに" : "一致する単語がありません",
                        detail: model.dictionarySearch.isEmpty ? "名前や専門用語を、いつもの読みで変換できるようにします。" : "別の読みや表記で検索してください。",
                        symbol: "book.closed", tint: .purple,
                        actionTitle: model.dictionarySearch.isEmpty ? "最初の単語を登録する" : nil,
                        actionID: "settings.dictionary.start", action: { focusedField = .dictionaryReading })
                } else {
                    Table(filteredEntries) {
                        TableColumn("表記") { Text($0.key.surface) }.width(min: 80, ideal: 120)
                        TableColumn("読み") { Text($0.key.reading).foregroundStyle(.secondary) }.width(min: 80, ideal: 100)
                        TableColumn("注釈") { entry in
                            Text(model.snapshot.isBlocked(entry.key) ? "除外ルールあり" : entry.annotation)
                                .foregroundStyle(model.snapshot.isBlocked(entry.key) ? .orange : .secondary)
                        }
                        TableColumn("") { entry in
                            HStack(spacing: 12) {
                                Button {
                                    model.prepareRule(for: entry); navigation.section = .rules
                                } label: { Image(systemName: model.snapshot.rules[entry.key] == nil ? "pin" : "line.3.horizontal.decrease.circle") }
                                .accessibilityIdentifier("settings.dictionary.rule.\(entry.id)").help("この単語の変換ルールを開く").accessibilityLabel("\(entry.key.surface)の変換ルールを開く")
                                Button {
                                    model.edit(entry)
                                } label: { Image(systemName: "pencil") }
                                .accessibilityIdentifier("settings.dictionary.edit.\(entry.id)").help("単語を編集").accessibilityLabel("\(entry.key.surface)を編集")
                                Button(role: .destructive) { perform { await model.removeEntry(entry.id) } } label: { Image(systemName: "trash") }
                                    .accessibilityIdentifier("settings.dictionary.delete.\(entry.id)").help("単語を削除").accessibilityLabel("\(entry.key.surface)を削除")
                            }.buttonStyle(.borderless)
                        }.width(85)
                    }
                    .alternatingRowBackgrounds(.disabled).scrollContentBackground(.hidden)
                    .frame(height: min(280, max(140, CGFloat(filteredEntries.count) * 32 + 32)))
                }
            }
            .settingsSurface()
            SettingsCard(title: model.editingEntry == nil ? "単語を追加" : "単語を編集") {
                VStack(spacing: 12) {
                    Form {
                        TextField("読み", text: $model.dictionaryReading, prompt: Text("かなで入力")).accessibilityIdentifier("settings.dictionary.reading").focused($focusedField, equals: .dictionaryReading)
                        TextField("表記", text: $model.dictionarySurface).accessibilityIdentifier("settings.dictionary.surface")
                        TextField("注釈", text: $model.annotation, prompt: Text("任意")).accessibilityIdentifier("settings.dictionary.annotation")
                    }.formStyle(.columns).textFieldStyle(.roundedBorder)
                    HStack {
                        Spacer()
                        if model.editingEntry != nil { Button("キャンセル") { model.clearDictionaryDraft() } }
                        Button(model.editingEntry == nil ? "追加" : "変更を保存") {
                            perform { await model.saveEntry() }
                        }.accessibilityIdentifier("settings.dictionary.save").buttonStyle(.borderedProminent).disabled(model.dictionaryReading.isEmpty || model.dictionarySurface.isEmpty || !model.available)
                    }
                }
            }
            Text("行のピンボタンから、読みと表記を引き継いで変換ルールを作れます。保存するまで候補の順位は変わりません。")
                .font(.caption).foregroundStyle(.secondary)
        }
    }
    private func dictionaryImportPreview(_ preview: DictionaryImportPreview) -> some View {
        let existing = model.dictionaryImportExistingKeys
        let added = model.dictionaryImportNewCount, updated = model.dictionaryImportUpdatedKeys
        return VStack(alignment: .leading, spacing: 16) {
            Text("取り込む単語を確認").font(.title2.bold())
            Text(preview.fileName).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            Text("追加\(added)件・\(updated.isEmpty ? "" : "注釈を更新\(updated.count)件・")登録済み\(preview.entries.count - added - updated.count)件・ファイル内の重複\(preview.duplicateCount)件・取り込み対象外\(preview.issues.count)件")
                .font(.callout).accessibilityIdentifier("settings.dictionary.import-summary")
            if let table = preview.table { importColumns(table) }
            Table(preview.entries) {
                TableColumn("表記") { Text($0.key.surface).lineLimit(2) }.width(min: 120, ideal: 180)
                TableColumn("読み") { Text($0.key.reading).foregroundStyle(.secondary) }.width(min: 100, ideal: 140)
                TableColumn("注釈") { Text($0.annotation).foregroundStyle(.secondary).lineLimit(1) }.width(min: 60, ideal: 120)
                TableColumn("処理") { Text(updated.contains($0.key) ? "注釈を更新" : existing.contains($0.key) ? "登録済み" : "追加") }.width(80)
            }.frame(minHeight: 180, idealHeight: 240, maxHeight: 300)
            if !preview.issues.isEmpty {
                Text(preview.issueSummary.prefix(4).map { "\($0.reason)：\($0.count)件" }.joined(separator: "、"))
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("settings.dictionary.import-issue-summary")
                DisclosureGroup("取り込めない項目の理由（\(preview.issues.count)件）", isExpanded: $showImportIssues) {
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 6) {
                            // One line of an SKK dictionary can leave out more than one candidate.
                            ForEach(Array(preview.issues.enumerated()), id: \.offset) { _, issue in
                                Text("\(issue.id)\(preview.format.countsLines ? "行目" : "番目")：\(issue.reason)").frame(maxWidth: .infinity, alignment: .leading)
                                    .accessibilityIdentifier("settings.dictionary.import-issue.\(issue.id)")
                            }
                        }.font(.callout).textSelection(.enabled)
                    }.frame(height: 90)
                }.accessibilityIdentifier("settings.dictionary.import-issues")
                    .accessibilityAction { showImportIssues.toggle() }
            }
            if let first = preview.cautions.first {
                Label("注意が必要な単語が\(preview.cautions.count)件あります。\(first.id)\(preview.format.countsLines ? "行目" : "番目")：\(first.reason)。出どころのわからないファイルなら、取り込まないでください。", systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.orange).font(.callout).fixedSize(horizontal: false, vertical: true).accessibilityIdentifier("settings.dictionary.import-cautions")
            }
            importSourceFields
                        Text("登録済みの単語は保持します。変換の除外ルールも引き続き適用されます。英字ショートカットの自動置換やiCloudとの自動同期は行いません。")
                .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            if model.statusIsError {
                Label(model.status, systemImage: "exclamationmark.triangle").foregroundStyle(.orange)
                    .font(.callout).accessibilityIdentifier("settings.dictionary.import-save-error")
            }
            HStack {
                Spacer()
                Button("キャンセル") { model.cancelDictionaryImport() }.keyboardShortcut(.cancelAction)
                    .accessibilityIdentifier("settings.dictionary.import-cancel")
                Button("\(added + updated.count)件を取り込む") { perform { await model.importDictionary() } }
                    .buttonStyle(.borderedProminent).keyboardShortcut(.defaultAction)
                    .accessibilityIdentifier("settings.dictionary.import-confirm").disabled(!model.canImportDictionary || !model.available)
            }
        }.padding(24).frame(width: 660).background(Color(nsColor: .windowBackgroundColor))
            .disabled(model.busy).interactiveDismissDisabled(model.busy)
    }
    /// Where the words came from, kept with them. Nothing here is opened.
    private var importSourceFields: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("出典の記録").font(.callout.weight(.semibold))
            Grid(alignment: .leading, horizontalSpacing: 8, verticalSpacing: 6) {
                GridRow {
                    TextField("出典URL", text: $model.importSource.url, prompt: Text("https://…")).accessibilityIdentifier("settings.dictionary.import-source-url")
                    TextField("版", text: $model.importSource.version, prompt: Text("版・日付・コミット")).frame(width: 160)
                        .accessibilityIdentifier("settings.dictionary.import-source-version")
                }
                GridRow {
                    TextField("ライセンス", text: $model.importSource.license, prompt: Text("ライセンス")).accessibilityIdentifier("settings.dictionary.import-source-license")
                        .gridCellColumns(2)
                }
                GridRow {
                    TextField("著作権表示", text: $model.importSource.notice, prompt: Text("著作権表示"), axis: .vertical).lineLimit(1...3)
                        .accessibilityIdentifier("settings.dictionary.import-source-notice").gridCellColumns(2)
                }
            }.labelsHidden().textFieldStyle(.roundedBorder)
            Text("ファイルに書かれていた分は入力済みです。利用条件は配布元で確かめてください。")
                .font(.caption).foregroundStyle(.secondary)
        }
    }
    private var importedSources: some View {
        SettingsCard(title: "取り込んだ辞書") {
            ForEach(model.dictionarySources) { source in
                VStack(alignment: .leading, spacing: 2) {
                    HStack {
                        Text(source.fileName).lineLimit(1).truncationMode(.middle)
                        Spacer()
                        Text("\(source.format)・\(source.added)件追加・\(source.importedAt.formatted(date: .numeric, time: .omitted))")
                            .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                    }
                    Text([source.license.isEmpty ? "ライセンス未記録" : source.license, source.version, source.url].filter { !$0.isEmpty }.joined(separator: "・"))
                        .font(.caption).foregroundStyle(.secondary).lineLimit(2).textSelection(.enabled)
                    if !source.notice.isEmpty {
                        Text(source.notice).font(.caption2).foregroundStyle(.secondary).lineLimit(3).textSelection(.enabled)
                    }
                }.accessibilityElement(children: .combine).accessibilityIdentifier("settings.dictionary.source.\(source.id)")
                if source.id != model.dictionarySources.last?.id { Divider() }
            }
        }
    }
    private func importColumns(_ table: DictionaryTable) -> some View {
        func choose(_ change: (inout DictionaryTable.Columns) -> Void) {
            var columns = table.columns; change(&columns)
            perform { await model.assignImportColumns(columns, hasHeader: table.hasHeader) }
        }
        func column(_ title: String, _ id: String, _ value: Int, _ change: @escaping (inout DictionaryTable.Columns, Int) -> Void) -> some View {
            Picker(title, selection: Binding(get: { value }, set: { new in choose { change(&$0, new) } })) {
                if id == "annotation" { Text("なし").tag(-1) }
                ForEach(0..<min(table.columnCount, 20), id: \.self) { Text(table.title(ofColumn: $0)).tag($0) }
            }.accessibilityIdentifier("settings.dictionary.import-column.\(id)")
        }
        return VStack(alignment: .leading, spacing: 8) {
            HStack {
                column("読み", "reading", table.columns.reading) { $0.reading = $1 }
                column("表記", "surface", table.columns.surface) { $0.surface = $1 }
                column("注釈", "annotation", table.columns.annotation ?? -1) { $0.annotation = $1 < 0 ? nil : $1 }
            }
            HStack(spacing: 20) {
                Toggle("1行目は見出し", isOn: Binding(get: { table.hasHeader }, set: { new in perform { await model.assignImportColumns(table.columns, hasHeader: new) } }))
                    .accessibilityIdentifier("settings.dictionary.import-header")
                Toggle("登録済みの単語は注釈だけ更新する", isOn: $model.importReplacesAnnotations)
                    .accessibilityIdentifier("settings.dictionary.import-replace")
            }.toggleStyle(.checkbox)
        }
    }
    private func chooseExport(forSpreadsheets: Bool = false) async -> URL? {
        let picker = NSSavePanel()
        picker.title = "ユーザ辞書を書き出す"; picker.prompt = "書き出す"
        picker.allowedContentTypes = [.commaSeparatedText]; picker.nameFieldStringValue = forSpreadsheets ? "OreoreIMEユーザ辞書（表計算用）.csv" : "OreoreIMEユーザ辞書.csv"
        let response: NSApplication.ModalResponse = await withCheckedContinuation { continuation in
            picker.begin { continuation.resume(returning: $0) }
        }
        return response == .OK ? picker.url : nil
    }
    private func chooseDictionary() async -> URL? {
        let picker = NSOpenPanel()
        picker.title = "単語を取り込む"; picker.prompt = "内容を確認"
        // SKK dictionaries are named like 「SKK-JISYO.L」. Whatever is chosen is only read as text.
        picker.allowedContentTypes = [.propertyList, .commaSeparatedText, .tabSeparatedText, .plainText, .data]
        picker.allowsMultipleSelection = false; picker.canChooseDirectories = false
        let response: NSApplication.ModalResponse = await withCheckedContinuation { continuation in
            picker.begin { continuation.resume(returning: $0) }
        }
        return response == .OK ? picker.url : nil
    }
    private var learningView: some View {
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
            SettingsCard(title: "学習履歴") {
                LabeledContent("保存済みの語句", value: "\(model.snapshot.statistics.count)件")
                Button("学習履歴を見る", systemImage: "clock.arrow.circlepath") { navigation.section = .history }
                    .accessibilityIdentifier("settings.learning.history")
            }
        }
    }
    private var historyView: some View {
        let entries = model.filteredHistory
        return SettingsPage {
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
                    } actions: {
                        if model.snapshot.statistics.isEmpty {
                            Button("学習の設定を開く") { navigation.section = .learning }
                                .accessibilityIdentifier("settings.history.configure")
                        } else {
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
    private var appearanceView: some View {
        SettingsPage {
            PanelPreview(transparency: panelTransparency, animates: panelAnimation, horizontal: panelHorizontal)
            SettingsCard(title: "候補パネル") {
                HStack(spacing: 14) {
                    Text("透明度").fontWeight(.medium)
                    // Rounded here instead of with `step`, which draws tick marks.
                    Slider(value: Binding(get: { panelTransparency }, set: { panelTransparency = ($0 * 20).rounded() / 20 }), in: 0...1) { Text("候補パネルの透明度") }
                        .labelsHidden().accessibilityIdentifier("settings.panel.transparency")
                    Text(panelTransparency, format: .percent.precision(.fractionLength(0)))
                        .monospacedDigit().foregroundStyle(.secondary).frame(width: 46, alignment: .trailing)
                }
                Divider()
                HStack {
                    Text("候補の並べ方").fontWeight(.medium)
                    Spacer()
                    Picker("候補の並べ方", selection: $panelHorizontal) {
                        Text("縦").tag(false)
                        Text("横").tag(true)
                    }.labelsHidden().pickerStyle(.segmented).fixedSize().accessibilityIdentifier("settings.panel.horizontal")
                }
                Divider()
                SettingsToggleRow(title: "アニメーション", detail: "候補の表示・選択・ページ送り・確定などをなめらかに動かします。macOSの「視差効果を減らす」がオンのときは動きません。",
                    identifier: "settings.panel.animation", value: $panelAnimation)
            }
            Text("次に候補を表示したときから反映されます。")
                .font(.caption).foregroundStyle(.secondary).padding(.leading, 4)
        }
    }
    private var liveConversionDetail: String {
        switch liveConversion {
        case .off: "Spaceを押すまで変換しません。"
        case .learned: "いつも同じ表記を選んでいる読み（3文字以上、2回以上）だけ、入力が止まったときに変換します。Escで読みへ戻せます。戻して確定すると、その読みは次から自動で変換しません。"
        case .always: "入力中に漢字かな交じりへ変換します。Spaceで候補を選び、Escで読みへ戻せます。"
        }
    }
    private var help: some View {
        SettingsPage {
            SettingsCard(title: "変換方法") {
                SettingsToggleRow(title: "入力中に候補を表示", detail: "かなを保ったまま候補を表示します。Space・↓で選び、Returnで確定します。選択前のReturnは読みを確定します。",
                    identifier: "settings.automatic-suggestions", value: $automaticSuggestionsEnabled)
                Divider()
                SettingsToggleRow(title: "打ち間違いの候補を表示", detail: "読みが不自然なときだけ、正しいと思われる語を「もしかして」と付けて候補に加えます。自動では置き換えません。",
                    identifier: "settings.correction-candidates", value: $correctionCandidatesEnabled)
                Divider()
                SettingsToggleRow(title: "校正の候補", detail: "候補を選んでいるときに⌃⌥Kを押すと、「頭痛が痛い」「見れる」などの直し方を理由つきで表示します。選んで確定したときだけ直り、Escで戻せます。",
                    identifier: "settings.proofreading", value: $proofreadingEnabled)
                Divider()
                HStack {
                    Text("ライブ変換").fontWeight(.medium)
                    Spacer()
                    Picker("ライブ変換", selection: $liveConversion) {
                        Text("オフ").tag(LiveConversionMode.off)
                        Text("学習した語だけ").tag(LiveConversionMode.learned)
                        Text("常に").tag(LiveConversionMode.always)
                    }.labelsHidden().pickerStyle(.segmented).fixedSize().accessibilityIdentifier("settings.live-conversion")
                }
                Text(liveConversionDetail).font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            SettingsCard(title: "候補の調整") {
                HStack {
                    Text("選択した候補を除外")
                    Spacer()
                    ShortcutRecorder(label: "選択した候補を除外", identifier: "settings.shortcuts.block", value: shortcuts.block,
                        onBegin: { shortcutError = "" }, onRecord: { saveShortcut($0, isBlock: true) })
                        .fixedSize().frame(height: 28)
                }.accessibilityElement(children: .contain)
                HStack {
                    Text("直前の変更を取り消す")
                    Spacer()
                    ShortcutRecorder(label: "直前の変更を取り消す", identifier: "settings.shortcuts.undo", value: shortcuts.undo,
                        onBegin: { shortcutError = "" }, onRecord: { saveShortcut($0, isBlock: false) })
                        .fixedSize().frame(height: 28)
                }.accessibilityElement(children: .contain)
                Text("ボタンをクリックしてキーを押すと変更できます。Escでキャンセルします。")
                    .font(.caption).foregroundStyle(.secondary)
                if !shortcutError.isEmpty {
                    Text(shortcutError).foregroundStyle(.red).font(.callout)
                        .accessibilityIdentifier("settings.shortcuts.error")
                }
                Button("ショートカットを初期値に戻す") {
                    shortcutPreferences = shortcuts.resettingCandidateKeys().encoded(); shortcutError = ""
                }.accessibilityIdentifier("settings.shortcuts.reset")
                Text("Space・上下キーで対象を選び、\(shortcuts.block.display)で除外します。Returnで確定する必要はありません。\(shortcuts.undo.display)で直前の変更を取り消せます。")
                    .font(.caption).foregroundStyle(.secondary)
            }
            SettingsCard(title: "キー操作") {
                KeyBindingsView(shortcuts: shortcuts) { shortcutPreferences = $0.encoded() }
            }
            if let openPositionPermission=resources.openPositionPermission {
                SettingsCard(title: "候補の位置追従") {
                    Text("許可しなくても、入力・変換・確定はすべて使えます。許可すると、スクロールや画面移動に候補ウインドウが付いていきます。")
                    Text("読むのは、入力中の欄の位置と、打っている文字のある1行（512文字まで）だけです。パスワード欄では読みません。保存も送信もしません。")
                        .font(.callout).foregroundStyle(.secondary)
                    LabeledContent("許可状況",value:positionGranted ? "有効" : "未許可")
                        .accessibilityIdentifier("settings.position-access-status")
                    Button("候補位置の追従を許可…") {
                        openPositionPermission()
                        positionGranted=resources.positionPermissionGranted?() ?? false
                    }.accessibilityIdentifier("settings.position-access")
                }
                .onAppear {positionGranted=resources.positionPermissionGranted?() ?? false}
                .onReceive(NotificationCenter.default.publisher(for:NSApplication.didBecomeActiveNotification)) { _ in
                    positionGranted=resources.positionPermissionGranted?() ?? false
                }
            }
            SettingsCard(title: "保存とプライバシー") {
                Text("変換はオフラインで動作します。入力全体・周辺文章・キー操作列は保存しません。更新の確認・ダウンロードだけ通信し、入力内容や辞書・学習データは送りません。")
                Text("除外は読みと表記の完全一致です。候補がない場合もReturnで読みを確定できます。")
                Button("保存フォルダを開く") { NSWorkspace.shared.activateFileViewerSelecting([resources.storageURL]) }
                Button("第三者ライセンスを開く") {
                    if let url = resources.licensesURL { NSWorkspace.shared.open(url) }
                }
            }
            SettingsCard(title: "このアプリについて") {
                LabeledContent("バージョン", value: resources.versionLabel)
                Text("試作版です。変換エンジンの構成によっては、候補の並べ替えにこのMac上で動くニューラルモデルを使います。")
                    .font(.callout).foregroundStyle(.secondary)
            }
        }
    }
    private func saveShortcut(_ shortcut: CandidateShortcut, isBlock: Bool) {
        var updated = shortcuts
        if isBlock { updated.block = shortcut } else { updated.undo = shortcut }
        if let error = updated.validationError {
            switch error {
            case .duplicate: shortcutError = "このキーはほかの操作に使っています。別のキーを指定してください。"
            case .modifierRequired: shortcutError = "Control・Option・Commandなどの修飾キーと組み合わせてください。"
            case .unsupportedKey: shortcutError = "文字・数字・Deleteキーを指定してください。"
            case .reserved: shortcutError = "このキーは既存の入力操作やアプリ操作で使用しています。別のキーを指定してください。"
            }
            return
        }
        shortcutPreferences = updated.encoded(); shortcutError = ""
    }
    private func title(_ kind: RuleKind) -> String {
        switch kind { case .block: "除外"; case .pin: "ピン留め"; case .boost: "優先度を上げる"; case .demote: "優先度を下げる" }
    }
    private func perform(_ action: @escaping @MainActor () async -> Void) {
        Task { @MainActor in await action() }
    }
}
