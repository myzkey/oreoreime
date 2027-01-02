import Foundation
import Testing
import Domain
@testable import Session

/// What each combination of signals becomes. The session and the host read only
/// this value, so a wrong answer here is a secret kept somewhere.
@Suite struct InputProtectionTests {
    private func of(secure: Bool?, typedProtected: Bool = false, privacy: PrivateInput = PrivateInput(), application: String? = "app", typedPrivate: Bool = false) -> InputProtection {
        InputProtection.of(secureInput: secure, typedWhileProtected: typedProtected, privacy: privacy, application: application, typedWhilePrivate: typedPrivate)
    }

    @Test func ordinaryInputIsNormalAndMayUseEverything() {
        let state = of(secure: false)
        #expect(state == .normal && state.state == .normal && !state.isSheltered)
        #expect(state.request == .ordinary && state.personal(usesDictionary: false) == .all)
        #expect(state.offersSnippets(usesSnippets: false) && state.offersClipboard && state.offersFieldWords && state.readsCodePlaces)
    }

    @Test func aFieldThatCannotBeToldCountsAsProtected() {
        let state = of(secure: nil)
        #expect(state.state == .protected(.unknownField) && !state.isSecureNow)
        #expect(state.personal(usesDictionary: true) == .none && state.request == RequestPrivacy(isProtected: true, isPrivate: false))
        #expect(!state.offersSnippets(usesSnippets: true) && !state.offersClipboard && !state.offersFieldWords && !state.readsCodePlaces)
    }

    @Test func secureInputProtectsAndWinsOverWhatWasTypedBefore() {
        #expect(of(secure: true).state == .protected(.secureField) && of(secure: true).isSecureNow)
        #expect(of(secure: true, typedProtected: true).state == .protected(.secureField))
        let earlier = of(secure: false, typedProtected: true)
        #expect(earlier.state == .protected(.typedWhileProtected) && !earlier.isSecureNow && earlier.personal(usesDictionary: true) == .none)
    }

    @Test func privateInputKeepsWhatTheUserRegisteredOnly() {
        let on = of(secure: false, privacy: PrivateInput(enabled: true))
        #expect(on.state == .private(.switchedOn) && on.isPrivateNow && !on.isProtected)
        #expect(on.personal(usesDictionary: true) == .withoutHistory(dictionary: true) && on.personal(usesDictionary: false) == .withoutHistory(dictionary: false))
        #expect(on.offersSnippets(usesSnippets: true) && !on.offersSnippets(usesSnippets: false) && !on.offersClipboard && !on.offersFieldWords && !on.readsCodePlaces)
        #expect(on.request == RequestPrivacy(isProtected: false, isPrivate: true))
        let chosen = of(secure: false, privacy: PrivateInput(applications: ["bank"]), application: "bank")
        #expect(chosen.state == .private(.application) && chosen.isPrivateNow)
        #expect(of(secure: false, privacy: PrivateInput(applications: ["bank"]), application: "other") == .normal)
        // An application that is not known may be one of those chosen.
        #expect(of(secure: false, privacy: PrivateInput(applications: ["bank"]), application: nil).state == .private(.application))
        #expect(of(secure: false, application: nil) == .normal)
        let earlier = of(secure: false, typedPrivate: true)
        #expect(earlier.state == .private(.typedWhilePrivate) && earlier.isPrivate && !earlier.isPrivateNow)
    }

    @Test func protectedAndPrivateAtOnceKeepBothMarks() {
        let both = of(secure: true, privacy: PrivateInput(enabled: true))
        #expect(both.state == .protected(.secureField) && both.isPrivate && both.isPrivateNow)
        #expect(both.request == RequestPrivacy(isProtected: true, isPrivate: true) && both.personal(usesDictionary: true) == .none)
        #expect(!both.offersSnippets(usesSnippets: true))
    }

    /// The same value the session decides with, for each client it may have.
    @MainActor @Test func theSessionReportsTheStateOfItsClient() throws {
        let h = try SessionFixture()
        #expect(h.session.protection == .normal)
        h.client.secureInput = true
        #expect(h.session.protection.state == .protected(.secureField))
        h.client.secureInput = false
        h.session.deactivate()
        #expect(h.session.protection.state == .protected(.unknownField))
    }

    @MainActor @Test func textTypedInAPasswordFieldStaysProtectedAfterItEnds() throws {
        let h = try SessionFixture()
        h.client.secureInput = true; h.type("abc"); h.client.secureInput = false
        #expect(h.session.protection.state == .protected(.typedWhileProtected))
        h.session.commitComposition()
        #expect(h.session.protection == .normal)
    }
}
