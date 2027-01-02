import Foundation
import Testing
import Domain
@testable import Session

/// The controller's part of the mode synchronisation, with a host that records
/// what would go to IMK.
@MainActor private final class Desk {
    let fixture: SessionFixture, sync = InputModeSynchronization()
    var secure = false, starting: InputBehaviorMode?, asked: [InputModeIndicator] = [], warmed = 0
    private(set) var modes: ModeCoordinator!
    var session: InputSession { fixture.session }
    init(owner: String = "controller", retry: Duration = .seconds(60)) throws {
        fixture = try SessionFixture()
        modes = ModeCoordinator(session: fixture.session, synchronization: sync, owner: owner, host: ModeCoordinator.Host(
            isSecureInput: { [unowned self] in secure }, hasClient: { true }, selectMode: { [unowned self] in asked.append($0) },
            startingMode: { [unowned self] _, _ in starting }, prepareEngine: { [unowned self] in warmed += 1 }, retryDelay: retry))
        fixture.session.onActivityChanged = { [weak self] in self?.modes.sessionChanged() }
    }
    /// What IMK does when a field becomes the client.
    func activate(_ client: String = "app") async {
        modes.willActivate(client: client); modes.didActivate(fixture.client, application: client); await settle()
    }
    func system(_ mode: InputModeIndicator, client: String = "app") async { modes.systemSetMode(mode, client: client, sessionClient: fixture.client); await settle() }
    func settle() async { for _ in 0..<5 { await Task.yield() } }
}

@Suite("入力モード同期の制御") @MainActor struct ModeCoordinatorTests {
    @Test func aModeTheSystemReportsIsFollowedWithoutBeingAskedBack() async throws {
        let d = try Desk(); await d.activate()
        await d.system(.alphabetic)
        #expect(d.session.inputBehaviorMode == .direct && d.modes.reportedMode == .alphabetic && d.sync.base == .direct)
        #expect(d.asked.isEmpty)
        await d.system(.hiragana)
        #expect(d.session.inputBehaviorMode == .hiragana && d.asked.isEmpty)
    }

    @Test func aModeChosenInTheSessionIsAskedOfTheClientAndAcknowledged() async throws {
        let d = try Desk(); await d.activate(); await d.system(.hiragana)
        d.session.selectInputMode(.direct); await d.settle()
        #expect(d.asked == [.alphabetic] && d.modes.requested?.mode == .alphabetic)
        await d.system(.alphabetic)
        #expect(d.modes.reportedMode == .alphabetic && d.session.inputBehaviorMode == .direct && d.asked == [.alphabetic])
    }

    @Test func nothingIsAskedBeforeTheClientHasReportedAMode() async throws {
        let d = try Desk(); await d.activate()
        d.session.selectInputMode(.direct); await d.settle()
        #expect(d.asked.isEmpty)
    }

    @Test func anUnansweredRequestIsAskedOnceMore() async throws {
        let d = try Desk(retry: .milliseconds(5)); await d.activate(); await d.system(.hiragana)
        d.session.selectInputMode(.direct); await d.settle()
        try await Task.sleep(for: .milliseconds(80)); await d.settle()
        #expect(d.asked == [.alphabetic, .alphabetic])
        try await Task.sleep(for: .milliseconds(80)); await d.settle()
        #expect(d.asked.count == 2)
    }

    @Test func aReportBeforeActivationIsAppliedWhenTheSessionStarts() async throws {
        let d = try Desk(); await d.activate(); await d.system(.hiragana)
        d.modes.deactivate()
        #expect(!d.session.isActive)
        await d.system(.alphabetic)
        #expect(d.modes.reportedMode == .alphabetic)
        await d.activate()
        #expect(d.session.inputBehaviorMode == .direct && d.asked.isEmpty)
    }

    @Test func aReportFromAnotherClientIsIgnored() async throws {
        let d = try Desk(); await d.activate(); await d.system(.hiragana)
        await d.system(.alphabetic, client: "other")
        #expect(d.session.inputBehaviorMode == .hiragana && d.modes.reportedMode == .hiragana)
    }

    @Test func aPasswordFieldBecomesDirectAndKeepsTheBaseForTheNextField() async throws {
        let d = try Desk(); await d.activate(); await d.system(.hiragana)
        d.modes.protectIfSecure(d.fixture.client)
        #expect(d.session.inputBehaviorMode == .hiragana, "not secure yet")
        d.secure = true
        d.modes.protectIfSecure(d.fixture.client); await d.settle()
        #expect(d.session.inputBehaviorMode == .direct && d.asked == [.alphabetic] && d.sync.isProtected && d.sync.base == .hiragana)
        // Seen once for the field.
        d.modes.protectIfSecure(d.fixture.client); await d.settle()
        #expect(d.asked == [.alphabetic])
        await d.system(.alphabetic)
        d.modes.deactivate(); d.secure = false
        await d.activate("next"); await d.system(.hiragana, client: "next")
        #expect(d.session.inputBehaviorMode == .hiragana)
    }

    @Test func anApplicationStartsInItsOwnModeAfterTheCallback() async throws {
        let d = try Desk(); d.starting = .direct
        d.modes.willActivate(client: "app"); d.modes.didActivate(d.fixture.client, application: "app")
        #expect(d.session.inputBehaviorMode == .hiragana)
        await d.settle()
        #expect(d.session.inputBehaviorMode == .direct)
    }

    @Test func theEngineIsWarmedOnceEachTimeKanaInputBecomesCurrent() async throws {
        let d = try Desk(); await d.activate(); await d.system(.hiragana)
        #expect(d.warmed == 1)
        d.session.selectInputMode(.hiragana); await d.settle()
        #expect(d.warmed == 1)
        d.session.selectInputMode(.direct); await d.settle()
        d.session.selectInputMode(.hiragana); await d.settle()
        #expect(d.warmed == 2)
    }

    @Test func anotherInputSourceIsAnObservationOnly() async throws {
        let d = try Desk(); await d.activate(); await d.system(.hiragana)
        d.modes.inputSourceChanged(); await d.settle()
        #expect(d.asked.isEmpty && d.session.inputBehaviorMode == .hiragana)
        d.modes.deactivate()
        d.modes.inputSourceChanged(); await d.settle()
        #expect(d.asked.isEmpty)
    }

    @Test func committingInTemporaryEnglishKeepsItForTheField() async throws {
        let d = try Desk(); await d.activate(); await d.system(.hiragana)
        d.fixture.press(0, text: "A", modifiers: .shift)
        #expect(d.session.isTemporaryLatinInput)
        await d.settle()
        #expect(d.asked == [.alphabetic])
        await d.system(.alphabetic)
        d.modes.commitComposition(); await d.settle()
        #expect(d.session.inputBehaviorMode == .hiragana && d.sync.base == .hiragana)
        #expect(d.asked.last == .hiragana, "back to kana for what follows")
    }
}
