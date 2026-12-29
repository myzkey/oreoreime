import Foundation
#if canImport(Combine)
import Combine
#endif
import Application

@MainActor public final class UpdateModel: ObservableObject {
    @Published public private(set) var event: UpdateEvent = .unavailable
    @Published public private(set) var automatic = true
    @Published public private(set) var waitingForInput = false
    @Published public private(set) var inputBusy = false
    @Published public private(set) var applyFailed = false
    private let driver: (any UpdateDriving)?
    private let preferences: UserDefaults?
    private let isInputBusy: @MainActor () -> Bool
    private let prepareInstallation: @MainActor () async throws -> Void
    private var installTask: Task<Void, Never>?
    private var generation: UInt64 = 0
    private let quietPeriod: Duration
    private var preparedVersion = ""
    public init(driver: (any UpdateDriving)? = nil, preferences: UserDefaults? = nil,
                isInputBusy: @escaping @MainActor () -> Bool = { false }, quietPeriod: Duration = .milliseconds(750), prepareInstallation: (@MainActor () async throws -> Void)? = nil) {
        self.driver = driver; self.preferences = preferences
        self.isInputBusy = isInputBusy; self.prepareInstallation = prepareInstallation ?? {}
        self.quietPeriod = quietPeriod
        automatic = preferences?.object(forKey: "OreoreIMEAutomaticUpdates") as? Bool ?? true
        driver?.onEvent = { [weak self] event in
            guard let self else { return }
            generation &+= 1; installTask?.cancel(); installTask = nil
            self.event = event
            applyFailed = false
            if case .ready(let version) = event { preparedVersion = version }
            if !isReady { waitingForInput = false }
            activityChanged()
        }
    }
    public var available: Bool { driver?.isAvailable == true }
    public var isReady: Bool { if case .ready = event { return true }; return false }
    public var isInstalling: Bool { event == .installing }
    public var hasDownloadedUpdate: Bool {
        switch event { case .preparing, .ready, .installing: true; default: false }
    }
    public var canCheck: Bool {
        available && !isReady && ![.checking, .installing].contains(event) && !isDownloading
    }
    public var isDownloading: Bool {
        switch event { case .downloading, .preparing: true; default: false }
    }
    public var status: String {
        if applyFailed { return "更新を開始できませんでした。入力を確定し、別の入力ソースに切り替えてから再試行してください。" }
        if waitingForInput { return "入力を確定し、別の入力ソースに切り替えるのを待っています。あとで更新することもできます。" }
        switch event {
        case .unavailable: return "現在、自動更新は利用できません。"
        case .idle: return "更新を自動確認して、ダウンロードできます。"
        case .checking: return "更新を確認しています…"
        case .downloading(let version): return "バージョン\(version)をダウンロードしています…"
        case .preparing: return "更新ファイルを確認しています…"
        case .ready(let version): return "バージョン\(version)の準備ができました。"
        case .upToDate: return "最新のバージョンです。"
        case .failed: return "更新を確認できませんでした。時間をおいて再試行してください。"
        case .installing: return "更新して再起動しています…"
        }
    }
    public func start() { driver?.start(automatic: automatic) }
    public func check() { guard canCheck else { return }; driver?.check() }
    public func setAutomatic(_ enabled: Bool) {
        guard available else { return }
        automatic = enabled; preferences?.set(enabled, forKey: "OreoreIMEAutomaticUpdates")
        driver?.setAutomatic(enabled)
    }
    public func apply() {
        guard isReady, installTask == nil else { return }
        applyFailed = false
        waitingForInput = true; activityChanged()
    }
    public func postpone() {
        generation &+= 1; waitingForInput = false; installTask?.cancel(); installTask = nil
    }
    public func activityChanged() {
        guard available else { return }
        let busy = isInputBusy()
        if busy != inputBusy { inputBusy = busy }
        guard waitingForInput, isReady, !inputBusy, installTask == nil else { return }
        let token = generation
        installTask = Task { [weak self] in
            guard let self else { return }
            // A short quiet period avoids relaunching between syllables/events.
            try? await Task.sleep(for: quietPeriod)
            guard !Task.isCancelled, token == generation, isReady, waitingForInput else { return }
            guard !isInputBusy() else { installTask = nil; inputBusy = true; return }
            do { try await prepareInstallation() }
            catch { installTask = nil; waitingForInput = false; applyFailed = true; return }
            guard !Task.isCancelled, token == generation, isReady, waitingForInput else { return }
            guard !isInputBusy() else { installTask = nil; inputBusy = true; return }
            waitingForInput = false; event = .installing
            driver?.install()
        }
    }
    /// Manual installation also uses normal host termination. Protect live
    /// text clients and pending writes even without a downloaded Sparkle update.
    public var canTerminate: Bool {
        !isInputBusy()
    }
    public func installationPostponed() {
        if isInstalling { event = .ready(preparedVersion) }
        installTask = nil; waitingForInput = false; inputBusy = isInputBusy()
    }
    func waitForInstallationAttempt() async { await installTask?.value }
}
