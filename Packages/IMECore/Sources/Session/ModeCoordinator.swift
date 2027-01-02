import Foundation
import Domain

/// Keeps one controller's input session, the client's IMK mode and the mode the
/// application shows in step. The IMK controller only forwards what the system
/// says and asks; what to do about it is decided here, where it can be tested.
///
/// The shared `InputModeSynchronization` keeps what is true across controllers:
/// the persistent base mode, outstanding requests and protected fields. This
/// type keeps what belongs to one controller: the last mode its client
/// reported, a report that came before the session was active, and whether the
/// session is being changed to follow the system, when nothing is sent back.
@MainActor public final class ModeCoordinator {
    /// What the coordinator needs from the host. Each is asked at the moment it
    /// is needed, as the system may have changed in between.
    public struct Host {
        /// Whether the field takes secure input now.
        public var isSecureInput: () -> Bool
        /// Whether there is a client to ask for a mode.
        public var hasClient: () -> Bool
        /// Ask the client to show this mode.
        public var selectMode: (InputModeIndicator) -> Void
        /// The mode an application starts in, if it has one of its own.
        public var startingMode: (_ application: String?, _ now: InputBehaviorMode) -> InputBehaviorMode?
        /// Warm the conversion engine.
        public var prepareEngine: () -> Void
        /// Diagnostics only: a phase, and the mode it is about.
        /// Diagnostics only: the state of the session and the modes at a phase.
        public var trace: (_ phase: StaticString, _ argument: InputModeIndicator?) -> Void
        /// Diagnostics only: something that happened.
        public var event: (_ phase: StaticString) -> Void
        /// How long a request may go unanswered before it is asked again.
        public var retryDelay: Duration
        public init(isSecureInput: @escaping () -> Bool, hasClient: @escaping () -> Bool, selectMode: @escaping (InputModeIndicator) -> Void,
                    startingMode: @escaping (String?, InputBehaviorMode) -> InputBehaviorMode? = { _, _ in nil }, prepareEngine: @escaping () -> Void = {},
                    trace: @escaping (StaticString, InputModeIndicator?) -> Void = { _, _ in }, event: @escaping (StaticString) -> Void = { _ in }, retryDelay: Duration = .milliseconds(250)) {
            self.isSecureInput = isSecureInput; self.hasClient = hasClient; self.selectMode = selectMode
            self.startingMode = startingMode; self.prepareEngine = prepareEngine; self.trace = trace; self.event = event; self.retryDelay = retryDelay
        }
    }

    public let owner: String
    private let session: InputSession
    private let sync: InputModeSynchronization
    private let host: Host
    /// The session is being changed to follow the system: nothing is asked back.
    private var applyingSystemMode = false
    private var activeClient: String?
    /// The mode the client reported last. Only owner-validated IMK mode
    /// notifications count: the server's background input source can differ
    /// from the client's, and asking for a mode never changes this.
    public private(set) var reportedMode: InputModeIndicator?
    /// A report that came while the session was not active, for the client.
    private var pendingSystemMode: (mode: InputModeIndicator, client: String)?
    private var retry: Task<Void, Never>?
    private var enginePrepared = false
    /// What is asked of the client and not yet answered.
    public var requested: InputModeSynchronization.Request? { sync.requested }

    public init(session: InputSession, synchronization: InputModeSynchronization, owner: String, host: Host) {
        self.session = session; sync = synchronization; self.owner = owner; self.host = host
    }

