import SwiftUI
import Domain

/// Symbols are ordinary entries of the table with a choice of usual outputs.
private struct SymbolChoice: Identifiable {
    let id: String, title: String
    let keys: [String]
    let options: [[String]]
    static let all = [
        SymbolChoice(id: "punctuation", title: "句読点（, .）", keys: [",", "."], options: [["、", "。"], ["，", "．"], ["、", "．"], ["，", "。"], [",", "."]]),
        SymbolChoice(id: "marks", title: "感嘆符・疑問符（! ?）", keys: ["!", "?"], options: [["！", "？"], ["!", "?"]]),
        SymbolChoice(id: "brackets", title: "かっこ（[ ]）", keys: ["[", "]"], options: [["「", "」"], ["［", "］"], ["【", "】"], ["[", "]"]]),
        SymbolChoice(id: "parentheses", title: "丸かっこ（( )）", keys: ["(", ")"], options: [["(", ")"], ["（", "）"]]),
        SymbolChoice(id: "dash", title: "長音・ハイフン（-）", keys: ["-"], options: [["ー"], ["-"], ["－"]]),
        SymbolChoice(id: "slash", title: "スラッシュ（/）", keys: ["/"], options: [["/"], ["・"], ["／"]])
    ]
    static let keys = Set(all.flatMap(\.keys))
}

