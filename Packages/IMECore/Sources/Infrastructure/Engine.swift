import Foundation
import Darwin
import Domain
import Application

public struct RomanComposer: CompositionEditing {
    private var value = RomanInput()
    private let table: () -> CompiledRomanTable
    public init(table: @escaping () -> CompiledRomanTable = { .standard }) { self.table = table }
    public var text: String { value.text }
    public var committedText: String { value.committedText }
    public var typedText: String { value.typedText }
    public func typedText(in range: Range<Int>) -> String? { value.typedText(in: range) }
    public func spelled(_ keys: String) -> String? { value.spelled(keys) }
    public var cursorUTF16: Int { value.cursorUTF16 }
    public mutating func insert(_ text: String) { value.use(table()); value.insert(text) }
    public mutating func load(_ text: String) { value.clear(); value.use(table()); value.load(text) }
    public mutating func deleteBackward() { value.deleteBackward() }
    public mutating func removeFirst(_ count: Int) { value.removeFirst(count) }
    public mutating func move(_ delta: Int) { value.move(delta) }
    public mutating func clear() { value.clear() }
}

struct WorkerRequest: Codable { var id: UInt64 = 0; let reading: String; let limit: Int; var written: Bool? = nil; var among: [String]? = nil; var timed: Bool? = nil }
struct WorkerResponse: Codable {
    /// How many characters of the reading a phrase covers, and its spelling.
    struct Phrase: Codable {
        let count: Int, surface: String
        init(from decoder: any Decoder) throws {
            var values = try decoder.unkeyedContainer()
            count = try values.decode(Int.self); surface = try values.decode(String.self)
        }
        func encode(to encoder: any Encoder) throws {
            var values = encoder.unkeyedContainer()
            try values.encode(count); try values.encode(surface)
        }
    }
    let surfaces: [String]
    var id: UInt64? = nil
    var cancelled: Bool? = nil
    var costs: [Double]? = nil
    /// Milliseconds spent on each stage, when the request asked for them.
    var timings: [String: Double]? = nil
    var phrases: [[Phrase]?]? = nil
    /// Phrases that do not add up to the candidate are ignored: they only help editing.
    func phrases(at index: Int, reading: String) -> [CandidateKey] {
        guard let phrases, phrases.indices.contains(index), let found = phrases[index], found.count > 1,
              found.allSatisfy({ $0.count > 0 && $0.count <= 256 && !$0.surface.isEmpty }) else { return [] }
        let scalars = Array(reading.unicodeScalars)
        guard found.reduce(0, { $0 + $1.count }) == scalars.count, found.map(\.surface).joined() == surfaces[index] else { return [] }
        var start = 0, result: [CandidateKey] = []
        for phrase in found {
            var text = String.UnicodeScalarView(); text.append(contentsOf: scalars[start..<(start + phrase.count)])
            guard let key = try? CandidateKey(reading: String(text), surface: phrase.surface) else { return [] }
            result.append(key); start += phrase.count
        }
        return result
    }
    var workerPeakResidentBytes: Int? = nil
}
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
public enum EngineError: Error, Equatable { case disconnected, invalidResponse, inputTooLong, invalidRequest, timedOut }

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
        do { _ = try await candidates(reading: "あ", limit: 1) }
        catch is CancellationError {}
        catch { preparationFailed = true }
    }
    public func candidates(reading: String, limit: Int) async throws -> [Domain.Candidate] {
        guard reading.count <= 256 else { throw EngineError.inputTooLong }
        guard !reading.isEmpty, (1...100).contains(limit) else { throw EngineError.invalidRequest }
        return try await exchange(WorkerRequest(reading: reading, limit: limit)) { try Self.candidates($0, reading: reading) }
    }
    /// The same, with the time that each stage of the engine took.
    public func timedCandidates(reading: String, limit: Int) async throws -> (candidates: [Domain.Candidate], stages: [String: Double]) {
        guard reading.count <= 256 else { throw EngineError.inputTooLong }
        guard !reading.isEmpty, (1...100).contains(limit) else { throw EngineError.invalidRequest }
        return try await exchange(WorkerRequest(reading: reading, limit: limit, timed: true)) { (try Self.candidates($0, reading: reading), $0.timings ?? [:]) }
    }
    /// For measuring what the engine uses.
    public var processIdentifier: Int32? { worker?.isRunning == true ? worker?.processIdentifier : nil }
    private static func candidates(_ response: WorkerResponse, reading: String) throws -> [Domain.Candidate] {
        try response.surfaces.enumerated().map { rank, surface in
                Domain.Candidate(key: try CandidateKey(reading: reading, surface: surface),
                                 span: TextSpan(count: reading.count), engineRank: rank,
                                 phrases: response.phrases(at: rank, reading: reading))
            }
    }
    public func readings(of text: String, limit: Int) async throws -> [String] {
        // The worker counts code points.
        guard text.unicodeScalars.count <= 100 else { throw EngineError.inputTooLong }
        guard !text.isEmpty, !text.contains("\0"), (1...100).contains(limit) else { throw EngineError.invalidRequest }
        return try await exchange(WorkerRequest(reading: text, limit: limit, written: true)) { $0.surfaces }
    }
    public func compare(_ readings: [String]) async throws -> [ReadingCost] {
        guard (2...160).contains(readings.count), readings.allSatisfy({ !$0.isEmpty && !$0.contains("\0") && $0.unicodeScalars.count <= 24 }) else { throw EngineError.invalidRequest }
        return try await exchange(WorkerRequest(reading: readings[0], limit: readings.count, among: Array(readings.dropFirst()))) { response in
            guard let costs = response.costs, costs.count == readings.count, response.surfaces.count == readings.count, costs.allSatisfy(\.isFinite) else { throw EngineError.invalidResponse }
            return zip(response.surfaces, costs).map { ReadingCost(surface: $0, cost: $1) }
        }
    }
    /// Cancelling the calling task gives up its request: before it is sent, that
    /// costs nothing. Later the worker is told, and its short answer is still
    /// awaited, so that the next request starts in step with it.
    private func exchange<Value>(_ request: WorkerRequest, _ value: (WorkerResponse) throws -> Value) async throws -> Value {
        try Task.checkCancellation()
        lastRequest += 1
        var request = request; request.id = lastRequest
        let id = lastRequest, input = input
        return try await withTaskCancellationHandler { try answer(to: request, value) } onCancel: { input.giveUp(id) }
    }
    private func answer<Value>(to request: WorkerRequest, _ value: (WorkerResponse) throws -> Value) throws -> Value {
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
                    guard let response = try? JSONDecoder().decode(WorkerResponse.self, from: line.dropFirst(prefix.count)),
                          response.surfaces.count <= request.limit, response.surfaces.allSatisfy({ !$0.isEmpty }) else { throw EngineError.invalidResponse }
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
    public static func runWorker() throws {
        struct Configuration: Decodable { let executable: String; let arguments: [String] }
        let configured = ProcessInfo.processInfo.environment["OREOREIME_ENGINE_CONFIG"].map { URL(fileURLWithPath: $0) }
        guard let url = configured ?? Bundle.main.resourceURL?.appendingPathComponent("EngineRuntime.json"),
              let data = try? Data(contentsOf: url),
              let configuration = try? JSONDecoder().decode(Configuration.self, from: data) else { throw EngineError.invalidRequest }
        func expanded(_ value: String) -> String {
            value.replacingOccurrences(of: "@RESOURCES@", with: Bundle.main.resourceURL?.path ?? "")
        }
        let executable = expanded(configuration.executable)
        let values = [executable] + configuration.arguments.map(expanded)
        guard executable.hasPrefix("/"), FileManager.default.isExecutableFile(atPath: executable),
              !values.contains(where: { $0.contains("\0") }) else { throw EngineError.invalidRequest }
        let strings = values.map { strdup($0) }
        defer { strings.forEach { free($0) } }
        var arguments = strings + [nil]
        _ = executable.withCString { command in arguments.withUnsafeMutableBufferPointer { execv(command, $0.baseAddress!) } }
        throw EngineError.disconnected
    }
}
