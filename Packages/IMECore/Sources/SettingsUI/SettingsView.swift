import SwiftUI
import AppKit
import Domain
import SettingsFeature

@MainActor public final class SettingsNavigation: ObservableObject {
    @Published public var section: SettingsSection?
    public init(section: SettingsSection = .input) { self.section = section }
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
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    private let resources: SettingsResources
    public init(model: SettingsModel, resources: SettingsResources, initialSection: SettingsSection = .input, navigation: SettingsNavigation? = nil, updates: UpdateModel? = nil) {
        _model = StateObject(wrappedValue: model)
        _updates = StateObject(wrappedValue: updates ?? UpdateModel())
        _navigation = StateObject(wrappedValue: navigation ?? SettingsNavigation(section: initialSection))
        self.resources = resources
    }
    private var current: SettingsSection { navigation.section ?? .input }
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
                }.padding(.horizontal, 18).padding(.top, 18).padding(.bottom, 14)
                List(selection: $navigation.section) {
                    ForEach(SettingsGroup.allCases) { group in
                        Section(group.title) {
                            ForEach(group.sections) { item in
                                HStack(spacing: 10) {
                                    SettingsSymbol(name: item.symbol, tint: item.tint, size: 22)
                                    Text(item.title).font(.system(size: 12, weight: .medium)).lineLimit(1)
                                }.padding(.vertical, 2).tag(item)
                                    .accessibilityIdentifier("settings.section.\(item.rawValue)")
                            }
                        }
                    }
                }
                .listStyle(.sidebar).scrollContentBackground(.hidden)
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
                    case .input: InputView(resources: resources)
                    case .typing: RomanTableView()
                    case .applications: ApplicationsView(resources: resources)
                    case .dictionary: DictionaryView(model: model, resources: resources, openRules: { navigation.section = .rules })
                    case .rules: RulesView(model: model)
                    case .snippets: SnippetsView(openClipboard: { navigation.section = .clipboard })
                    case .learning: LearningView(model: model, resources: resources)
                    case .clipboard: ClipboardView(clipboard: resources.clipboard)
                    case .privateInput: PrivateInputView(resources: resources)
                    case .backup: BackupView(model: model, resources: resources)
                    case .appearance: AppearanceView()
                    case .updates: UpdatesView(updates: updates, resources: resources)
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
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.didBecomeKeyNotification)) { notification in
            guard (notification.object as? NSWindow)?.identifier?.rawValue == "OreoreIMESettings" else { return }
            Task { await model.reload() }
        }
    }
}