struct RomanTableView: View {
    @AppStorage(RomanTable.preferenceKey) private var preference = ""
    @AppStorage(KeyboardInput.key) private var keyboardInput = KeyboardInput.romaji
    @State private var input = ""
    @State private var output = ""
    @State private var error = ""
    @State private var search = ""
    @State private var showsStandard = false
    private var table: RomanTable { RomanTable.decode(preference) }
    private var changes: [(input: String, output: String)] {
        table.custom.filter { !SymbolChoice.keys.contains($0.key) }.sorted { $0.key < $1.key }.map { ($0.key, $0.value) }
    }
    private var standard: [(input: String, output: String)] {
        RomanTable.standardOutputs.filter { !SymbolChoice.keys.contains($0.key) && table.custom[$0.key] == nil
            && (search.isEmpty || $0.key.hasPrefix(search.lowercased()) || $0.value.hasPrefix(search)) }
            .sorted { ($0.key.count, $0.key) < ($1.key.count, $1.key) }.map { ($0.key, $0.value) }
    }
    var body: some View {
        SettingsPage {
            SettingsCard(title: "入力方式") {
                Picker("入力方式", selection: $keyboardInput) {
                    Text("ローマ字入力").tag(KeyboardInput.romaji)
                    Text("かな入力（JISキーボード）").tag(KeyboardInput.kana)
                }.pickerStyle(.radioGroup).labelsHidden().accessibilityIdentifier("settings.keyboardInput")
                Text(keyboardInput == .kana
                     ? "キーに書かれたかなをそのまま入力します。゛と゜は前のかなに付き、Shiftで小さいかなや「を」になります。USキーボードでは「ろ」と「ー」が打てません。"
                     : "ローマ字の綴りでかなを入力します。下の記号とローマ字の設定はこの方式で使います。")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            SettingsCard(title: "記号") {
                ForEach(SymbolChoice.all) { choice in
                    HStack {
                        Text(choice.title)
                        Spacer()
                        Picker(choice.title, selection: selection(choice)) {
                            let current = choice.keys.map(table.symbol)
                            ForEach(choice.options.contains(current) ? choice.options : choice.options + [current], id: \.self) {
                                Text($0.joined(separator: " ")).tag($0)
                            }
                        }.labelsHidden().fixedSize().accessibilityIdentifier("settings.roman.\(choice.id)")
                    }
                }
            }
            SettingsCard(title: "ローマ字の追加・変更") {
                HStack(spacing: 10) {
                    TextField("打つキー（例: zs）", text: $input).accessibilityLabel("打つキー").accessibilityIdentifier("settings.roman.input")
                    Image(systemName: "arrow.right").foregroundStyle(.secondary).accessibilityHidden(true)
                    TextField("出す文字（例: ☆）", text: $output).accessibilityLabel("出す文字").accessibilityIdentifier("settings.roman.output")
                    Button("保存") { add() }.disabled(input.isEmpty || output.isEmpty).accessibilityIdentifier("settings.roman.save")
                }.textFieldStyle(.roundedBorder).onSubmit { add() }
                if !error.isEmpty {
                    Text(error).foregroundStyle(.red).font(.callout).fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("settings.roman.error")
                }
                Text("同じキーの既定の綴りは置き換わります。打つキーは半角の英小文字と記号で、6文字までです。")
                    .font(.caption).foregroundStyle(.secondary)
                if !changes.isEmpty { Divider() }
                ForEach(changes, id: \.input) { change in
                    row(change.input, change.output) {
                        Button("元に戻す") { reset([change.input]) }
                            .accessibilityLabel("\(change.input)を元に戻す").accessibilityIdentifier("settings.roman.remove.\(change.input)")
                    }
                }
            }
            SettingsCard(title: "既定のローマ字") {
                DisclosureGroup("既定の綴りを見る", isExpanded: $showsStandard) {
                    VStack(alignment: .leading, spacing: 10) {
                        TextField("キーまたはかなで検索", text: $search).textFieldStyle(.roundedBorder)
                            .accessibilityIdentifier("settings.roman.search")
                        ScrollView {
                            LazyVStack(alignment: .leading, spacing: 6) {
                                ForEach(standard, id: \.input) { entry in
                                    row(entry.input, entry.output) {
                                        Button("使わない") { save([entry.input: ""]) }
                                            .accessibilityLabel("\(entry.input)を使わない").accessibilityIdentifier("settings.roman.disable.\(entry.input)")
                                    }
                                }
                            }.padding(.trailing, 14)
                        }.frame(height: 220)
                    }.padding(.top, 10)
                }.accessibilityIdentifier("settings.roman.standard")
                Button("記号とローマ字を初期値に戻す") { preference = ""; error = "" }
                    .disabled(table == .standard).accessibilityIdentifier("settings.roman.reset")
            }
            Text("次に文字を打ち始めたときから反映されます。")
                .font(.caption).foregroundStyle(.secondary).padding(.leading, 4)
        }
    }
    private func row(_ input: String, _ output: String, @ViewBuilder action: () -> some View) -> some View {
        HStack(spacing: 12) {
            Text(input).font(.system(.body, design: .monospaced)).frame(width: 80, alignment: .leading)
            Text(output.isEmpty ? "使わない" : output).foregroundStyle(output.isEmpty ? .secondary : .primary)
            Spacer()
            action().controlSize(.small)
        }
    }
    private func selection(_ choice: SymbolChoice) -> Binding<[String]> {
        Binding(get: { choice.keys.map(table.symbol) }, set: { values in
            // A key that gives itself needs an entry only where the standard differs.
            let changed = Dictionary(uniqueKeysWithValues: zip(choice.keys, values))
            let plain = changed.filter { RomanTable.standardOutputs[$0.key] == nil && $0.key == $0.value }.map(\.key)
            apply { () throws(RomanTableError) in try table.resetting(plain).setting(changed.filter { !plain.contains($0.key) }) }
        })
    }
    private func add() {
        guard !input.isEmpty, !output.isEmpty else { return }
        if save([input: output]) { input = ""; output = "" }
    }
    @discardableResult private func save(_ changes: [String: String]) -> Bool { apply { () throws(RomanTableError) in try table.setting(changes) } }
    private func reset(_ inputs: [String]) { apply { () throws(RomanTableError) in try table.resetting(inputs) } }
    @discardableResult private func apply(_ change: () throws(RomanTableError) -> RomanTable) -> Bool {
        do { preference = try change().encoded(); error = ""; return true }
        catch { self.error = Self.explanation(error); return false }
    }
    private static func explanation(_ error: RomanTableError) -> String {
        switch error {
        case .invalidInput(let input): "「\(input)」は使えません。半角の英小文字と記号で、6文字までにしてください。"
        case .invalidOutput: "出す文字は8文字までです。半角の英小文字・空白・改行は使えません。"
        case .unreachable(let input): "「\(input)」は、途中で別の文字に変わるため打てません。別のキーにしてください。"
        case .hides(let input, let others): "「\(input)」を保存すると、「\(others.prefix(3).joined(separator: "」「"))」などが打てなくなります。別のキーにするか、先にそれらを「使わない」にしてください。"
        case .tooMany: "追加できるのは\(RomanTable.maximumEntries)件までです。"
        }
    }
}
