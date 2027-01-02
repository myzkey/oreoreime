import Foundation
import COreoreIMECore
import Domain
import Application
import Infrastructure

/// The engine inside this process, for systems where an input method cannot
/// start another one. It searches the dictionary without a ranking model.
public actor EmbeddedEngine: ConversionEngine {
    /// Giving up a request does not wait for the answer, so the handle is shared.
    /// It is closed when nobody can use it any more. The library refuses an engine
    /// that is closed, so a late call can do no harm.
    private final class Handle: Sendable {
        let engine: OreoreIMECore
        init(_ engine: OreoreIMECore) { self.engine = engine }
        deinit { _ = oreoreime_core_close(engine) }
    }
    private let arguments: [String]
    private var handle: Handle?
    private var lastRequest: UInt64 = 0

    /// The arguments of the command line, with the paths of the dictionary and
    /// the models. Nothing is opened yet.
    public init(arguments: [String]) { self.arguments = arguments }

    /// Opens the files before the first conversion needs them.
    public func prepare() throws { _ = try opened() }
    /// Frees the engine. The next request opens it again.
    public func close() { handle = nil }

    public func candidates(reading: String, limit: Int, privacy: RequestPrivacy) async throws -> [Domain.Candidate] {
        var request = try WorkerRequest.candidates(reading: reading, limit: limit).marked(privacy); request.final = true
        return try await exchange(request).candidates(reading: reading)
    }
    public func readings(of text: String, limit: Int, privacy: RequestPrivacy) async throws -> [String] {
        try await exchange(.readings(of: text, limit: limit).marked(privacy)).surfaces
    }
    public func compare(_ readings: [String], privacy: RequestPrivacy) async throws -> [ReadingCost] {
        try await exchange(.compare(readings).marked(privacy)).comparison(of: readings)
    }
    public func forgetRequests() { if let handle { _ = oreoreime_core_forget(handle.engine) } }

    private func opened() throws -> Handle {
        if let handle { return handle }
        guard oreoreime_core_version() == 2 else { throw EngineError.unavailable("Unknown engine version") }
        var engine: OreoreIMECore = 0, text = OreoreIMEText()
        let settings = [UInt8](try JSONEncoder().encode(arguments))
        let status = oreoreime_core_open(settings, settings.count, &engine, &text)
        let error = Self.taken(&text)
        guard status == 0, engine != 0 else { throw EngineError.unavailable(String(decoding: error, as: UTF8.self)) }
        let opened = Handle(engine); handle = opened
        return opened
    }
    private func exchange(_ request: WorkerRequest) async throws -> WorkerResponse {
        try Task.checkCancellation()
        let handle = try opened()
        lastRequest += 1
        var request = request; request.id = lastRequest
        let id = lastRequest, bytes = [UInt8](try JSONEncoder().encode(request))
        let (status, data) = await withTaskCancellationHandler {
            var text = OreoreIMEText()
            let status = oreoreime_core_answer(handle.engine, bytes, bytes.count, &text)
            return (status, Self.taken(&text))
        } onCancel: { _ = oreoreime_core_give_up(handle.engine, id) }
        // An error inside the engine ends it; the next request starts afresh.
        if status == 3 { self.handle = nil }
        guard status == 0 else { throw status == 1 ? EngineError.invalidRequest : EngineError.invalidResponse }
        let response = try WorkerResponse.decoded(data, for: request)
        if response.cancelled == true || Task.isCancelled { throw CancellationError() }
        return response
    }
    private static func taken(_ text: inout OreoreIMEText) -> Data {
        defer { oreoreime_core_free(&text) }
        return text.bytes.map { Data(bytes: $0, count: text.length) } ?? Data()
    }
}
