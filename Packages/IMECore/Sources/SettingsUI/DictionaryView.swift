import SwiftUI
import AppKit
import UniformTypeIdentifiers
import Domain
import SettingsFeature

struct DictionaryView: View {
    @ObservedObject var model: SettingsModel
    let resources: SettingsResources
    /// Opens the rules page with a draft made from a word.
    let openRules: () -> Void
    @FocusState private var focusesReading: Bool
    @State private var showImportIssues = false
    private var filteredEntries: [DictionaryEntry] { model.filteredEntries }
    var body: some View {
        page
            .sheet(item: Binding(get: { model.dictionaryImport }, set: { if $0 == nil { model.cancelDictionaryImport() } })) { preview in
                dictionaryImportPreview(preview)
            }
            .onChange(of: model.dictionaryImport?.id) { _, _ in showImportIssues = false }
            .alert("取り込めませんでした", isPresented: Binding(get: { !model.dictionaryImportError.isEmpty }, set: { if !$0 { model.dismissDictionaryImportError() } })) {
                Button("閉じる") { model.dismissDictionaryImportError() }.accessibilityIdentifier("settings.dictionary.import-error-close")
            } message: { Text(model.dictionaryImportError) }
    }
    private var page: some View {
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
                        actionID: "settings.dictionary.start", action: { focusesReading = true })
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
                                    model.prepareRule(for: entry); openRules()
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
                        TextField("読み", text: $model.dictionaryReading, prompt: Text("かなで入力")).accessibilityIdentifier("settings.dictionary.reading").focused($focusesReading)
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
    private func perform(_ action: @escaping @MainActor () async -> Void) {
        Task { @MainActor in await action() }
    }
}
