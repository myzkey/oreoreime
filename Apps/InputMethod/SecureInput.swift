import Carbon
import Domain

/// The one place that asks the system whether the field takes secure input: a
/// password field, or a screen that is locked. Nothing else calls the system for
/// it (checked by `cargo xtask check-architecture`); what it means for the
/// session is worked out by `InputProtection`.
///
/// No key or notification says that a field became protected, so it is asked
/// again before each key, when the system reports a mode, and while the
/// candidate panel is open (see `IMKCandidatePresenter`).
@MainActor enum SecureInput {
    static var isEnabled: Bool { IsSecureEventInputEnabled() }
    /// For what is not typed into a session, as the clipboard history: the front
    /// application stands for the field, and nothing was typed earlier.
    static func protection(application: String?) -> InputProtection {
        InputProtection.of(secureInput: isEnabled, typedWhileProtected: false, privacy: PrivateInput(preferences: .standard),
                           application: application, typedWhilePrivate: false)
    }
}
