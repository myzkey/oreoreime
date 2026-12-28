import Foundation
import Sparkle
import Application

@MainActor public final class SparkleUpdateDriver: NSObject, UpdateDriving, SPUUpdaterDelegate, @preconcurrency SPUStandardUserDriverDelegate {
    public var onEvent: ((UpdateEvent) -> Void)?
    public let isAvailable: Bool
    private let bundle: Bundle
    private var controller: SPUStandardUpdaterController?
    private var installHandler: (() -> Void)?
    private var version = ""
    private var started = false
    public init(bundle: Bundle = .main) {
        self.bundle = bundle
        isAvailable = UpdateConfiguration(info: bundle.infoDictionary ?? [:]).isValid && UpdateConfiguration.isInstalled(bundle.bundleURL)
        super.init()
    }
    public func start(automatic: Bool) {
        guard isAvailable else { onEvent?(.unavailable); return }
        guard !started else { return }; started = true
        let updater = SPUStandardUpdaterController(startingUpdater: false, updaterDelegate: self, userDriverDelegate: self)
        controller = updater
        updater.updater.automaticallyChecksForUpdates = automatic
        updater.updater.automaticallyDownloadsUpdates = true
        updater.updater.sendsSystemProfile = false
        onEvent?(.idle)
        updater.startUpdater()
    }
    public func setAutomatic(_ enabled: Bool) { controller?.updater.automaticallyChecksForUpdates = enabled }
    public func check() {
        guard let updater = controller?.updater, updater.canCheckForUpdates, installHandler == nil else { return }
        onEvent?(.checking); updater.checkForUpdatesInBackground()
    }
    public func install() {
        guard let installHandler else { onEvent?(.failed); return }
        onEvent?(.installing); installHandler()
    }
    public func updater(_ updater: SPUUpdater, mayPerform updateCheck: SPUUpdateCheck) throws {
        guard isAvailable else { throw NSError(domain: "OreoreIME.Update", code: 1) }
    }
    public func updater(_ updater: SPUUpdater, shouldProceedWithUpdate item: SUAppcastItem, updateCheck: SPUUpdateCheck) throws {
        guard item.fileURL?.scheme == "https", !item.isInformationOnlyUpdate, item.installationType == "application" else {
            throw NSError(domain: "OreoreIME.Update", code: 2)
        }
    }
    public func updater(_ updater: SPUUpdater, didFindValidUpdate item: SUAppcastItem) {
        version = displayVersion(item); onEvent?(.downloading(version))
    }
    public func updater(_ updater: SPUUpdater, didDownloadUpdate item: SUAppcastItem) { onEvent?(.preparing(displayVersion(item))) }
    public func updater(_ updater: SPUUpdater, willInstallUpdateOnQuit item: SUAppcastItem, immediateInstallationBlock: @escaping () -> Void) -> Bool {
        version = displayVersion(item); installHandler = immediateInstallationBlock
        onEvent?(.ready(version)); return true
    }
    public func updaterDidNotFindUpdate(_ updater: SPUUpdater) { onEvent?(.upToDate) }
    public func updater(_ updater: SPUUpdater, didAbortWithError error: Error) {
        if (error as NSError).domain == SUSparkleErrorDomain, (error as NSError).code == SUError.noUpdateError.rawValue { onEvent?(.upToDate); return }
        installHandler = nil; onEvent?(.failed)
    }
    public func updaterShouldPromptForPermissionToCheck(forUpdates updater: SPUUpdater) -> Bool { false }
    public func allowedSystemProfileKeys(for updater: SPUUpdater) -> [String]? { [] }
    public func feedParameters(for updater: SPUUpdater, sendingSystemProfile: Bool) -> [[String: String]] { [] }
    public var supportsGentleScheduledUpdateReminders: Bool { true }
    public func standardUserDriverShouldHandleShowingScheduledUpdate(_ update: SUAppcastItem, andInImmediateFocus immediateFocus: Bool) -> Bool { false }
    public func standardUserDriverWillHandleShowingUpdate(_ handleShowingUpdate: Bool, forUpdate update: SUAppcastItem, state: SPUUserUpdateState) {
        if !handleShowingUpdate, installHandler != nil { onEvent?(.ready(version)) }
    }
    private func displayVersion(_ item: SUAppcastItem) -> String {
        item.displayVersionString == item.versionString ? item.versionString : "\(item.displayVersionString)（\(item.versionString)）"
    }
}

public enum UpdateFrameworkCheck {
    public static func isBundled(in app: Bundle) -> Bool {
        let expected = app.bundleURL.appendingPathComponent("Contents/Frameworks/Sparkle.framework").resolvingSymlinksInPath()
        return Bundle(for: SPUUpdater.self).bundleURL.resolvingSymlinksInPath() == expected
    }
}
