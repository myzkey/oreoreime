import SwiftUI
import AppKit
import UniformTypeIdentifiers
import Domain

/// What is different in single applications.
struct ApplicationsView: View {
    let resources: SettingsResources
    @AppStorage(Preferences.applicationProfiles.key) private var preference = Preferences.applicationProfiles.defaultValue
    private var profiles: ApplicationProfiles { ApplicationProfiles.decode(preference) }
    var body: some View {
        SettingsPage {
            SettingsCard(title: "アプリごとの設定") {
                Text("「全体と同じ」の項目は、「入力」と「学習」の設定に従います。ここにないアプリは、すべて全体の設定で動きます。")
                    .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                Button("アプリを追加…", systemImage: "plus") { add() }.accessibilityIdentifier("settings.profile.add")
            }
            ForEach(profiles.profiles) { profile in
                let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: profile.application), name = applicationName(profile.application, url: url)
                SettingsCard(title: name) {
                    Form {
                        choice("入力中の候補", profile, \.suggestions, "suggestions", [("表示する", true), ("表示しない", false)])
                        choice("ライブ変換", profile, \.liveConversion, "live", [("オフ", .off), ("学習した語だけ", .learned), ("常に", .always)])
                        choice("打ち間違いの候補", profile, \.corrections, "corrections", [("表示する", true), ("表示しない", false)])
                        choice("使い始めの入力", profile, \.starts, "starts", [("ひらがな", .hiragana), ("英数", .direct)], unset: "変えない")
                        choice("候補の順番", profile, \.candidateOrder, "order", [("学習した順", .learned), ("標準の順", .standard)])
                        choice("登録した語・取り込んだ辞書", profile, \.dictionary, "dictionary", [("使う", true), ("使わない", false)])
                        choice("英語のつづり", profile, \.english, "english", [("表示する", true), ("表示しない", false)])
                        choice("顔文字", profile, \.kaomoji, "kaomoji", [("表示する", true), ("表示しない", false)])
                        choice("入力欄の語の補完", profile, \.fieldWords, "field-words", [("使わない", false)])
                    }.formStyle(.columns)
                    HStack {
                        Text(profile.application).font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                        Spacer()
                        Button("設定を消す", role: .destructive) { store(profiles.removing(profile.application)) }
                            .accessibilityLabel("\(name)の設定を消す").accessibilityIdentifier("settings.profile.remove.\(profile.application)")
                    }
                }
            }
            if !profiles.profiles.isEmpty {
                Text("候補の順番と辞書は、そのアプリで使うものを減らすだけです。「学習」の設定やプライベート入力で使わないものは、ここで選んでも使いません。学習するかどうかは「学習」の設定に従います。")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            if profiles.profiles.contains(where: { $0.starts != nil }) {
                Text("使い始めの入力は、ほかのアプリから移ったときに切り替わります。その後は自由に変えられ、別のアプリへ移ると、前の入力に戻ります。")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }
    }
    private func choice<Value: Hashable>(_ title: String, _ profile: ApplicationProfile, _ path: WritableKeyPath<ApplicationProfile, Value?>, _ identifier: String, _ values: [(String, Value)], unset: String = "全体と同じ") -> some View {
        Picker(title, selection: Binding(get: { profile[keyPath: path] }, set: { value in
            var changed = profiles[profile.application] ?? profile
            changed[keyPath: path] = value; store(profiles.setting(changed))
        })) {
            Text(unset).tag(Value?.none)
            ForEach(values, id: \.1) { Text($0.0).tag(Value?.some($0.1)) }
        }.accessibilityIdentifier("settings.profile.\(identifier).\(profile.application)")
    }
    private func store(_ value: ApplicationProfiles) { preference = value.profiles.isEmpty ? "" : value.encoded() }
    private func add() {
        Task { @MainActor in
            let chosen: [String]?
            if let picker = resources.selectApplications { chosen = await picker() } else { chosen = await chooseApplications() }
            store((chosen ?? []).filter { profiles[$0] == nil }.reduce(profiles) { $0.setting(ApplicationProfile(application: $1)) })
        }
    }
}

@MainActor func applicationName(_ identifier: String, url: URL?) -> String {
    guard let url else { return identifier }
    let bundle = Bundle(url: url)
    return bundle?.object(forInfoDictionaryKey: "CFBundleDisplayName") as? String
        ?? bundle?.object(forInfoDictionaryKey: "CFBundleName") as? String
        ?? url.deletingPathExtension().lastPathComponent
}
@MainActor func chooseApplications() async -> [String]? {
    let picker = NSOpenPanel()
    picker.title = "アプリを選択"
    picker.prompt = "追加"; picker.allowedContentTypes = [.applicationBundle]
    picker.allowsMultipleSelection = true; picker.canChooseDirectories = false
    picker.directoryURL = URL(fileURLWithPath: "/Applications")
    let response: NSApplication.ModalResponse = await withCheckedContinuation { continuation in
        picker.begin { continuation.resume(returning: $0) }
    }
    guard response == .OK else { return nil }
    return picker.urls.compactMap { Bundle(url: $0)?.bundleIdentifier }
}
