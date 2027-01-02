import SwiftUI

/// The headings the sidebar groups its sections under, in order.
public enum SettingsGroup: String, CaseIterable, Identifiable {
    case input, words, data, other
    public var id: Self { self }
    var title: String {
        switch self {
        case .input: "入力"
        case .words: "言葉"
        case .data: "データとプライバシー"
        case .other: "その他"
        }
    }
    var sections: [SettingsSection] { SettingsSection.allCases.filter { $0.group == self } }
}

public enum SettingsSection: String, CaseIterable, Identifiable {
    case input, typing, applications
    case dictionary, rules, snippets
    case learning, clipboard, privateInput, backup
    case appearance, updates
    public var id: Self { self }
    /// Earlier names of the sections, so that a name kept from before still opens the page its settings are on now.
    public init?(rawValue: String) {
        switch rawValue {
        case "input", "privacy": self = .input
        case "typing": self = .typing
        case "applications": self = .applications
        case "dictionary": self = .dictionary
        case "rules": self = .rules
        case "snippets": self = .snippets
        case "learning", "history": self = .learning
        case "clipboard": self = .clipboard
        case "privateInput": self = .privateInput
        case "backup": self = .backup
        case "appearance": self = .appearance
        case "updates": self = .updates
        default: return nil
        }
    }
    public var rawValue: String {
        switch self {
        case .input: "input"
        case .typing: "typing"
        case .applications: "applications"
        case .dictionary: "dictionary"
        case .rules: "rules"
        case .snippets: "snippets"
        case .learning: "learning"
        case .clipboard: "clipboard"
        case .privateInput: "privateInput"
        case .backup: "backup"
        case .appearance: "appearance"
        case .updates: "updates"
        }
    }
    var group: SettingsGroup {
        switch self {
        case .input, .typing, .applications: .input
        case .dictionary, .rules, .snippets: .words
        case .learning, .clipboard, .privateInput, .backup: .data
        case .appearance, .updates: .other
        }
    }
    var title: String {
        switch self {
        case .input: "入力"
        case .typing: "ローマ字と記号"
        case .applications: "アプリごとの設定"
        case .dictionary: "ユーザ辞書"
        case .rules: "変換ルール"
        case .snippets: "定型文"
        case .learning: "学習"
        case .clipboard: "コピー履歴"
        case .privateInput: "プライベート入力"
        case .backup: "バックアップ"
        case .appearance: "見た目"
        case .updates: "アップデート"
        }
    }
    var symbol: String {
        switch self {
        case .input: "keyboard"
        case .typing: "character.cursor.ibeam"
        case .applications: "square.grid.2x2"
        case .dictionary: "book.closed"
        case .rules: "line.3.horizontal.decrease.circle"
        case .snippets: "text.quote"
        case .learning: "brain"
        case .clipboard: "doc.on.clipboard"
        case .privateInput: "eye.slash"
        case .backup: "externaldrive"
        case .appearance: "circle.lefthalf.filled"
        case .updates: "arrow.triangle.2.circlepath"
        }
    }
    var tint: Color {
        switch self {
        case .input: .teal
        case .typing: .cyan
        case .applications: .gray
        case .dictionary: .purple
        case .rules: .blue
        case .snippets: .brown
        case .learning: .orange
        case .clipboard: .yellow
        case .privateInput: .mint
        case .backup: .green
        case .appearance: .pink
        case .updates: .indigo
        }
    }
    var detail: String {
        switch self {
        case .input: "変換のしかたと、キー操作を選びます。"
        case .typing: "キーを打ったときに出るかなと記号を選びます。"
        case .applications: "ターミナルなど、使い方の違うアプリだけ変えられます。"
        case .dictionary: "よく使う単語を変換候補に追加します。"
        case .rules: "候補の除外や優先順位を設定します。"
        case .snippets: "よく書く文章を登録し、セミコロンから呼び出します。"
        case .learning: "このMacに保存する学習と、確定した読み・表記の履歴を管理します。"
        case .clipboard: "コピーした文字を、入力中に呼び出せるようにします。"
        case .privateInput: "学習や履歴を使わずに入力する場面と、データの保存について。"
        case .backup: "辞書・ルール・設定を書き出し、あとから復元します。"
        case .appearance: "候補パネルの透け具合と動き、ユーザ辞書の印を選びます。"
        case .updates: "更新をダウンロードし、都合のよいときに適用します。"
        }
    }
}
