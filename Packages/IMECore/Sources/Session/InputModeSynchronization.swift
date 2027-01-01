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
    /// The system may report the inherited Roman display of a new context twice:
    /// once as it activates, and once more when the text view restores its saved
    /// source after the reset to Hiragana was already confirmed. The second report
    /// is still inherited, not a choice, as long as nothing was typed in between.
    private enum InheritedDisplay { case none, reset, confirmed }
    private var inheritedDisplay = InheritedDisplay.none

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
        lastAcknowledgedSerial = 0; inheritedDisplay = .none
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
        self.owner = nil; client = nil; requested = nil; epoch &+= 1; inheritedDisplay = .none
        desired = base == .direct ? .alphabetic : .hiragana
    }
    /// A key was typed in the active context. A Roman report after it is the
    /// user's choice, never a restored display.
    public func noteInput(owner: String) {
        guard isActive(owner: owner) else { return }
        inheritedDisplay = .none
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
        self.base = base; self.temporary = temporary
        let next: InputModeIndicator = base == .direct || temporary ? .alphabetic : .hiragana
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
            if mode == .hiragana, inheritedDisplay == .reset { inheritedDisplay = .confirmed }
            if mode == .alphabetic, initialTemporaryModePending { initialTemporaryModePending = false }
            return .acknowledgement
        }
        if protected { initialTemporaryModePending = false; inheritedDisplay = .none }
        if mode == .alphabetic, base == .hiragana, inheritedDisplay == .confirmed {
            // The text view restored the Roman source it had saved; take the
            // context back to Hiragana once more.
            inheritedDisplay = .none
            needsReconciliation = true
            return .acknowledgement
        }
        inheritedDisplay = .none
        if initialTemporaryModePending {
            initialTemporaryModePending = false
            if mode == .alphabetic, base == .hiragana {
                if temporaryContexts[owner]?.resetConfirmed == true {
                    temporaryContexts.removeValue(forKey: owner)
                    return .ignored
                }
                needsReconciliation = true
                inheritedDisplay = .reset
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
