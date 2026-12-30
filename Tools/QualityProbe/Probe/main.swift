import Foundation
import Domain
import Infrastructure
import ProcessEngine
import QualityObservation

/// Reads requests as JSON lines and answers each with one line, in order.
/// {"cancel": "<id>"} gives one up. Ends with its input.
private struct Cancellation: Decodable { let cancel: String }
@MainActor private final class Requests {
    var givenUp = Set<String>(), current: (id: String, task: Task<ProbeAnswer, any Error>)?
    func giveUp(_ id: String) { givenUp.insert(id); if current?.id == id { current?.task.cancel() } }
}
@MainActor private func run() async -> Int32 {
    func value(_ flag: String) -> String? { CommandLine.arguments.firstIndex(of: flag).flatMap { CommandLine.arguments.indices.contains($0 + 1) ? CommandLine.arguments[$0 + 1] : nil } }
    let encoder = JSONEncoder(); encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
    func write(_ value: some Encodable) -> Bool {
        guard var line = try? encoder.encode(value) else { return false }
        line.append(10)
        return (try? FileHandle.standardOutput.write(contentsOf: line)) != nil
    }
    let data = value("--data").map { URL(fileURLWithPath: $0) }, timeout = value("--timeout").flatMap(TimeInterval.init) ?? 20
    guard timeout.isFinite, timeout > 0, let data, let addresses = PostalCodeTable(url: data.appendingPathComponent("postal-codes.tsv")), let loanwords = LoanwordTable(url: data.appendingPathComponent("loanwords.tsv")) else {
        FileHandle.standardError.write(Data("Usage: QualityProbe --data <Data directory> [--timeout <seconds>] [--recorded <file>]\n".utf8)); return 2
    }
    signal(SIGPIPE, SIG_IGN)
    let adapter = EngineAdapter(responseTimeout: timeout), engine: any TraceableEngine
    if CommandLine.arguments.contains("--recorded") {
        // Never the real engine instead: that would look like a check of what was recorded.
        guard let file = value("--recorded"), let recorded = RecordedEngine(url: URL(fileURLWithPath: file)) else {
            FileHandle.standardError.write(Data("QualityProbe: no recorded answers\n".utf8)); return 2
        }
        engine = recorded
    } else { engine = adapter }
    let observer = QualityObserver(engine: engine, addresses: addresses, loanwords: loanwords), requests = Requests()
    let (lines, input) = AsyncStream.makeStream(of: Data.self)
    // Reading goes on while a request is answered, so that it can be given up.
    Thread.detachNewThread {
        while let line = readLine() {
            let data = Data(line.utf8)
            if let cancellation = try? JSONDecoder().decode(Cancellation.self, from: data) { Task { @MainActor in requests.giveUp(cancellation.cancel) } }
            else { input.yield(data) }
        }
        input.finish()
    }
    guard write(QualityObserver.greeting) else { return 1 }
    var status: Int32 = 0
    for await line in lines {
        guard let request = try? JSONDecoder().decode(ProbeRequest.self, from: line) else {
            // Without an id, nobody would know what was not answered.
            FileHandle.standardError.write(Data("QualityProbe: not a request\n".utf8)); status = 1; break
        }
        var answer = ProbeAnswer(id: request.id)
        if requests.givenUp.contains(request.id) { answer.error = "cancelled" }
        else {
            let task = Task { try await observer.answer(request) }
            requests.current = (request.id, task)
            do { answer = try await task.value } catch { answer.error = error is CancellationError ? "cancelled" : String(describing: error) }
            requests.current = nil
        }
        requests.givenUp.remove(request.id)
        guard write(answer) else { status = 1; break }
    }
    await adapter.shutdown()
    return status
}

if CommandLine.arguments.contains("--engine-worker") { try EngineAdapter.runWorker() }
exit(await run())
