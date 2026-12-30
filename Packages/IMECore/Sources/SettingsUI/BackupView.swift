import SwiftUI
import AppKit
import UniformTypeIdentifiers
import SettingsFeature

struct BackupView: View {
    @ObservedObject var model: SettingsModel
    let resources: SettingsResources
    @State private var includesLearning = false
    @State private var confirmsReplacing = false
    var body: some View {
        SettingsPage {
            SettingsCard(title: "バックアップを作る") {
                Text("ユーザ辞書・変換ルール・設定を1つのファイルに書き出します。別のMacへの移行や、再インストールの前に使えます。")
                    .font(.callout).foregroundStyle(.secondary)
                SettingsToggleRow(title: "学習履歴も含める", detail: "これまでに確定した言葉がファイルに入ります。",
                    identifier: "settings.backup.learning", value: $includesLearning)
                SettingsToggleRow(title: "パスフレーズで暗号化する", detail: "パスフレーズを忘れると復元できません。パスフレーズはどこにも保存しません。",
                    identifier: "settings.backup.encrypt", value: $model.backupEncrypts)
                if model.backupEncrypts {
                    SecureField("パスフレーズ（\(BackupSeal.minimumPassphrase)文字以上）", text: $model.backupPassphrase)
                        .textContentType(.newPassword).accessibilityIdentifier("settings.backup.passphrase")
                    SecureField("もう一度", text: $model.backupPassphraseAgain)
                        .textContentType(.newPassword).accessibilityIdentifier("settings.backup.passphrase-again")
                } else {
                    Label("暗号化しないファイルは、手に入れただれでも読めます。", systemImage: "exclamationmark.triangle")
                        .font(.callout).foregroundStyle(.orange).accessibilityIdentifier("settings.backup.plain-warning")
                }
                Button("書き出す…", systemImage: "square.and.arrow.up") {
                    Task { @MainActor in
                        let url: URL?
                        if let select = resources.selectBackupDestination { url = await select() } else { url = await chooseDestination() }
                        if let url { await model.exportBackup(to: url, includingLearning: includesLearning) }
                    }
                }.accessibilityIdentifier("settings.backup.export").disabled(!model.available || model.exportProblem != nil)
            }
            SettingsCard(title: "バックアップから復元する") {
                Text("ファイルの内容と、今のデータとの違いを確認してから復元します。")
                    .font(.callout).foregroundStyle(.secondary)
                Button("ファイルを選択…", systemImage: "arrow.counterclockwise") {
                    Task { @MainActor in
                        let url: URL?
                        if let select = resources.selectBackup { url = await select() } else { url = await chooseBackup() }
                        if let url { await model.prepareRestore(from: url) }
                    }
                }.accessibilityIdentifier("settings.backup.restore").disabled(!model.available)
            }
        }
        .sheet(item: Binding(get: { model.backupPreview }, set: { if $0 == nil { model.cancelRestore() } })) { preview($0) }
        .sheet(item: Binding(get: { model.lockedBackup }, set: { if $0 == nil { model.cancelUnlock() } })) { UnlockView(model: model, locked: $0) }
        .alert("復元できませんでした", isPresented: Binding(get: { !model.backupError.isEmpty }, set: { if !$0 { model.dismissBackupError() } })) {
            Button("閉じる") { model.dismissBackupError() }.accessibilityIdentifier("settings.backup.error-close")
        } message: { Text(model.backupError) }
    }
    private func preview(_ preview: BackupPreview) -> some View {
        let backup = preview.backup, counts = model.restoreCounts, options = model.restoreOptions
        return VStack(alignment: .leading, spacing: 16) {
            Text("復元する内容を確認").font(.title2.bold())
            Text([preview.fileName, backup.created.map { "\($0.formatted(date: .long, time: .shortened))に作成" }].compactMap { $0 }.joined(separator: "・"))
                .foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            Grid(alignment: .leading, horizontalSpacing: 24, verticalSpacing: 8) {
                GridRow { Text(""); Text("新しい"); Text("同じ"); Text("内容が違う") }.font(.caption).foregroundStyle(.secondary)
                row("ユーザ辞書", counts.entries)
                row("変換ルール", counts.rules)
                if backup.statistics != nil { row("学習履歴", counts.history) }
            }.accessibilityElement(children: .contain).accessibilityIdentifier("settings.backup.counts")
            if !backup.encrypted {
                Text("このファイルは暗号化されていません。復元した後、いらなければ削除してください。").font(.callout).foregroundStyle(.orange)
                    .fixedSize(horizontal: false, vertical: true).accessibilityIdentifier("settings.backup.plain-file")
            }
            if backup.duplicateCount + backup.invalidCount > 0 {
                Text("ファイル内の重複\(backup.duplicateCount)件と、読み取れない\(backup.invalidCount)件は復元しません。").font(.callout).foregroundStyle(.orange)
            }
            Divider()
            Picker("復元のしかた", selection: $model.restoreOptions.replacing) {
                Text("今のデータに追加する").tag(false)
                Text("今のデータを消して置き換える").tag(true)
            }.pickerStyle(.radioGroup).accessibilityIdentifier("settings.backup.mode")
            if !options.replacing {
                Picker("内容が違うとき", selection: $model.restoreOptions.preferringBackup) {
                    Text("今のデータを残す").tag(false)
                    Text("バックアップの内容にする").tag(true)
                }.pickerStyle(.radioGroup).accessibilityIdentifier("settings.backup.conflict")
            }
            Toggle("設定も復元する（入力・ローマ字・見た目・学習）", isOn: $model.restoreOptions.settings).accessibilityIdentifier("settings.backup.settings")
            if backup.statistics != nil {
                Toggle("学習履歴も復元する", isOn: $model.restoreOptions.learning).accessibilityIdentifier("settings.backup.history")
            }
            if options.replacing {
                Text("登録済みの単語とルール\(backup.statistics != nil && options.learning ? "、学習履歴" : "")は消えます。今のデータも残したいときは、先にバックアップを作ってください。")
                    .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            } else if backup.statistics != nil, options.learning {
                Text("学習履歴の回数は、多いほうに合わせます。").font(.caption).foregroundStyle(.secondary)
            }
            if model.statusIsError {
                Label(model.status, systemImage: "exclamationmark.triangle").foregroundStyle(.orange).font(.callout)
            }
            HStack {
                Spacer()
                Button("キャンセル") { model.cancelRestore() }.keyboardShortcut(.cancelAction).accessibilityIdentifier("settings.backup.cancel")
                Button(options.replacing ? "置き換える…" : "復元する") {
                    if options.replacing { confirmsReplacing = true } else { Task { await model.restoreBackup() } }
                }.buttonStyle(.borderedProminent).keyboardShortcut(.defaultAction).accessibilityIdentifier("settings.backup.confirm")
            }
        }
        .padding(24).frame(width: 520).background(Color(nsColor: .windowBackgroundColor))
        .disabled(model.busy).interactiveDismissDisabled(model.busy)
        .confirmationDialog("今のデータを消して置き換えますか？", isPresented: $confirmsReplacing) {
            Button("置き換える", role: .destructive) { Task { await model.restoreBackup(confirmed: true) } }
            Button("キャンセル", role: .cancel) {}
        } message: { Text("この操作は取り消せません。") }
    }
    private func row(_ title: String, _ count: RestoreCount) -> some View {
        GridRow {
            Text(title)
            ForEach(Array([count.added, count.same, count.conflicting].enumerated()), id: \.offset) { Text("\($0.element)件").monospacedDigit() }
        }
    }
    private func chooseDestination() async -> URL? {
        let picker = NSSavePanel(), day = Date().formatted(.iso8601.year().month().day())
        picker.title = "バックアップを書き出す"; picker.prompt = "書き出す"
        picker.allowedContentTypes = [.json]; picker.nameFieldStringValue = "OreoreIMEバックアップ-\(day).json"
        return await response(picker) == .OK ? picker.url : nil
    }
    private func chooseBackup() async -> URL? {
        let picker = NSOpenPanel()
        picker.title = "バックアップを選ぶ"; picker.prompt = "内容を確認"
        picker.allowedContentTypes = [.json]; picker.allowsMultipleSelection = false; picker.canChooseDirectories = false
        return await response(picker) == .OK ? picker.url : nil
    }
    private func response(_ panel: NSSavePanel) async -> NSApplication.ModalResponse {
        await withCheckedContinuation { continuation in panel.begin { continuation.resume(returning: $0) } }
    }
}

