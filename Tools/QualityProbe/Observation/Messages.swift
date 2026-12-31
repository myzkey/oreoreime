import Foundation

/// JSON lines between ime-quality and the probe. The other side is
/// Packages/IMEQuality/src/probe.rs, and Tools/IMEQuality/ime_quality/probe.py for the
/// commands that are still in Python; all change together with the version.
public enum ProbeProtocol { public static let version = 1 }

/// Where in the way to the user candidates were seen.
public enum Stage: String, Codable, Sendable, CaseIterable {
    /// The search, before the model.
    case decoder
    /// What the engine answers, after the model.
    case ranked
    /// What the session shows first, after rules, exclusions and additions.
    case presented
    /// Shown again once possible mistakes were looked for. Only when it changed.
    case corrected
}
/// Why the candidates were asked for.
public enum ProbeMode: String, Codable, Sendable, CaseIterable {
    /// Directly from the engine, always as many as there may be.
    case diagnostic
    /// While typing.
    case suggestion
    /// With the conversion key, without suggestions before.
    case conversion
    /// With the conversion key while suggestions are shown.
    case handover
}
public struct ProbeRequest: Codable, Sendable {
    public let id: String
    /// Text to convert, or the keys that are typed one by one.
    public var reading: String?
    public var keys: String?
    public var modes: [ProbeMode]?
    /// Only for `diagnostic`; how many the app asks for is up to the app.
    public var limit: Int?
    public init(id: String, reading: String? = nil, keys: String? = nil, modes: [ProbeMode]? = nil, limit: Int? = nil) { self.id = id; self.reading = reading; self.keys = keys; self.modes = modes; self.limit = limit }
}
public struct ObservedCandidate: Codable, Equatable, Sendable {
    public let reading: String, surface: String, origin: String
    public init(reading: String, surface: String, origin: String) { self.reading = reading; self.surface = surface; self.origin = origin }
}
public struct Observation: Codable, Equatable, Sendable {
    public let stage: Stage, mode: ProbeMode
    /// With letters that are not kana yet, the conversion key takes more than suggestions do.
    public let reading: String
    /// How many the engine was asked for, at most.
    public let limit: Int
    /// In order; the first has rank 1. Empty: asked, and there were none.
    public var candidates: [ObservedCandidate] = []
    public var error: String?
    /// Only for the engine itself. In the other modes its answers may come from memory.
    public var milliseconds: Double?
}
public struct ProbeAnswer: Codable, Equatable, Sendable {
    public let id: String
    /// What suggestions are for, and typed letters after it that are not kana yet.
    public var reading = "", unfinished = ""
    public var observations: [Observation] = []
    public var stages: [String: Double] = [:]
    /// The request itself could not be answered.
    public var error: String?
    public init(id: String) { self.id = id }
}
public struct ProbeGreeting: Codable, Sendable {
    public let `protocol`: Int, limit: Int, firstPage: Int, clock: String
}
