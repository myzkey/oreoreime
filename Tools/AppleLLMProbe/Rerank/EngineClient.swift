import Foundation

/// The engine's worker, asked through its public protocol (docs/rust-worker.md):
/// one JSON request a line on its input, answers prefixed with `OREOREIME:` on its
/// output. The same program and profile as `cargo xtask configure-engine` writes
/// into `EngineRuntime.json`; no dictionary or search of its own.
public final class EngineClient: @unchecked Sendable {
    private let process = Process()
    private let input: FileHandle
    private let lines = LineQueue()
    private var next: UInt64 = 0

    public let executable: URL
    public let arguments: [String]

    public init(runtime file: URL) throws {
        guard let object = try? JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: Any],
              let executable = object["executable"] as? String, let arguments = object["arguments"] as? [String],
              arguments.count == 3, arguments[0] == "worker", arguments[1] == "--configuration" else {
            throw ProbeError.engine("\(file.lastPathComponent) is not a configuration of the worker")
        }
        self.executable = URL(fileURLWithPath: executable); self.arguments = arguments
        let (toWorker, fromWorker) = (Pipe(), Pipe())
        process.executableURL = self.executable; process.arguments = arguments
        process.environment = ["PATH": "/usr/bin:/bin"]
        process.standardInput = toWorker; process.standardOutput = fromWorker
        process.standardError = FileHandle.nullDevice
        input = toWorker.fileHandleForWriting
        try process.run()
        let lines = lines, output = fromWorker.fileHandleForReading
        Thread.detachNewThread {
            var buffer = Data()
            while true {
                let chunk = output.availableData
                if chunk.isEmpty { lines.close(); return }
                buffer.append(chunk)
                while let end = buffer.firstIndex(of: 10) {
                    lines.push(Data(buffer[buffer.startIndex..<end])); buffer = Data(buffer[(end + 1)...])
                }
            }
        }
    }

    /// The worker's profile, for the record.
    public var configuration: URL { URL(fileURLWithPath: arguments[2]) }

    public struct Answer {
        public var surfaces: [String]
        public var doubts: [Double?]
        public var milliseconds: Double
        public var ranking: String?
    }

    /// The candidates as the app asks for them, and the validity judge's doubts from
    /// a traced request of the same reading. Nil doubts when the two lists differ.
    public func candidates(_ reading: String, limit: Int, timeout: TimeInterval = 20) throws -> Answer {
        let start = ContinuousClock.now
        let plain = try ask(["reading": reading, "limit": limit], timeout: timeout)
        let milliseconds = Reranker.milliseconds(start.duration(to: .now))
        let traced = try ask(["reading": reading, "limit": limit, "trace": true], timeout: timeout)
        guard let surfaces = plain["surfaces"] as? [String] else { throw ProbeError.engine("no surfaces") }
        var doubts: [Double?] = []
        if (traced["surfaces"] as? [String]) == surfaces, let found = traced["doubts"] as? [Any] {
            doubts = found.map { $0 as? Double }
        }
        return Answer(surfaces: surfaces, doubts: doubts, milliseconds: milliseconds, ranking: traced["ranking"] as? String)
    }

    private func ask(_ request: [String: Any], timeout: TimeInterval) throws -> [String: Any] {
        next += 1
        var request = request; request["id"] = next
        var data = try JSONSerialization.data(withJSONObject: request, options: [.sortedKeys]); data.append(10)
        try input.write(contentsOf: data)
        let deadline = Date().addingTimeInterval(timeout)
        while let line = lines.pop(until: deadline) {
            guard line.starts(with: Data("OREOREIME:".utf8)) else { continue }
            guard let answer = try? JSONSerialization.jsonObject(with: line.dropFirst(10)) as? [String: Any] else {
                throw ProbeError.engine("an answer that is not JSON")
            }
            if let id = answer["id"] as? Int, UInt64(id) != next { continue }
            return answer
        }
        throw ProbeError.engine("no answer in time")
    }

    public func close() {
        try? input.close()
        process.waitUntilExit()
    }
}

private final class LineQueue: @unchecked Sendable {
    private let condition = NSCondition()
    private var lines: [Data] = []
    private var closed = false

    func push(_ line: Data) { condition.withLock { lines.append(line); condition.signal() } }
    func close() { condition.withLock { closed = true; condition.broadcast() } }
    func pop(until deadline: Date) -> Data? {
        condition.withLock {
            while lines.isEmpty && !closed { if !condition.wait(until: deadline) { return nil } }
            return lines.isEmpty ? nil : lines.removeFirst()
        }
    }
}
