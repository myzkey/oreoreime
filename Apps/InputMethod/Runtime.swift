import AppKit
import SwiftUI
import Domain
import Application
import Infrastructure
import ProcessEngine
import SettingsUI
import SettingsFeature
import Session
import Updating
import ApplicationServices
import Carbon

/// Switches shared by the input menu, the input session and the settings window.
enum InputPreference {
    case automaticSuggestions, correctionCandidates, proofreading, fieldWords, closingBrackets
    private var preference: Preference<Bool> {
        switch self {
        case .automaticSuggestions: Preferences.automaticSuggestions
        case .correctionCandidates: Preferences.correctionCandidates
        case .proofreading: Preferences.proofreading
        case .fieldWords: Preferences.fieldWords
        case .closingBrackets: Preferences.closingBrackets
        }
    }
    var isOn: Bool { preference.value(in: .standard) }
    func toggle() { UserDefaults.standard.set(!isOn, forKey: preference.key) }
}

@MainActor final class Runtime {
    static let shared = Runtime()
    private var positionPermissionTarget:String?
    let store: SQLiteStore?
    let engine = EngineAdapter(report: IMKDiagnostics.failure)
    let inputModes = InputModeSynchronization()
    private var shortcutCache: (raw: String?, value: CandidateShortcuts) = (nil, .defaults)
    private func configuredShortcuts() -> CandidateShortcuts {
        let raw = UserDefaults.standard.string(forKey: CandidateShortcuts.preferenceKey)
        if raw != shortcutCache.raw { shortcutCache = (raw, CandidateShortcuts.decode(raw)) }
        return shortcutCache.value
    }
    private var settings: NSWindow?
    private let settingsNavigation = SettingsNavigation()
    private final class WeakSession { weak var value: InputSession?; init(_ value: InputSession) { self.value = value } }
    private var sessions: [WeakSession] = []
    lazy var updates: UpdateModel = makeUpdates()
    private func makeUpdates() -> UpdateModel {
        return UpdateModel(driver: SparkleUpdateDriver(bundle: Bundle.main), preferences: UserDefaults.standard,
            isInputBusy: { [weak self] in
                guard let self else { return true }
                return hasPendingInput || inputModes.hasActiveClient
            }, quietPeriod: .milliseconds(750),
            prepareInstallation: { [weak self] in try await self?.prepareUpdate() })
    }
    private func prepareUpdate() async throws {
        let directory = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("io.github.myzkey.oreoreime/UpdateBackups")
        _ = try await UpdateBackup.shared.create(app: Bundle.main.bundleURL, directory: directory)
        await engine.shutdown()
    }
    private var hasPendingInput: Bool {
        sessions.removeAll { $0.value == nil }
        return sessions.contains { $0.value?.hasPendingWork == true }
    }
    init() {
        do { store = try SQLiteStore() } catch { store = nil; IMKDiagnostics.failure(.storeOpen, error) }
        inputModes.onBaseChange = { mode in
            let key = Preferences.persistentInputMode.key
            if UserDefaults.standard.string(forKey: key) != mode.rawValue {
                UserDefaults.standard.set(mode.rawValue, forKey: key)
            }
        }
        inputModes.onActiveClientChange = { [weak self] in self?.updates.activityChanged() }
    }
    private let romanTable = RomanTablePreference()
    private let snippets = SnippetPreference()
    private let profiles = ApplicationProfilePreference()
    private var startingModes = StartingModes()
    func profile(for application: String?) -> ApplicationProfile? { profiles.current()[application] }
    func startingMode(for application: String?, now: InputBehaviorMode) -> InputBehaviorMode? {
        startingModes.enter(application, now: now == .direct ? .direct : .hiragana, profiles: profiles.current()).map { $0 == .direct ? .direct : .hiragana }
    }
    private lazy var clipboard = ClipboardModel(source: SystemClipboard(), isPrivate: {
        SecureInput.protection(application: NSWorkspace.shared.frontmostApplication?.bundleIdentifier).isSheltered
    })
    func watchClipboard() { clipboard.watch() }
    private let addresses = Bundle.main.url(forResource: "postal-codes", withExtension: "tsv").flatMap(PostalCodeTable.init(url:))
    private let loanwords = Bundle.main.url(forResource: "loanwords", withExtension: "tsv").flatMap(LoanwordTable.init(url:))
    func makeInputSession(presenter: any CandidatePresenting) -> InputSession {
        let session = InputSession(composer: RomanComposer(table: romanTable.current), engine: engine, store: store, presenter: presenter, automaticSuggestionsEnabled: { InputPreference.automaticSuggestions.isOn }, liveConversion: { LiveConversionMode(preferences: .standard) }, shortcutSettings: { [weak self] in self?.configuredShortcuts() ?? .defaults }, addresses: addresses, loanwords: loanwords, correctsMistakes: { InputPreference.correctionCandidates.isOn }, snippets: { [snippets] in snippets.current() }, privacy: { PrivateInput(preferences: .standard) }, clipboard: clipboard, profiles: { [profiles] in profiles.current() }, snippetUses: SnippetUsePreference(), proofreads: { InputPreference.proofreading.isOn }, fieldWords: { InputPreference.fieldWords.isOn }, closingBrackets: { InputPreference.closingBrackets.isOn }, report: IMKDiagnostics.failure)
        session.onTogglePrivateInput = { [weak self] in self?.togglePrivateInput() }
        sessions.append(WeakSession(session))
        session.onActivityChanged = { [weak self] in self?.updates.activityChanged() }
        return session
    }
    func togglePrivateInput() {
        UserDefaults.standard.set(!UserDefaults.standard.bool(forKey: PrivateInput.enabledKey), forKey: PrivateInput.enabledKey)
        for session in sessions { session.value?.protectionChanged() }
    }
    /// Start the engine while the user is still reaching for the first key.
    func prepareEngine() { Task { await engine.prepare() } }
    func installApplicationMenu() {
        let main = NSMenu()
        let application = NSMenuItem(); let appMenu = NSMenu()
        appMenu.addItem(withTitle: "OreoreIME 設定…", action: #selector(AppMenuActions.settings), keyEquivalent: ",").target = AppMenuActions.shared
        appMenu.addItem(withTitle: "アップデート…", action: #selector(AppMenuActions.updates), keyEquivalent: "").target = AppMenuActions.shared
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "OreoreIME を終了", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        application.submenu = appMenu; main.addItem(application)
        let file = NSMenuItem(); let fileMenu = NSMenu(title: "ファイル")
        fileMenu.addItem(withTitle: "ウインドウを閉じる", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        file.submenu = fileMenu; main.addItem(file)
        let edit = NSMenuItem(); let editMenu = NSMenu(title: "編集")
        for (title, selector, key) in [("取り消す", "undo:", "z"), ("カット", "cut:", "x"),
                                       ("コピー", "copy:", "c"), ("ペースト", "paste:", "v"), ("すべてを選択", "selectAll:", "a")] {
            editMenu.addItem(withTitle: title, action: Selector(selector), keyEquivalent: key)
        }
        edit.submenu = editMenu; main.addItem(edit); NSApp.mainMenu = main
    }
    func showSettings(section: SettingsSection? = nil) {
        if let source=AccessibleCaret.lastClientBundleIdentifier {
            positionPermissionTarget=source
        } else if let front=NSWorkspace.shared.frontmostApplication?.bundleIdentifier,front != Bundle.main.bundleIdentifier {
            positionPermissionTarget=front
        }
        if let section { settingsNavigation.section = section }
        if settings == nil {
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 940, height: 780),
                                  styleMask: [.titled, .closable, .resizable, .miniaturizable, .fullSizeContentView], backing: .buffered, defer: false)
            window.title = "OreoreIME 設定"
            window.titleVisibility = .hidden; window.titlebarAppearsTransparent = true
            window.identifier = NSUserInterfaceItemIdentifier("OreoreIMESettings")
            window.minSize = NSSize(width: 780, height: 590)
            let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0.1"
            let build = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? ""
            let resources = SettingsResources(storageURL: SQLiteStore.defaultURL,
                licensesURL: Bundle.main.resourceURL?.appendingPathComponent("Licenses"), versionLabel: "\(version)（\(build)）",openPositionPermission: {
                    AccessibleCaret.requestPermission(for:self.positionPermissionTarget)
                    if #unavailable(macOS 27.3),let url=URL(string:"x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility") { NSWorkspace.shared.open(url) }
                },positionPermissionGranted:{
                    guard let target=self.positionPermissionTarget else{return false}
                    return AccessibleCaret.isGranted(for:target)
                }, clipboard: clipboard)
            window.contentView = NSHostingView(rootView: SettingsView(model: SettingsModel(store: store), resources: resources, navigation: settingsNavigation, updates: updates))
            window.isReleasedWhenClosed = false; window.center(); settings = window
        }
        NSApp.activate(ignoringOtherApps: true); settings?.makeKeyAndOrderFront(nil)
    }
    func terminationReply() -> NSApplication.TerminateReply {
        guard updates.canTerminate else { updates.installationPostponed(); return .terminateCancel }
        if updates.hasDownloadedUpdate {
            Task { @MainActor in
                do {
                    try await prepareUpdate()
                    guard updates.canTerminate else { updates.installationPostponed(); NSApp.reply(toApplicationShouldTerminate: false); return }
                    NSApp.reply(toApplicationShouldTerminate: true)
                } catch { updates.installationPostponed(); NSApp.reply(toApplicationShouldTerminate: false) }
            }
            return .terminateLater
        }
        return .terminateNow
    }
}

@MainActor private final class AppMenuActions: NSObject {
    static let shared = AppMenuActions()
    @objc func settings() { Runtime.shared.showSettings() }
    @objc func updates() { Runtime.shared.showSettings(section: .updates) }
}

