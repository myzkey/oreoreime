import Foundation
import Darwin
import Domain
import Application
import Infrastructure

/// The worker's input. Requests come from the adapter; giving one up may come
/// from anywhere while the adapter waits for the answer.
private final class WorkerInput: @unchecked Sendable {
    private let lock = NSLock()
    private var handle: FileHandle?
    func use(_ value: FileHandle?) { lock.withLock { try? handle?.close(); handle = value } }
    func write(_ data: Data) throws {
        try lock.withLock {
            guard let handle else { throw EngineError.disconnected }
            try handle.write(contentsOf: data)
        }
    }
    func giveUp(_ request: UInt64) { try? write(Data("{\"cancel\":\(request)}\n".utf8)) }
}
public struct EngineTrace: Sendable {
    public let decoder: [String], ranked: [String], origins: [String]
    public let milliseconds: [String: Double]
    public init(decoder: [String], ranked: [String], origins: [String], milliseconds: [String: Double]) {
        self.decoder = decoder; self.ranked = ranked; self.origins = origins; self.milliseconds = milliseconds
    }
}
/// Own Rust/optional neural worker runs outside the input method main thread.
public actor EngineAdapter: ConversionEngine {
    private var worker: Process?
    private let input = WorkerInput()
    private var lastRequest: UInt64 = 0
    private var output: FileHandle?
    private var buffered = Data()
    private let executable: URL
    private let arguments: [String]
    private let responseTimeout: TimeInterval
    private var preparationFailed = false
    public init(executable: URL = Bundle.main.executableURL!, arguments: [String] = ["--engine-worker"], responseTimeout: TimeInterval = 5) {
        precondition(responseTimeout.isFinite && responseTimeout > 0)
        self.executable = executable; self.arguments = arguments; self.responseTimeout = responseTimeout
    }
    /// Launch and warm the worker before the first conversion needs it. A failure
    /// is left for a real conversion to report, and is not retried on every focus.
    public func prepare() async {
        guard worker?.isRunning != true, !preparationFailed else { return }
        do { _ = try await candidates(reading: "あ", limit: 1, privacy: .ordinary) }
        catch is CancellationError {}
        catch { preparationFailed = true }
    }
    public func candidates(reading: String, limit: Int, privacy: RequestPrivacy) async throws -> [Domain.Candidate] {
        try await exchange(.candidates(reading: reading, limit: limit).marked(privacy)) { try $0.candidates(reading: reading) }
    }
    /// The same, with the time that each stage of the engine took. For measuring
    /// with made-up text only: it carries no marks.
    public func timedCandidates(reading: String, limit: Int) async throws -> (candidates: [Domain.Candidate], stages: [String: Double]) {
        var request = try WorkerRequest.candidates(reading: reading, limit: limit); request.timed = true
        return try await exchange(request) { (try $0.candidates(reading: reading), $0.timings ?? [:]) }
    }
    /// What the search found, what the model made of it and where each of those
    /// comes from. For development tools; the app never asks for it.
    public func trace(reading: String, limit: Int) async throws -> EngineTrace {
        var request = try WorkerRequest.candidates(reading: reading, limit: limit); request.timed = true; request.trace = true
        return try await exchange(request) { response in
            guard let decoder = response.decoder, decoder.count <= limit, let origins = response.origins, origins.count == response.surfaces.count else { throw EngineError.invalidResponse }
            return EngineTrace(decoder: decoder, ranked: response.surfaces, origins: origins, milliseconds: response.timings ?? [:])
        }
    }
    /// For measuring what the engine uses.
    public var processIdentifier: Int32? { worker?.isRunning == true ? worker?.processIdentifier : nil }
    public func readings(of text: String, limit: Int, privacy: RequestPrivacy) async throws -> [String] {
        try await exchange(.readings(of: text, limit: limit).marked(privacy)) { $0.surfaces }
    }
    public func compare(_ readings: [String], privacy: RequestPrivacy) async throws -> [ReadingCost] {
        try await exchange(.compare(readings).marked(privacy)) { try $0.comparison(of: readings) }
    }
    /// Has no answer. In this actor it comes after the request that is running, and
    /// one that was given up before is never sent after it. A worker that does not
    /// know it sees the end of no request.
    public func forgetRequests() {
        buffered = Data(buffered)
        guard worker?.isRunning == true else { return }
        do { try input.write(Data("{\"cancel\":0,\"forget\":true}\n".utf8)) } catch { shutdown() }
    }
    /// Cancelling the calling task gives up its request: before it is sent, that
    /// costs nothing. Later the worker is told, and its short answer is still
    /// awaited, so that the next request starts in step with it.
    private func exchange<Value: Sendable>(_ request: WorkerRequest, _ value: @Sendable (WorkerResponse) throws -> Value) async throws -> Value {
        try Task.checkCancellation()
        lastRequest += 1
        var request = request; request.id = lastRequest
        let id = lastRequest, input = input
        return try await withTaskCancellationHandler { try answer(to: request, value) } onCancel: { input.giveUp(id) }
    }
    private func answer<Value: Sendable>(to request: WorkerRequest, _ value: @Sendable (WorkerResponse) throws -> Value) throws -> Value {
        do {
            if worker?.isRunning != true { try start() }
            var data = try JSONEncoder().encode(request); data.append(10)
            try input.write(data)
            let deadline = ProcessInfo.processInfo.systemUptime + responseTimeout
            var scannedBytes = 0
            while true {
                let remaining = deadline - ProcessInfo.processInfo.systemUptime
                guard remaining > 0 else { throw EngineError.timedOut }
                // Earlier bytes have already been checked for a newline.
                // Rescanning the entire buffer for every pipe fragment makes
                // long, unterminated responses take quadratic CPU time.
                if let end = buffered.dropFirst(scannedBytes).firstIndex(of: 10) {
                    let line = buffered[..<end]; buffered.removeSubrange(...end)
                    scannedBytes = 0
                    let prefix = Data("OREOREIME:".utf8)
                    guard line.starts(with: prefix) else { continue } // Discard upstream debug output locally.
                    let response = try WorkerResponse.decoded(line.dropFirst(prefix.count), for: request)
                    if let id = response.id, id != request.id { continue }
                    preparationFailed = false
                    // Also when the answer was already on its way.
                    if response.cancelled == true || Task.isCancelled { throw CancellationError() }
                    return try value(response)
                }
                scannedBytes = buffered.count
                guard let output else { throw EngineError.disconnected }
                var descriptor = pollfd(fd: output.fileDescriptor, events: Int16(POLLIN), revents: 0)
                let ready = poll(&descriptor, 1, Int32(min(remaining * 1000 + 1, Double(Int32.max))))
                if ready < 0, errno == EINTR { continue }
                guard ready != 0 else { throw EngineError.timedOut }
                guard ready > 0 else { throw EngineError.disconnected }
                let chunk = output.availableData
                guard !chunk.isEmpty else { throw EngineError.disconnected }
                buffered.append(chunk)
                guard buffered.count < 4_000_000 else { throw EngineError.invalidResponse }
            }
        } catch let error as CancellationError { throw error } catch { shutdown(); throw error }
    }
    public func shutdown() {
        input.use(nil); try? output?.close()
        if worker?.isRunning == true { worker?.terminate() }
        worker = nil; output = nil; buffered.removeAll()
    }
    private func start() throws {
        let process = Process(), stdin = Pipe(), stdout = Pipe()
        process.executableURL = executable; process.arguments = arguments
        process.standardInput = stdin; process.standardOutput = stdout; process.standardError = FileHandle.nullDevice
        try process.run()
        worker = process; input.use(stdin.fileHandleForWriting); output = stdout.fileHandleForReading; buffered.removeAll()
        // A crashed worker must produce a write error instead of terminating IME.
        _ = fcntl(stdin.fileHandleForWriting.fileDescriptor, F_SETNOSIGPIPE, 1)
    }
    /// Replaces this process with the engine that `EngineLaunchPolicy` allows for
    /// this build. `notice` hears why an override or a configuration was refused,
    /// in words that hold no path.
    public static func runWorker(notice: (StaticString) -> Void = { _ in }) throws {
        struct Configuration: Decodable { let executable: String; let arguments: [String] }
        let resources = Bundle.main.resourceURL
        let chosen = EngineLaunchPolicy.configurationFile(scope: .current, override: ProcessInfo.processInfo.environment[EngineLaunchPolicy.overrideVariable], resources: resources)
        if chosen.ignoredOverride { notice(EngineLaunchPolicy.ignoredOverride) }
        guard let url = chosen.file, let data = try? Data(contentsOf: url),
              let configuration = try? JSONDecoder().decode(Configuration.self, from: data) else { throw EngineError.invalidRequest }
        let launch: EngineLaunch
        do { launch = try EngineLaunchPolicy.launch(executable: configuration.executable, arguments: configuration.arguments, resources: resources?.path ?? "", scope: .current) }
        catch let refusal as EngineLaunchRefusal { notice(refusal.message); throw EngineError.invalidRequest }
        let strings = launch.arguments.map { strdup($0) }
        defer { strings.forEach { free($0) } }
        var arguments = strings + [nil]
        _ = launch.executable.withCString { command in arguments.withUnsafeMutableBufferPointer { execv(command, $0.baseAddress!) } }
        throw EngineError.disconnected
    }
}
