public enum InputBehaviorMode: String, Sendable { case hiragana, direct }

/// Requests, setter acknowledgements, and client-reported IMK modes are separate.
/// Reports come from owner-validated IMK mode notifications. A background
/// server's TIS snapshot and a missing default getter value are not authoritative
/// for the foreground client's input source. Native tests query that client.
/// IMK setters carry no request ID; only outstanding, owner-matched requests
/// are consumed as acknowledgements. An unverified request never changes input.
@MainActor public final class InputModeSynchronization {
    public struct Request: Equatable, Sendable {
        public let id: UInt64
        public let epoch: UInt64
        public let owner: String
        public let mode: InputModeIndicator
    }
    public enum Notification: Equatable, Sendable {
        case acknowledgement, external(InputBehaviorMode), ignored
    }
    public var onBaseChange: ((InputBehaviorMode) -> Void)?
    public var onActiveClientChange: (() -> Void)?
    /// IMK activation, rather than the background server's TIS snapshot,
    /// determines whether replacing this process could disrupt a text client.
    public var hasActiveClient: Bool { owner != nil }
    public private(set) var base: InputBehaviorMode = .hiragana {
        didSet { if oldValue != base { onBaseChange?(base) } }
    }
    public private(set) var desired: InputModeIndicator = .hiragana
    public private(set) var requested: Request?
    public private(set) var reported: InputModeIndicator?
    public private(set) var epoch: UInt64 = 0
    public private(set) var needsReconciliation = false
    private var owner: String? {
        didSet { if (oldValue == nil) != (owner == nil) { onActiveClientChange?() } }
    }
    private var client: String?
    private var serial: UInt64 = 0
    private var lastAcknowledgedSerial: UInt64 = 0
    private var echoes: [Request] = []
    private var attempts = 0
    private var temporary = false
    private var carryTemporaryDisplay = false
    private struct TemporaryContext { let epoch: UInt64; var resetConfirmed = false }
    private var temporaryContexts: [String: TemporaryContext] = [:]
    private var initialTemporaryModePending = false
    /// The active field takes secure input. It stays in Roman without
    /// changing the persistent base, which the next field returns to.
    public private(set) var isProtected = false
    /// The person chose Hiragana in this protected field: not taken back.
    private var protectionWaived = false