    /// Before the system's own activation: which client this is.
    public func willActivate(client: String) {
        activeClient = client
        _ = sync.activate(owner: owner, client: client, reported: reportedMode)
    }
    /// After it: the session starts, in the mode the system has.
    public func didActivate(_ client: (any SessionClient)?, application: String?) {
        applyingSystemMode = true
        session.activate(client)
        if let (mode, identity) = pendingSystemMode, identity == activeClient {
            _ = sync.receive(mode, owner: owner, client: identity, protected: host.isSecureInput())
        }
        pendingSystemMode = nil
        if session.inputBehaviorMode != sync.base { session.selectInputMode(sync.base) }
        applyingSystemMode = false
        host.trace("activate.ready", nil)
        synchronizeAfterCurrentCallback()
        startInOwnMode(of: application)
    }
    public func deactivate() {
        host.trace("deactivate.begin", nil); retry?.cancel()
        sync.deactivate(owner: owner)
        session.deactivate(); host.trace("deactivate.ready", nil)
    }
    /// The system asks for the text to be finished, as when the user goes elsewhere.
    public func commitComposition() {
        host.trace("commit.begin", nil)
        if session.isTemporaryLatinInput { sync.rememberTemporaryContext(owner: owner) }
        let previous = applyingSystemMode
        applyingSystemMode = true; session.commitComposition(); applyingSystemMode = previous
        host.trace("commit.end", nil)
        // A source switch can commit before deactivating this controller.
        // Reconcile only after that callback sequence has completed.
        synchronizeAfterCurrentCallback()
    }
    /// The session's activity or mode changed.
    public func sessionChanged() { synchronize() }
    /// The system set the client's mode, for this client.
    public func systemSetMode(_ mode: InputModeIndicator, client identity: String, sessionClient: any SessionClient) {
        guard session.isActive else { pendingSystemMode = (mode, identity); reportedMode = mode; return }
        let notification = sync.receive(mode, owner: owner, client: identity, protected: host.isSecureInput())
        switch notification {
        case .acknowledgement: reportedMode = mode; host.event("mode.set.acknowledged")
        case .external: reportedMode = mode; host.event("mode.set.external")
        case .ignored: host.event("mode.set.ignored")
        }
        if case .external(let base) = notification,
           base != session.inputBehaviorMode || (session.isTemporaryLatinInput && base == .hiragana) {
            applyingSystemMode = true
            session.selectInputMode(base, client: sessionClient)
            applyingSystemMode = false
        }
        synchronizeAfterCurrentCallback()
    }
    /// Another keyboard input source was selected somewhere.
    public func inputSourceChanged() {
        guard sync.isActive(owner: owner) else { return }
        sync.report(reportedMode, owner: owner)
        // A source chosen externally is an observation, not an instruction to
        // force our previous display mode back onto the user's selection.
        if sync.needsReconciliation { synchronize() }
    }
    /// A password field turns on secure input only after it has become the
    /// client, often after its first mode report. Checked again before each
    /// key, so that no kana is composed there.
    public func protectIfSecure(_ client: any SessionClient) {
        guard host.isSecureInput(), sync.protect(owner: owner) else { return }
        host.event("mode.protected")
        if session.inputBehaviorMode != .direct || session.isTemporaryLatinInput {
            applyingSystemMode = true
            session.selectInputMode(.direct, client: client)
            applyingSystemMode = false
        }
        synchronize()
    }

    /// Only after the callback, like a choice made with the keyboard: until then
    /// the system still tells which mode it has.
    private func startInOwnMode(of application: String?) {
        guard let mode = host.startingMode(application, sync.base) else { return }
        let epoch = sync.epoch
        Task { @MainActor [weak self] in
            await Task.yield()
            guard let self, self.sync.epoch == epoch, !self.session.hasPendingWork else { return }
            self.session.selectInputMode(mode)
        }
    }
    /// Warm the engine once each time kana input becomes current, so direct
    /// input alone never launches it.
    private func prepareEngineIfNeeded() {
        guard !applyingSystemMode else { return }
        let needed = session.isActive && session.inputBehaviorMode == .hiragana
        if needed && !enginePrepared { host.prepareEngine() }
        enginePrepared = needed
    }
    private func synchronize() {
        prepareEngineIfNeeded()
        guard session.isActive, !applyingSystemMode, sync.isActive(owner: owner), host.hasClient() else { return }
        sync.report(reportedMode, owner: owner)
        guard reportedMode != nil else { return }
        guard let request = sync.update(owner: owner, base: session.inputBehaviorMode, temporary: session.isTemporaryLatinInput) else { return }
        host.trace("mode.request.begin", request.mode)
        host.selectMode(request.mode)
        host.trace("mode.request.end", request.mode)
        retry?.cancel()
        let delay = host.retryDelay
        retry = Task { @MainActor [weak self] in
            do { try await Task.sleep(for: delay) } catch { return }
            guard let self, self.sync.requested == request else { return }
            self.sync.report(self.reportedMode, owner: self.owner)
            if self.sync.requested == request {
                self.sync.requestNotObserved(request)
                if self.reportedMode != nil { self.synchronize() }
            }
        }
    }
    private func synchronizeAfterCurrentCallback() {
        let epoch = sync.epoch
        Task { @MainActor [weak self] in
            await Task.yield()
            guard let self, self.sync.epoch == epoch else { return }
            self.synchronize()
        }
    }
}
