import SwiftUI
import AppKit
import Domain

/// How typing turns into words, and the keys for it.
struct InputView: View {
    let resources: SettingsResources
    @AppStorage(Preferences.correctionCandidates.key) private var correctionCandidatesEnabled = Preferences.correctionCandidates.defaultValue
    @AppStorage(Preferences.proofreading.key) private var proofreadingEnabled = Preferences.proofreading.defaultValue
    @AppStorage(Preferences.fieldWords.key) private var fieldWordsEnabled = Preferences.fieldWords.defaultValue
    @AppStorage(Preferences.codePlaces.key) private var codePlacesEnabled = Preferences.codePlaces.defaultValue
    @AppStorage(Preferences.automaticSuggestions.key) private var automaticSuggestionsEnabled = Preferences.automaticSuggestions.defaultValue
    @AppStorage(Preferences.liveConversion.key) private var liveConversion = LiveConversionMode(preferences: .standard)
    @AppStorage(Preferences.candidateShortcuts.key) private var shortcutPreferences = Preferences.candidateShortcuts.defaultValue
    @State private var shortcutError = ""
    @State private var positionGranted = false
    private var shortcuts: CandidateShortcuts { CandidateShortcuts.decode(shortcutPreferences) }
    private var liveConversionDetail: String {
        switch liveConversion {
        case .off: "Spaceを押すまで変換しません。"
        case .learned: "いつも同じ表記を選んでいる読み（3文字以上、2回以上）だけ、入力が止まったときに変換します。Escで読みへ戻せます。戻して確定すると、その読みは次から自動で変換しません。"
        case .always: "入力中に漢字かな交じりへ変換します。Spaceで候補を選び、Escで読みへ戻せます。"
        }
    }
    var body: some View {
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
                SettingsToggleRow(title: "入力欄の語を補完", detail: "ローマ字で語の始まりや区切りの頭（lid → loadInvoiceDetails）を打ってTabを押すと、同じ入力欄にある英字の語から選べます。読むのはTabを押したときの前後1,000文字だけで、保存・送信・学習はしません。パスワード欄とプライベート入力では読みません。",
                    identifier: "settings.field-words", value: $fieldWordsEnabled)
                Divider()
                SettingsToggleRow(title: "コードの位置では英数字のまま入力", detail: "ひらがなのままでも、Markdownのコード（`code`、```のフェンスの中）では打った英数字と記号をそのまま入れます。文章・コメント・文字列では日本語になります。コードで日本語を書くときは、かなキーを押します。読むのは打ち始める位置の前の1,000文字だけで、保存・送信・学習はしません。パスワード欄とプライベート入力では読みません。",
                    identifier: "settings.code-places", value: $codePlacesEnabled)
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
                Text(liveConversionDetail).settingsNote()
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
                Text("除外は読みと表記の完全一致です。候補がない場合もReturnで読みを確定できます。")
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
}
