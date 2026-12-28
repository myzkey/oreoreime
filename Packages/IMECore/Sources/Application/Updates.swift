import Foundation

public enum UpdateEvent: Equatable, Sendable {
    case unavailable, idle, checking, downloading(String), preparing(String), ready(String), upToDate, failed, installing
}

/// Only update metadata and lifecycle commands cross this boundary. No input,
/// policy snapshot, client identifier, or personal dictionary is exposed.
@MainActor public protocol UpdateDriving: AnyObject {
    var onEvent: ((UpdateEvent) -> Void)? { get set }
    var isAvailable: Bool { get }
    func start(automatic: Bool)
    func check()
    func setAutomatic(_ enabled: Bool)
    func install()
}
