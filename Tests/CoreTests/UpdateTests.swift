import Foundation
import Testing
import Application
import Updating
import Session
@testable import SettingsFeature

private func updateInfo(feed: String = "https://example.org/appcast.xml") -> [String: Any] {
    ["OreoreIMEUpdatesEnabled":true, "SUFeedURL":feed, "SUPublicEDKey":Data(repeating: 1, count: 32).base64EncodedString(),
     "SUVerifyUpdateBeforeExtraction":true, "SURequireSignedFeed":true, "SURequireFeedBundleIdentifier":true, "SUAutomaticallyUpdate":true]
}

@MainActor private final class FakeUpdateDriver: UpdateDriving {
    var onEvent: ((UpdateEvent) -> Void)?
    var isAvailable = true
    var starts: [Bool] = []
    var automaticChanges: [Bool] = []
    var checks = 0
    var installs = 0
    func start(automatic: Bool) { starts.append(automatic); onEvent?(.idle) }
    func check() { checks += 1; onEvent?(.checking) }
    func setAutomatic(_ enabled: Bool) { automaticChanges.append(enabled) }
    func install() { installs += 1; onEvent?(.installing) }
}
@MainActor private final class BusyFlag {
    var value: Bool
    init(_ value: Bool) { self.value = value }
}
@MainActor private final class UpdateBarrier {
    var entered = false
    var continuation: CheckedContinuation<Void, Never>?
    func prepare() async { entered = true; await withCheckedContinuation { continuation = $0 } }
    func resume() { continuation?.resume(); continuation = nil }
}