    public init() {}
    public func isActive(owner: String) -> Bool { self.owner == owner }
    public func activate(owner: String, client: String, reported: InputModeIndicator?) -> InputBehaviorMode {
        if temporary && base == .hiragana, let previous = self.owner {
            rememberTemporaryContext(owner: previous); carryTemporaryDisplay = true
        }
        epoch &+= 1; self.owner = owner; self.client = client; requested = nil; attempts = 0
        // selectMode can reenter activation before its reply arrives. Retain
        // only two replies for that same owner; unrelated or missing replies
        // must not exhaust the budget of later fields.
        echoes = Array(echoes.filter { $0.owner == owner }.suffix(2))
        lastAcknowledgedSerial = 0
        isProtected = false; protectionWaived = false
        self.reported = reported
        if temporaryContexts[owner] != nil { base = .hiragana; carryTemporaryDisplay = true }
        else if !carryTemporaryDisplay, let reported { base = reported == .alphabetic ? .direct : .hiragana }
        initialTemporaryModePending = base == .hiragana &&
            (temporaryContexts[owner] != nil || (carryTemporaryDisplay && reported != .hiragana))
        desired = base == .direct ? .alphabetic : .hiragana
        needsReconciliation = reported != desired
        temporary = false
        onBaseChange?(base)
        return base
    }
    public func deactivate(owner: String) {
        guard isActive(owner: owner) else { return }
        if temporary && base == .hiragana { rememberTemporaryContext(owner: owner) }
        if initialTemporaryModePending, base == .hiragana, temporaryContexts[owner] == nil {
            temporaryContexts[owner] = TemporaryContext(epoch: epoch)
        }
        carryTemporaryDisplay = carryTemporaryDisplay || temporaryContexts[owner] != nil
        // The next field may inherit the protected field's Roman display; like
        // temporary English, that report is taken back to the Hiragana base.
        if isProtected && base == .hiragana { carryTemporaryDisplay = true }
        isProtected = false; protectionWaived = false
        self.owner = nil; client = nil; requested = nil; epoch &+= 1
        desired = base == .direct ? .alphabetic : .hiragana
    }
    public func rememberTemporaryContext(owner: String) {
        guard isActive(owner: owner), temporary, base == .hiragana else { return }
        if temporaryContexts[owner] == nil { temporaryContexts[owner] = TemporaryContext(epoch: epoch) }
    }
    public func forget(owner: String) {
        if isActive(owner: owner) { deactivate(owner: owner) }
        temporaryContexts.removeValue(forKey: owner)
    }
    public func update(owner: String, base: InputBehaviorMode, temporary: Bool) -> Request? {
        guard isActive(owner: owner) else { return nil }
        if temporary && !self.temporary {
            temporaryContexts.removeValue(forKey: owner)
            initialTemporaryModePending = false; carryTemporaryDisplay = false
        }
        // In a protected field the session is direct only for that field. A
        // switch to Hiragana there is the person's own command.
        if isProtected, base == .hiragana { isProtected = false; protectionWaived = true }
        if !isProtected { self.base = base }
        self.temporary = temporary
        let next: InputModeIndicator = isProtected || base == .direct || temporary ? .alphabetic : .hiragana
        let changed = next != desired
        if changed { desired = next; attempts = 0; needsReconciliation = true }
        // A local behavior transition is a command. A delayed client report
        // must not suppress it just because it already names the next mode.
        if !changed && reported == desired && requested == nil { needsReconciliation = false }
        guard needsReconciliation, changed || reported != desired, requested?.mode != desired, attempts < 2, echoes.count < 16 else { return nil }
        serial &+= 1; attempts += 1
        let request = Request(id: serial, epoch: epoch, owner: owner, mode: desired)
        requested = request; echoes.append(request)
        return request
    }
    public func report(_ mode: InputModeIndicator?, owner: String) {
        guard isActive(owner: owner) else { return }
        reported = mode
        if mode == requested?.mode { requested = nil }
        if mode == desired && requested == nil { needsReconciliation = false }
        if mode == .hiragana {
            carryTemporaryDisplay = false
            if let context = temporaryContexts[owner], context.epoch < epoch, !initialTemporaryModePending {
                temporaryContexts.removeValue(forKey: owner)
            }
        }
    }
    /// Secure input is seen in the active field. It may be enabled only after
    /// the field's first mode report, which may already have been taken as the
    /// inherited display and answered with Hiragana. A password field never
    /// composes kana, so the field becomes direct; the base is kept for the
    /// fields that follow. Returns whether the field became protected now.
    public func protect(owner: String) -> Bool {
        guard isActive(owner: owner), !isProtected, !protectionWaived else { return false }
        isProtected = true; initialTemporaryModePending = false
        desired = .alphabetic; requested = nil; attempts = 0
        needsReconciliation = reported != .alphabetic
        return true
    }
    /// `protected` says that the field takes secure input. The system keeps such
    /// a field in Roman, so a Roman report there is never an inherited display.
    public func receive(_ mode: InputModeIndicator, owner: String, client: String, protected: Bool = false) -> Notification {
        guard isActive(owner: owner), self.client == client else { return .ignored }
        if let index = echoes.firstIndex(where: { $0.owner == owner && $0.mode == mode }) {
            let request = echoes.remove(at: index)
            // A delayed reply to an older request must not replace a newer
            // confirmed per-client mode report in the controller.
            guard request.id >= lastAcknowledgedSerial else { return .ignored }
            lastAcknowledgedSerial = request.id
            if mode == .hiragana, initialTemporaryModePending, base == .hiragana {
                var context = temporaryContexts[owner] ?? TemporaryContext(epoch: epoch)
                context.resetConfirmed = true; temporaryContexts[owner] = context
            }
            if mode == .alphabetic, initialTemporaryModePending { initialTemporaryModePending = false }
            return .acknowledgement
        }
        // Neither the user nor the system is overruled in a secure field.
        if protected { initialTemporaryModePending = false }
        if mode == .alphabetic, protected || isProtected {
            isProtected = true; protectionWaived = false
            desired = .alphabetic; requested = nil; attempts = 0; needsReconciliation = false
            return .external(.direct)
        }
        if mode == .hiragana, protected || isProtected { isProtected = false; protectionWaived = true }
        if initialTemporaryModePending {
            initialTemporaryModePending = false
            if mode == .alphabetic, base == .hiragana {
                if temporaryContexts[owner]?.resetConfirmed == true {
                    temporaryContexts.removeValue(forKey: owner)
                    return .ignored
                }
                needsReconciliation = true
                return .acknowledgement
            }
        }
        base = mode == .alphabetic ? .direct : .hiragana
        temporaryContexts.removeValue(forKey: owner)
        carryTemporaryDisplay = false
        desired = mode; requested = nil; attempts = 0; needsReconciliation = false
        return .external(base)
    }
    public func requestNotObserved(_ request: Request) {
        guard isActive(owner: request.owner), request.epoch == epoch, requested == request else { return }
        requested = nil
        needsReconciliation = true
    }
}
