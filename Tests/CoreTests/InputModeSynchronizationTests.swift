import Testing
@testable import Session

@Suite("IMKモード同期の所有権と通知") @MainActor struct InputModeSynchronizationTests {
    @Test func activationOwnershipKeepsReplacementBlockedUntilTheCurrentClientDeactivates() {
        let sync = InputModeSynchronization()
        var active: [Bool] = []
        sync.onActiveClientChange = { [weak sync] in if let sync { active.append(sync.hasActiveClient) } }
        #expect(!sync.hasActiveClient)
        _ = sync.activate(owner: "old", client: "first", reported: .hiragana)
        _ = sync.activate(owner: "new", client: "second", reported: .alphabetic)
        sync.deactivate(owner: "old"); sync.forget(owner: "old")
        #expect(sync.hasActiveClient && active == [true])
        sync.deactivate(owner: "new")
        #expect(!sync.hasActiveClient && active == [true, false])
    }
    @Test func updateRestorationPersistsTheBaseRatherThanTheTemporaryDisplay() {
        let sync = InputModeSynchronization()
        var persisted: [InputBehaviorMode] = []
        sync.onBaseChange = { persisted.append($0) }
        _ = sync.activate(owner: "one", client: "field", reported: .hiragana)
        _ = sync.update(owner: "one", base: .hiragana, temporary: true)
        _ = sync.receive(.alphabetic, owner: "one", client: "field")
        sync.report(.alphabetic, owner: "one")
        #expect(persisted == [.hiragana])
        _ = sync.receive(.alphabetic, owner: "one", client: "field")
        #expect(persisted == [.hiragana, .direct])
    }
    @Test func requestsAreNotObservationsAndFailedRequestsCanBeRetried() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "one", client: "field", reported: .hiragana)
        let request = sync.update(owner: "one", base: .hiragana, temporary: true)!
        #expect(sync.reported == .hiragana && sync.requested == request && sync.desired == .alphabetic)
        sync.requestNotObserved(request)
        #expect(sync.update(owner: "one", base: .hiragana, temporary: true) != nil)
    }
    @Test func acknowledgementDoesNotChangePersistentBehavior() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "one", client: "field", reported: .hiragana)
        _ = sync.update(owner: "one", base: .hiragana, temporary: true)
        #expect(sync.receive(.alphabetic, owner: "one", client: "field") == .acknowledgement)
        #expect(sync.base == .hiragana && sync.reported == .hiragana)
        sync.report(.alphabetic, owner: "one")
        #expect(sync.requested == nil && sync.reported == .alphabetic && sync.base == .hiragana)
    }
    @Test func externalRomanDuringTemporaryEnglishChangesBaseEvenWithTheSameIcon() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "one", client: "field", reported: .hiragana)
        _ = sync.update(owner: "one", base: .hiragana, temporary: true)
        _ = sync.receive(.alphabetic, owner: "one", client: "field")
        sync.report(.alphabetic, owner: "one")
        #expect(sync.receive(.alphabetic, owner: "one", client: "field") == .external(.direct))
        #expect(sync.base == .direct)
    }
    @Test func oldAcknowledgementCannotUndoTheNewDesiredMode() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "one", client: "field", reported: .hiragana)
        _ = sync.update(owner: "one", base: .hiragana, temporary: true)
        sync.report(.alphabetic, owner: "one")
        _ = sync.update(owner: "one", base: .hiragana, temporary: false)
        #expect(sync.receive(.alphabetic, owner: "one", client: "field") == .acknowledgement)
        #expect(sync.base == .hiragana && sync.desired == .hiragana)
    }
    @Test func aLateOlderAcknowledgementCannotReplaceANewerConfirmedModeReport() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "one", client: "field", reported: .hiragana)
        _ = sync.update(owner: "one", base: .hiragana, temporary: true)
        sync.report(.alphabetic, owner: "one")
        _ = sync.update(owner: "one", base: .hiragana, temporary: false)
        #expect(sync.receive(.hiragana, owner: "one", client: "field") == .acknowledgement)
        sync.report(.hiragana, owner: "one")
        #expect(sync.receive(.alphabetic, owner: "one", client: "field") == .ignored)
        #expect(sync.reported == .hiragana && sync.base == .hiragana)
        #expect(sync.update(owner: "one", base: .hiragana, temporary: false) == nil)
    }
    @Test func anotherClientAndThePreviousActivationCannotTakeOwnership() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "old", client: "old-field", reported: .hiragana)
        let stale = sync.update(owner: "old", base: .hiragana, temporary: true)!
        sync.deactivate(owner: "old")
        _ = sync.activate(owner: "new", client: "new-field", reported: .alphabetic)
        sync.deactivate(owner: "old")
        sync.requestNotObserved(stale)
        #expect(sync.isActive(owner: "new"))
        #expect(sync.receive(.alphabetic, owner: "old", client: "old-field") == .ignored)
        #expect(sync.receive(.alphabetic, owner: "new", client: "other-field") == .ignored)
    }
    @Test func temporaryDisplayDoesNotMakeTheNextFieldPersistentlyRoman() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "old", client: "old-field", reported: .hiragana)
        _ = sync.update(owner: "old", base: .hiragana, temporary: true)
        _ = sync.receive(.alphabetic, owner: "old", client: "old-field")
        sync.report(.alphabetic, owner: "old")
        sync.deactivate(owner: "old")
        #expect(sync.activate(owner: "new", client: "new-field", reported: .alphabetic) == .hiragana)
        #expect(sync.receive(.alphabetic, owner: "new", client: "new-field") == .acknowledgement)
    }
    @Test func activationWithoutAnyModeReportDoesNotConsumeTemporaryCarry() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "old", client: "old-field", reported: .hiragana)
        _ = sync.update(owner: "old", base: .hiragana, temporary: true)
        sync.deactivate(owner: "old")
        _ = sync.activate(owner: "transient", client: "transient-field", reported: nil)
        sync.deactivate(owner: "transient")
        #expect(sync.activate(owner: "new", client: "new-field", reported: .alphabetic) == .hiragana)
    }
    @Test func returningThroughAnotherHiraganaFieldDoesNotMakeTheOldTemporaryDisplayPersistent() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "old", client: "old-field", reported: .hiragana)
        _ = sync.update(owner: "old", base: .hiragana, temporary: true)
        _ = sync.receive(.alphabetic, owner: "old", client: "old-field")
        sync.report(.alphabetic, owner: "old")
        sync.deactivate(owner: "old")
        _ = sync.activate(owner: "other", client: "other-field", reported: .hiragana)
        sync.report(.hiragana, owner: "other")
        sync.deactivate(owner: "other")
        #expect(sync.activate(owner: "old", client: "old-field", reported: .alphabetic) == .hiragana)
    }
    @Test func systemCommitBeforeDeactivationRetainsTheContextsPersistentIntent() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "one", client: "field", reported: .hiragana)
        _ = sync.update(owner: "one", base: .hiragana, temporary: true)
        _ = sync.receive(.alphabetic, owner: "one", client: "field")
        sync.report(.alphabetic, owner: "one")
        sync.rememberTemporaryContext(owner: "one")
        _ = sync.update(owner: "one", base: .hiragana, temporary: false)
        _ = sync.receive(.hiragana, owner: "one", client: "field")
        sync.report(.hiragana, owner: "one")
        sync.deactivate(owner: "one")
        #expect(sync.activate(owner: "one", client: "field", reported: .alphabetic) == .hiragana)
    }
    @Test func releasedOldContextsDoNotChangeOwnershipOrLeaveStaleIntent() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "old", client: "field", reported: .hiragana)
        _ = sync.update(owner: "old", base: .hiragana, temporary: true)
        sync.deactivate(owner: "old")
        _ = sync.activate(owner: "new", client: "other", reported: .hiragana)
        sync.report(.hiragana, owner: "new")
        sync.forget(owner: "old")
        #expect(sync.isActive(owner: "new"))
        sync.deactivate(owner: "new")
        #expect(sync.activate(owner: "old", client: "field", reported: .alphabetic) == .direct)
    }
    @Test(arguments: [true, false])
    func modeSelectionReenteringActivationPreservesItsReplyAndInitialTemporaryReset(reportFirst: Bool) {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "one", client: "field", reported: .hiragana)
        _ = sync.update(owner: "one", base: .hiragana, temporary: true)
        _ = sync.receive(.alphabetic, owner: "one", client: "field")
        sync.report(.alphabetic, owner: "one")
        sync.deactivate(owner: "one")
        _ = sync.activate(owner: "other", client: "other-field", reported: .hiragana)
        sync.report(.hiragana, owner: "other"); sync.deactivate(owner: "other")
        _ = sync.activate(owner: "one", client: "field", reported: .alphabetic)
        _ = sync.update(owner: "one", base: .hiragana, temporary: false)
        sync.deactivate(owner: "one")
        _ = sync.activate(owner: "one", client: "field", reported: reportFirst ? .hiragana : .alphabetic)
        #expect(sync.receive(.hiragana, owner: "one", client: "field") == .acknowledgement)
        if reportFirst { sync.report(.hiragana, owner: "one") }
        #expect(sync.receive(.alphabetic, owner: "one", client: "field") == .ignored)
        if !reportFirst { sync.report(.hiragana, owner: "one") }
        #expect(sync.base == .hiragana && sync.desired == .hiragana)
        #expect(sync.update(owner: "one", base: .hiragana, temporary: true) != nil)
    }
    @Test func initialTemporaryRomanNotificationIsConsumedOnlyOnce() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "old", client: "old-field", reported: .hiragana)
        _ = sync.update(owner: "old", base: .hiragana, temporary: true)
        sync.deactivate(owner: "old")
        _ = sync.activate(owner: "new", client: "new-field", reported: .alphabetic)
        #expect(sync.receive(.alphabetic, owner: "new", client: "new-field") == .acknowledgement)
        #expect(sync.receive(.alphabetic, owner: "new", client: "new-field") == .external(.direct))
    }
    @Test func repeatedlyReactivatedControllersDoNotExhaustTheReplyBudget() {
        let sync = InputModeSynchronization()
        for _ in 0..<20 {
            _ = sync.activate(owner: "one", client: "field", reported: .hiragana)
            #expect(sync.update(owner: "one", base: .hiragana, temporary: true) != nil)
            sync.deactivate(owner: "one")
        }
    }
    @Test func repeatedFailuresDoNotCreateAnInfiniteRequestLoop() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "one", client: "field", reported: .hiragana)
        for _ in 0..<2 {
            let request = sync.update(owner: "one", base: .hiragana, temporary: true)!
            sync.requestNotObserved(request)
        }
        #expect(sync.update(owner: "one", base: .hiragana, temporary: true) == nil)
        #expect(sync.reported == .hiragana && sync.base == .hiragana)
    }
    @Test func unacknowledgedRequestsFromOldControllersDoNotDisableFutureFields() {
        let sync = InputModeSynchronization()
        for index in 0..<20 {
            let owner = "field-\(index)"
            _ = sync.activate(owner: owner, client: owner, reported: .hiragana)
            let request = sync.update(owner: owner, base: .hiragana, temporary: true)
            #expect(request != nil)
            sync.deactivate(owner: owner)
        }
    }
    @Test func anExternalObservationDoesNotFightTheUsersSourceSelection() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "one", client: "field", reported: .hiragana)
        sync.report(.alphabetic, owner: "one")
        #expect(sync.update(owner: "one", base: .hiragana, temporary: false) == nil)
        #expect(sync.receive(.alphabetic, owner: "one", client: "field") == .external(.direct))
    }
    @Test func activatingTheNewFieldBeforeDeactivatingTheOldOneKeepsTheBaseMode() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "old", client: "old-field", reported: .hiragana)
        _ = sync.update(owner: "old", base: .hiragana, temporary: true)
        _ = sync.receive(.alphabetic, owner: "old", client: "old-field")
        sync.report(.alphabetic, owner: "old")
        #expect(sync.activate(owner: "new", client: "new-field", reported: .alphabetic) == .hiragana)
        sync.deactivate(owner: "old")
        #expect(sync.isActive(owner: "new") && sync.base == .hiragana)
    }
    @Test(arguments: [true, false])
    func acknowledgementAndObservationCanArriveInEitherOrder(acknowledgementFirst: Bool) {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "one", client: "field", reported: .hiragana)
        for temporary in [true, false] {
            let mode: InputModeIndicator = temporary ? .alphabetic : .hiragana
            let request = sync.update(owner: "one", base: .hiragana, temporary: temporary)!
            if !acknowledgementFirst { sync.report(mode, owner: "one") }
            #expect(sync.receive(mode, owner: "one", client: "field") == .acknowledgement)
            if acknowledgementFirst { sync.report(mode, owner: "one") }
            // A late retry callback must not restart a completed transition.
            sync.requestNotObserved(request)
            #expect(sync.requested == nil && sync.reported == mode && sync.desired == mode)
            #expect(sync.base == .hiragana && !sync.needsReconciliation)
        }
    }
    @Test func immediateCommitBeforeRomanBecomesObservableConvergesBackToHiragana() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "one", client: "field", reported: .hiragana)
        let old = sync.update(owner: "one", base: .hiragana, temporary: true)!
        let current = sync.update(owner: "one", base: .hiragana, temporary: false)
        #expect(sync.desired == .hiragana && sync.base == .hiragana)
        sync.report(.alphabetic, owner: "one")
        #expect(sync.update(owner: "one", base: .hiragana, temporary: false) == nil)
        #expect(current?.mode == .hiragana)
        sync.requestNotObserved(old)
        #expect(sync.requested == current)
        #expect(sync.receive(.alphabetic, owner: "one", client: "field") == .acknowledgement)
        #expect(sync.desired == .hiragana && sync.base == .hiragana)
        sync.report(.hiragana, owner: "one")
        #expect(sync.receive(.hiragana, owner: "one", client: "field") == .acknowledgement)
        #expect(sync.requested == nil && !sync.needsReconciliation)
    }
    @Test(arguments: [true, false])
    func localTransitionsAreSentEvenWhenAStaleReportAlreadyMatchesTheNextMode(entering: Bool) {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "one", client: "field", reported: .hiragana)
        if !entering {
            _ = sync.update(owner: "one", base: .hiragana, temporary: true)
            _ = sync.receive(.alphabetic, owner: "one", client: "field")
            sync.report(.alphabetic, owner: "one")
        }
        let next: InputModeIndicator = entering ? .alphabetic : .hiragana
        sync.report(next, owner: "one")
        let request = sync.update(owner: "one", base: .hiragana, temporary: entering)
        #expect(request?.mode == next)
        #expect(sync.base == .hiragana)
    }
    @Test func anExternalChoiceCancelsThePreviousRetry() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "one", client: "field", reported: .hiragana)
        let stale = sync.update(owner: "one", base: .hiragana, temporary: true)!
        #expect(sync.receive(.hiragana, owner: "one", client: "field") == .external(.hiragana))
        sync.requestNotObserved(stale)
        #expect(sync.update(owner: "one", base: .hiragana, temporary: false) == nil)
        #expect(sync.requested == nil && !sync.needsReconciliation)
    }
    @Test func observationsAndRequestsFromInactiveOwnersCannotChangeTheActiveField() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "one", client: "field", reported: .hiragana)
        let request = sync.update(owner: "one", base: .hiragana, temporary: true)!
        for reported: InputModeIndicator? in [nil, .hiragana, .alphabetic] {
            sync.report(reported, owner: "old")
            #expect(sync.update(owner: "old", base: .direct, temporary: false) == nil)
            #expect(sync.requested == request && sync.reported == .hiragana && sync.base == .hiragana)
        }
    }
    @Test func reusingTheSameControllerRejectsTimeoutsFromItsPreviousActivation() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "one", client: "field", reported: .hiragana)
        let stale = sync.update(owner: "one", base: .hiragana, temporary: true)!
        sync.deactivate(owner: "one")
        _ = sync.activate(owner: "one", client: "field", reported: .hiragana)
        let current = sync.update(owner: "one", base: .hiragana, temporary: true)!
        #expect(current.epoch != stale.epoch)
        sync.requestNotObserved(stale)
        #expect(sync.requested == current)
    }
    @Test func absentModeObservationDoesNotSelectAPersistentEnglishMode() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "old", client: "old-field", reported: .hiragana)
        _ = sync.update(owner: "old", base: .hiragana, temporary: true)
        sync.report(.alphabetic, owner: "old")
        sync.deactivate(owner: "old")
        #expect(sync.activate(owner: "new", client: "new-field", reported: nil) == .hiragana)
        #expect(sync.reported == nil && sync.desired == .hiragana)
        sync.report(.hiragana, owner: "new")
        #expect(sync.update(owner: "new", base: .hiragana, temporary: false) == nil)
    }
    @Test func persistentEnglishSurvivesFieldChangesWithoutBecomingTemporary() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "old", client: "old-field", reported: .alphabetic)
        sync.deactivate(owner: "old")
        #expect(sync.activate(owner: "new", client: "new-field", reported: .alphabetic) == .direct)
        #expect(sync.update(owner: "new", base: .direct, temporary: false) == nil)
        #expect(sync.receive(.hiragana, owner: "new", client: "new-field") == .external(.hiragana))
    }
}