/// Asks for the passphrase of a locked backup. It is kept only while this is open.
private struct UnlockView: View {
    @ObservedObject var model: SettingsModel
    let locked: LockedBackup
    @State private var passphrase = ""
    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("パスフレーズを入力").font(.title2.bold())
            Text("\(locked.fileName)は暗号化されています。書き出したときのパスフレーズを入力してください。")
                .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            SecureField("パスフレーズ", text: $passphrase).accessibilityIdentifier("settings.backup.unlock-passphrase")
                .onSubmit { open() }
            if !model.unlockError.isEmpty {
                Label(model.unlockError, systemImage: "exclamationmark.triangle").foregroundStyle(.orange).font(.callout)
            }
            HStack {
                Spacer()
                Button("キャンセル") { model.cancelUnlock() }.keyboardShortcut(.cancelAction).accessibilityIdentifier("settings.backup.unlock-cancel")
                Button("開く") { open() }.buttonStyle(.borderedProminent).keyboardShortcut(.defaultAction)
                    .disabled(passphrase.isEmpty).accessibilityIdentifier("settings.backup.unlock")
            }
        }
        .padding(24).frame(width: 420).background(Color(nsColor: .windowBackgroundColor))
        .disabled(model.busy).interactiveDismissDisabled(model.busy)
    }
    private func open() {
        let given = passphrase
        Task { if await model.unlockBackup(passphrase: given) { passphrase = "" } }
    }
}
