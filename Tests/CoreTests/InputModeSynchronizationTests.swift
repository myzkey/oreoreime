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
    /// Temporary Roman in one field, then the field is left. Replays the order
    /// that a real run recorded: the old field deactivates while still Roman.
    private func leaveTemporaryRoman(_ sync: InputModeSynchronization, owner: String) {
        _ = sync.activate(owner: owner, client: "probe", reported: .hiragana)
        _ = sync.update(owner: owner, base: .hiragana, temporary: true)
        _ = sync.receive(.alphabetic, owner: owner, client: "probe")
        sync.report(.alphabetic, owner: owner)
        sync.deactivate(owner: owner)
    }
    /// The controller's reaction to an acknowledgement: report, then reconcile.
    private func reconcile(_ sync: InputModeSynchronization, owner: String, reported: InputModeIndicator) -> InputModeSynchronization.Request? {
        sync.report(reported, owner: owner)
        return sync.update(owner: owner, base: .hiragana, temporary: false)
    }
    /// How the controller takes a reply: it keeps the mode as reported.
    private func acknowledge(_ sync: InputModeSynchronization, _ mode: InputModeIndicator, owner: String, client: String) -> InputModeSynchronization.Notification {
        let notification = sync.receive(mode, owner: owner, client: client)
        if notification != .ignored { sync.report(mode, owner: owner) }
        return notification
    }

    /// Nothing tells the system's restored source from a person's choice: both
    /// arrive as the same mode report. After the one inherited report has been
    /// taken back to Hiragana, every later Roman is the person's.
    @Test func aRomanChoiceInANewFieldBeforeTypingIsRespected() {
        let sync = InputModeSynchronization()
        leaveTemporaryRoman(sync, owner: "old")
        #expect(sync.activate(owner: "new", client: "probe", reported: nil) == .hiragana)
        // As the new field activates, the system reports the inherited Roman.
        #expect(sync.receive(.alphabetic, owner: "new", client: "probe") == .acknowledgement)
        #expect(reconcile(sync, owner: "new", reported: .alphabetic)?.mode == .hiragana)
        #expect(acknowledge(sync, .hiragana, owner: "new", client: "probe") == .acknowledgement)
        // The person switches to Roman before typing.
        #expect(acknowledge(sync, .alphabetic, owner: "new", client: "probe") == .external(.direct))
        #expect(sync.base == .direct)
        #expect(sync.update(owner: "new", base: .direct, temporary: false) == nil)
    }
    @Test func aPasswordFieldKeepsTheSystemsRomanAndTheOldFieldStillRecoversHiragana() {
        let sync = InputModeSynchronization()
        leaveTemporaryRoman(sync, owner: "field")
        // A password field: its Roman is taken as it is, so keys reach the field
        // unconverted, and no Hiragana request fights it.
        _ = sync.activate(owner: "password", client: "probe", reported: nil)
        #expect(sync.receive(.alphabetic, owner: "password", client: "probe", protected: true) == .external(.direct))
        sync.report(.alphabetic, owner: "password")
        #expect(sync.update(owner: "password", base: .direct, temporary: false) == nil)
        sync.deactivate(owner: "password")
        // Back in the field that showed temporary Roman: its inherited Roman
        // report is still taken back to Hiragana.
        #expect(sync.activate(owner: "field", client: "probe", reported: .alphabetic) == .hiragana)
        #expect(sync.receive(.alphabetic, owner: "field", client: "probe") == .acknowledgement)
        #expect(reconcile(sync, owner: "field", reported: .alphabetic)?.mode == .hiragana)
        #expect(acknowledge(sync, .hiragana, owner: "field", client: "probe") == .acknowledgement)
        #expect(sync.base == .hiragana)
    }
    @Test func aHiraganaReportInAPasswordFieldIsNotTakenAsTheInheritedDisplay() {
        let sync = InputModeSynchronization()
        leaveTemporaryRoman(sync, owner: "field")
        _ = sync.activate(owner: "password", client: "probe", reported: nil)
        #expect(sync.receive(.hiragana, owner: "password", client: "probe", protected: true) == .external(.hiragana))
        #expect(sync.receive(.alphabetic, owner: "password", client: "probe", protected: true) == .external(.direct))
    }
    /// The order a real run recorded in a password field: the system reports
    /// Roman before the field turns on secure input, so the report is taken
    /// as the inherited display and answered with Hiragana. Secure input is
    /// seen at the first key; the field then becomes direct, asks for Roman,
    /// and keeps the Hiragana base for the field that follows.
    @Test func secureInputSeenAfterTheFirstReportMakesThePasswordFieldDirect() {
        let sync = InputModeSynchronization()
        leaveTemporaryRoman(sync, owner: "field")
        _ = sync.activate(owner: "password", client: "probe", reported: nil)
        #expect(sync.receive(.alphabetic, owner: "password", client: "probe") == .acknowledgement)
        #expect(reconcile(sync, owner: "password", reported: .alphabetic)?.mode == .hiragana)
        #expect(acknowledge(sync, .hiragana, owner: "password", client: "probe") == .acknowledgement)
        #expect(sync.protect(owner: "password"))
        #expect(sync.isProtected && sync.desired == .alphabetic)
        // The controller makes the session direct and reconciles.
        sync.report(.hiragana, owner: "password")
        #expect(sync.update(owner: "password", base: .direct, temporary: false)?.mode == .alphabetic)
        #expect(acknowledge(sync, .alphabetic, owner: "password", client: "probe") == .acknowledgement)
        #expect(sync.update(owner: "password", base: .direct, temporary: false) == nil)
        #expect(!sync.protect(owner: "password"))
        #expect(sync.base == .hiragana)
        sync.deactivate(owner: "password")
        // A new field inherits the password field's Roman: taken back.
        #expect(sync.activate(owner: "next", client: "probe", reported: nil) == .hiragana)
        #expect(sync.receive(.alphabetic, owner: "next", client: "probe") == .acknowledgement)
        #expect(reconcile(sync, owner: "next", reported: .alphabetic)?.mode == .hiragana)
        #expect(acknowledge(sync, .hiragana, owner: "next", client: "probe") == .acknowledgement)
        // After that, a Roman report is still the person's choice.
        #expect(acknowledge(sync, .alphabetic, owner: "next", client: "probe") == .external(.direct))
        #expect(sync.base == .direct)
    }
    @Test func aRomanReportInAProtectedFieldKeepsItDirectWithoutChangingTheBase() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "password", client: "probe", reported: .hiragana)
        #expect(sync.protect(owner: "password"))
        #expect(sync.receive(.alphabetic, owner: "password", client: "probe") == .external(.direct))
        sync.report(.alphabetic, owner: "password")
        #expect(sync.update(owner: "password", base: .direct, temporary: false) == nil)
        #expect(sync.base == .hiragana)
    }
    @Test func hiraganaChosenInAPasswordFieldIsNotTakenBack() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "password", client: "probe", reported: .alphabetic)
        #expect(sync.protect(owner: "password"))
        // The person presses the kana key: the session asks for Hiragana.
        #expect(sync.update(owner: "password", base: .hiragana, temporary: false)?.mode == .hiragana)
        #expect(!sync.isProtected && sync.base == .hiragana)
        #expect(!sync.protect(owner: "password"))
        // So does a Hiragana chosen from the menu.
        _ = sync.activate(owner: "other", client: "probe", reported: .alphabetic)
        #expect(sync.protect(owner: "other"))
        #expect(sync.receive(.hiragana, owner: "other", client: "probe") == .external(.hiragana))
        #expect(!sync.protect(owner: "other"))
    }
    @Test func persistentEnglishStaysAfterAPasswordField() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "field", client: "probe", reported: .alphabetic)
        sync.deactivate(owner: "field")
        _ = sync.activate(owner: "password", client: "probe", reported: .alphabetic)
        #expect(sync.protect(owner: "password"))
        #expect(sync.update(owner: "password", base: .direct, temporary: false) == nil)
        sync.deactivate(owner: "password")
        #expect(sync.activate(owner: "next", client: "probe", reported: .alphabetic) == .direct)
        #expect(sync.receive(.alphabetic, owner: "next", client: "probe") == .external(.direct))
    }
    @Test func protectionIsForgottenWithTheField() {
        let sync = InputModeSynchronization()
        _ = sync.activate(owner: "password", client: "probe", reported: .alphabetic)
        #expect(sync.protect(owner: "password"))
        sync.deactivate(owner: "password")
        #expect(!sync.isProtected && !sync.protect(owner: "password"))
        _ = sync.activate(owner: "field", client: "probe", reported: .hiragana)
        #expect(!sync.isProtected)
    }
}
