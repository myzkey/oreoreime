import SwiftUI
import Domain

extension InputAction {
    var title: String {
        switch self {
        case .convert: "変換・次の候補"
        case .previousCandidate: "前の候補"
        case .nextPage: "次のページ"
        case .previousPage: "前のページ"
        case .confirm: "確定"
        case .cancel: "候補を閉じる・入力を取り消す"
        case .nextPhrase: "次の文節"
        case .previousPhrase: "前の文節"
        case .widenPhrase: "文節を伸ばす"
        case .narrowPhrase: "文節を縮める"
        case .confirmPhrase: "選んだ文節までを確定"
        case .hiragana: "ひらがなにする"
        case .katakana: "カタカナにする"
        case .halfKatakana: "半角カタカナにする"
        case .fullLatin: "全角英字にする"
        case .halfLatin: "半角英字にする"
        case .pin: "候補をピン留め"
        case .boost: "候補の優先度を上げる"
        case .demote: "候補の優先度を下げる"
        case .takeBack: "直前の確定を取り消す"
        case .reconvert: "選んだ文字を変換し直す"
        case .kanaMode: "ひらがな入力に切り替え"
        case .directMode: "直接入力に切り替え"
        case .privateInput: "プライベート入力のオン・オフ"
        case .proofread: "校正の候補を表示"
        }
    }
}

/// Every operation with the keys that always do it and the one that was added.
struct KeyBindingsView: View {
    let shortcuts: CandidateShortcuts
    let save: (CandidateShortcuts) -> Void
    /// Shown under the action it is about, which may be far down the list.
    @State private var notice: (action: InputAction, text: String, isError: Bool)?
    private static let groups: [(String, [InputAction])] = [
        ("変換と確定", [.convert, .previousCandidate, .nextPage, .previousPage, .confirm, .cancel, .takeBack, .reconvert]),
        ("文節", [.nextPhrase, .previousPhrase, .widenPhrase, .narrowPhrase, .confirmPhrase]),
        ("文字の種類と入力モード", [.hiragana, .katakana, .halfKatakana, .fullLatin, .halfLatin, .kanaMode, .directMode, .privateInput]),
        ("候補の優先度", [.pin, .boost, .demote]),
        ("校正", [.proofread])
    ]
    var body: some View {
        Text("はじめからあるキーはそのまま使えます。右のボタンで、操作ごとにキーを1つ追加できます。")
            .font(.callout).foregroundStyle(.secondary)
        ForEach(Self.groups, id: \.0) { name, actions in
            Divider()
            Text(name).font(.callout.weight(.semibold)).accessibilityAddTraits(.isHeader)
            ForEach(actions, id: \.self) { action in
                row(action)
                if let notice, notice.action == action {
                    Label(notice.text, systemImage: notice.isError ? "xmark.octagon" : "exclamationmark.triangle")
                        .font(.callout).foregroundStyle(notice.isError ? .red : .orange).fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("settings.keys.notice")
                }
            }
        }
        Divider()
        SettingsKeyRow(title: "表示中の候補を確定", keys: ["1 – 8"])
        SettingsKeyRow(title: "表示中の候補を選択", keys: ["クリック"])
        if !shortcuts.keys.isEmpty {
            Button("追加したキーをすべて消す") { var updated = shortcuts; updated.keys = [:]; save(updated); notice = nil }
                .accessibilityIdentifier("settings.keys.reset")
        }
    }
    private func row(_ action: InputAction) -> some View {
        HStack(spacing: 8) {
            SettingsKeyRow(title: action.title, keys: action.standardKeys.filter { $0.code != 76 }.map(\.display))
            ShortcutRecorder(label: action.title, identifier: "settings.keys.\(action.rawValue)", value: shortcuts.keys[action], placeholder: "追加…",
                             onBegin: { notice = nil }, onRecord: { choose($0, for: action) })
                .fixedSize().frame(minWidth: 74, minHeight: 26, alignment: .trailing)
            Button { var updated = shortcuts; updated.keys[action] = nil; save(updated); notice = nil } label: { Image(systemName: "xmark.circle.fill") }
                .buttonStyle(.plain).foregroundStyle(.secondary).opacity(shortcuts.keys[action] == nil ? 0 : 1).disabled(shortcuts.keys[action] == nil)
                .accessibilityHidden(shortcuts.keys[action] == nil)
                .accessibilityLabel("\(action.title)に追加したキーを消す").accessibilityIdentifier("settings.keys.remove.\(action.rawValue)")
        }.accessibilityElement(children: .contain)
    }
    private func choose(_ key: CandidateShortcut, for action: InputAction) {
        guard !action.standardKeys.contains(key) else { notice = (action, "\(key.display)は、はじめから「\(action.title)」に使えます。", false); return }
        if let error = key.actionError {
            let text = switch error {
            case .modifierRequired: "\(key.display)は文字の入力に使います。ControlかOptionと組み合わせるか、F1〜F20を指定してください。"
            case .reserved: "\(key.display)は、macOSやアプリの操作に使われるため指定できません。"
            case .unsupportedKey, .duplicate: "このキーは指定できません。"
            }
            notice = (action, text, true)
            return
        }
        if let other = shortcuts.keys.first(where: { $0.key != action && $0.value == key })?.key {
            notice = (action, "\(key.display)は「\(other.title)」に追加してあります。先にそちらを消してください。", true); return
        }
        if key == shortcuts.block || key == shortcuts.undo {
            notice = (action, "\(key.display)は「\(key == shortcuts.block ? "選択した候補を除外" : "直前の変更を取り消す")」に使っています。", true); return
        }
        var updated = shortcuts; updated.keys[action] = key; save(updated)
        notice = InputAction.standard(for: key).map { (action, "\(key.display)は、はじめは「\($0.title)」のキーです。両方が使える場面では「\(action.title)」が優先されます。", false) }
    }
}