@Suite("自動ダウンロードと入力を保護する更新", .timeLimit(.minutes(1))) @MainActor struct UpdateTests {
    @Test func backupContainsOnlyTheApplicationAndConcurrentRequestsShareIt() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("ime-update-backup-\(UUID())")
        defer { try? FileManager.default.removeItem(at: dir) }
        let app = dir.appendingPathComponent("Fixture.app"), backup = dir.appendingPathComponent("backups")
        try FileManager.default.createDirectory(at: app.appendingPathComponent("Contents"), withIntermediateDirectories: true)
        try Data("fixture".utf8).write(to: app.appendingPathComponent("Contents/Info.plist"))
        try Data("not in the application".utf8).write(to: dir.appendingPathComponent("personal.sqlite3"))
        async let first = UpdateBackup.shared.create(app: app, directory: backup)
        async let second = UpdateBackup.shared.create(app: app, directory: backup)
        let (one, two) = try await (first, second)
        #expect(one == two)
        let attrs = try FileManager.default.attributesOfItem(atPath: one.path)
        #expect(attrs[.posixPermissions] as? Int == 0o600)
        let process = Process(), output = Pipe()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/unzip"); process.arguments = ["-Z1", one.path]
        process.standardOutput = output; process.standardError = FileHandle.nullDevice
        try process.run(); let listing = String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        process.waitUntilExit()
        #expect(process.terminationStatus == 0 && listing.contains("Fixture.app/Contents/Info.plist") && !listing.contains("personal.sqlite3"))
    }
    @Test func unavailableAndDevelopmentBundlesNeverStartSparkle() {
        let unavailable = UpdateModel()
        #expect(!unavailable.available && !unavailable.canCheck && !unavailable.isReady)
        unavailable.start(); unavailable.check(); unavailable.apply()
        let driver = SparkleUpdateDriver()
        var received: UpdateEvent?
        driver.onEvent = { received = $0 }; driver.start(automatic: true)
        #expect(!driver.isAvailable && received == .unavailable)
    }
    @Test func automaticPreferenceIsPersistedAndCheckingDoesNotInstall() {
        let suite = "oreoreime-updates-test-\(UUID())"
        let preferences = UserDefaults(suiteName: suite)!
        defer { preferences.removePersistentDomain(forName: suite) }
        let driver = FakeUpdateDriver(), model = UpdateModel(driver: driver, preferences: preferences)
        model.start(); #expect(driver.starts == [true] && model.event == .idle)
        model.setAutomatic(false); #expect(driver.automaticChanges == [false])
        #expect(UpdateModel(preferences: preferences).automatic == false)
        model.check(); model.check()
        #expect(driver.checks == 1 && driver.installs == 0)
        driver.onEvent?(.upToDate); #expect(model.canCheck && model.event == .upToDate)
    }
    @Test func backgroundDownloadWaitsForAnExplicitApply() async {
        let driver = FakeUpdateDriver(), model = UpdateModel(driver: driver, quietPeriod: .zero)
        driver.onEvent?(.downloading("2.0")); #expect(model.isDownloading && !model.canCheck)
        driver.onEvent?(.preparing("2.0")); #expect(!model.isReady)
        driver.onEvent?(.ready("2.0")); await Task.yield()
        #expect(model.isReady && !model.canCheck && driver.installs == 0)
        model.apply(); await model.waitForInstallationAttempt()
        model.apply(); #expect(driver.installs == 1 && model.isInstalling)
    }
    @Test(arguments: [InputBehaviorMode.hiragana, .direct])
    func activeClientDefersEvenWithoutUncommittedTextAndResumesAfterDeactivation(_ base: InputBehaviorMode) async {
        let sync = InputModeSynchronization()
        let driver = FakeUpdateDriver()
        let model = UpdateModel(driver: driver, isInputBusy: { sync.hasActiveClient }, quietPeriod: .zero)
        sync.onActiveClientChange = { model.activityChanged() }
        defer { sync.onActiveClientChange = nil }
        _ = sync.activate(owner: "one", client: "field", reported: base == .direct ? .alphabetic : .hiragana)
        #expect(!model.canTerminate)
        driver.onEvent?(.ready("2")); model.apply()
        await Task.yield()
        #expect(model.waitingForInput && driver.installs == 0 && !model.canTerminate)
        sync.deactivate(owner: "one")
        await model.waitForInstallationAttempt()
        #expect(driver.installs == 1 && model.canTerminate)
    }
    @Test func manualReplacementAlsoRefusesTerminationWithoutADownloadedUpdate() {
        let busy = BusyFlag(true)
        let driver = FakeUpdateDriver(), model = UpdateModel(driver: driver, isInputBusy: { busy.value })
        #expect(!model.hasDownloadedUpdate && !model.canTerminate)
        driver.onEvent?(.idle)
        #expect(!model.canTerminate)
        busy.value = false
        #expect(model.canTerminate)
    }
    @Test func busyInputDefersApplyAndBlocksTermination() async {
        let busy = BusyFlag(true)
        let driver = FakeUpdateDriver(), model = UpdateModel(driver: driver, isInputBusy: { busy.value }, quietPeriod: .zero)
        driver.onEvent?(.preparing("2")); #expect(!model.canTerminate)
        driver.onEvent?(.ready("2")); model.apply()
        #expect(model.waitingForInput && model.inputBusy && !model.canTerminate && driver.installs == 0)
        busy.value = false; model.activityChanged(); await model.waitForInstallationAttempt()
        #expect(driver.installs == 1 && model.canTerminate)
        busy.value = true; #expect(!model.canTerminate)
    }
    @Test func postponingCancelsAQueuedApplyButKeepsTheDownload() async {
        let driver = FakeUpdateDriver(), model = UpdateModel(driver: driver, quietPeriod: .milliseconds(30))
        driver.onEvent?(.ready("2")); model.apply(); model.postpone()
        try? await Task.sleep(for: .milliseconds(40))
        #expect(driver.installs == 0 && model.isReady && !model.waitingForInput)
        model.apply(); await model.waitForInstallationAttempt(); #expect(driver.installs == 1)
    }
    @Test func inputStartingDuringPreparationPreventsRelaunch() async {
        let busy = BusyFlag(false)
        let barrier = UpdateBarrier(), driver = FakeUpdateDriver()
        let model = UpdateModel(driver: driver, isInputBusy: { busy.value }, quietPeriod: .zero, prepareInstallation: { await barrier.prepare() })
        driver.onEvent?(.ready("2")); model.apply()
        while !barrier.entered { await Task.yield() }
        busy.value = true; barrier.resume(); await model.waitForInstallationAttempt()
        #expect(driver.installs == 0 && model.waitingForInput && !model.canTerminate)
        model.postpone()
    }
    @Test func preparationFailureRetainsDownloadAndTerminationProtection() async {
        let busy = BusyFlag(false)
        let driver = FakeUpdateDriver(), model = UpdateModel(driver: driver, isInputBusy: { busy.value }, quietPeriod: .zero,
            prepareInstallation: { throw PolicyWriteError.staleRevision })
        driver.onEvent?(.ready("2")); model.apply(); await model.waitForInstallationAttempt()
        busy.value = true
        #expect(model.applyFailed && model.isReady && !model.canTerminate && driver.installs == 0)
    }
    @Test func backendErrorInvalidatesAnOldApply() async {
        let driver = FakeUpdateDriver(), model = UpdateModel(driver: driver, quietPeriod: .milliseconds(30))
        driver.onEvent?(.ready("2")); model.apply(); driver.onEvent?(.failed)
        try? await Task.sleep(for: .milliseconds(40))
        #expect(driver.installs == 0 && !model.waitingForInput && model.canCheck)
    }
    @Test(arguments: ["http://example.org/appcast.xml", "file:///tmp/appcast.xml", "https://user:password@example.org/appcast.xml", "https://example.org/feed#fragment", ""]) func unsafeFeedsAreUnavailable(feed: String) {
        #expect(!UpdateConfiguration(info: updateInfo(feed: feed)).isValid)
    }
    @Test func configurationRequiresARealPublicKeyAndCanonicalInstallLocation() {
        var info = updateInfo()
        #expect(UpdateConfiguration(info: info).isValid)
        info["SURequireSignedFeed"] = false; #expect(!UpdateConfiguration(info: info).isValid)
        info = updateInfo()
        info["SUPublicEDKey"] = "invalid"; #expect(!UpdateConfiguration(info: info).isValid)
        info["OreoreIMEUpdatesEnabled"] = false; #expect(!UpdateConfiguration(info: info).isValid)
        let home = URL(fileURLWithPath: "/tmp/ime-update-test-home")
        #expect(UpdateConfiguration.isInstalled(home.appendingPathComponent("Library/Input Methods/OreoreIME.app"), home: home))
        #expect(!UpdateConfiguration.isInstalled(home.appendingPathComponent("Downloads/OreoreIME.app"), home: home))
    }
}
