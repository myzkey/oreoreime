import Foundation

/// Whether a model can be asked here, and what is known of it.
public enum ModelAvailability: Equatable, Sendable {
    case available(description: [String: String])
    /// Why not: an unsupported system or Mac, Apple Intelligence off, the model not
    /// ready, or a build without the framework.
    case unavailable(String)
}

/// What a chooser may throw. Anything else is `other`.
public enum ChooserError: Error, Equatable, Sendable {
    case refused, guardrail, tooLong, unavailable, unsupported
}

/// A model that answers with the id of a candidate. The one in use is Apple's
/// on-device model; tests use made-up ones.
public protocol CandidateChooser: Sendable {
    func availability() async -> ModelAvailability
    /// The answer as the model wrote it, for `Decision.of` to check.
    func choose(_ prompt: Prompt) async throws -> String
    /// Loads the model ahead of a request, with the instructions as the prefix.
    func prewarm() async
}

public struct Limits: Sendable {
    public var timeout: Duration
    public init(timeout: Duration = .milliseconds(2_000)) { self.timeout = timeout }
}

/// One question to the model, with its deadline. A model that does not stop when it
/// is cancelled is not waited for.
public struct Reranker: Sendable {
    public let chooser: any CandidateChooser
    public let limits: Limits

    public init(chooser: any CandidateChooser, limits: Limits = Limits()) { self.chooser = chooser; self.limits = limits }

    public struct Answer: Sendable, Equatable {
        public var decision: Decision
        public var modelMilliseconds: Double?
    }

    public func ask(_ prompt: Prompt) async -> Answer {
        let chooser = chooser, start = ContinuousClock.now
        let result = await Race.first(within: limits.timeout) { try await chooser.choose(prompt) }
        let elapsed = Self.milliseconds(start.duration(to: .now))
        switch result {
        case .value(let text): return Answer(decision: Decision.of(answer: text, ids: prompt.ids), modelMilliseconds: elapsed)
        case .timedOut: return Answer(decision: .failed(.timeout), modelMilliseconds: elapsed)
        case .cancelled: return Answer(decision: .failed(.cancelled), modelMilliseconds: elapsed)
        case .failed(let error): return Answer(decision: .failed(Self.classify(error)), modelMilliseconds: elapsed)
        }
    }

    public static func classify(_ error: any Error) -> ErrorClass {
        if error is CancellationError { return .cancelled }
        switch error as? ChooserError {
        case .refused: return .refused
        case .guardrail: return .guardrail
        case .tooLong: return .tooLong
        case .unavailable, .unsupported: return .unavailable
        case nil: return .other
        }
    }

    public static func milliseconds(_ duration: Duration) -> Double {
        let parts = duration.components
        return Double(parts.seconds) * 1_000 + Double(parts.attoseconds) / 1e15
    }
}

/// The first of an answer, the deadline or the caller's cancellation.
enum Race {
    enum Result<Value: Sendable>: Sendable {
        case value(Value), failed(any Error), timedOut, cancelled
    }

    private final class Once<Value: Sendable>: @unchecked Sendable {
        private let lock = NSLock()
        private var continuation: CheckedContinuation<Result<Value>, Never>?
        private var early: Result<Value>?
        func wait(_ continuation: CheckedContinuation<Result<Value>, Never>) {
            lock.withLock {
                if let early { continuation.resume(returning: early) } else { self.continuation = continuation }
            }
        }
        func finish(_ result: Result<Value>) {
            lock.withLock {
                if let continuation { continuation.resume(returning: result); self.continuation = nil; early = .cancelled }
                else if early == nil { early = result }
            }
        }
    }

    static func first<Value: Sendable>(within timeout: Duration, _ work: @escaping @Sendable () async throws -> Value) async -> Result<Value> {
        if Task.isCancelled { return .cancelled }
        let once = Once<Value>()
        let worker = Task {
            do { once.finish(.value(try await work())) } catch { once.finish(Task.isCancelled ? .cancelled : .failed(error)) }
        }
        let timer = Task {
            try? await Task.sleep(for: timeout)
            if !Task.isCancelled { once.finish(.timedOut) }
        }
        let result = await withTaskCancellationHandler {
            await withCheckedContinuation { once.wait($0) }
        } onCancel: { once.finish(.cancelled) }
        worker.cancel(); timer.cancel()
        return result
    }
}
