import Foundation

/// The files that the probe reads and writes, one JSON object a line. See
/// docs/apple-llm.md. A file of another version is refused, not guessed at.
public enum Contract {
    public static let version = 1
    /// What the model may be given at most. The app's own context is shorter (the
    /// phrase committed last, up to 20 characters: docs/context-learning.md).
    public static let maximumContextScalars = 64
    /// As the engine: WorkerRequest.candidates takes no longer reading.
    public static let maximumReadingScalars = 256
    public static let maximumCandidateScalars = 256
    /// Candidates that the model may choose among.
    public static let poolSizes: Set<Int> = [8, 16, 32]
    /// The prompt as characters: instructions and data together.
    public static let maximumPromptCharacters = 12_000
    /// `{"id": "c31"}` and a little more.
    public static let maximumResponseTokens = 16
}

/// Where a left context comes from. Nothing a person typed is ever read.
public enum ContextSource: String, Codable, Sendable {
    case none
    /// Made up for a test.
    case synthetic
    /// Text of a dataset whose licence allows it, such as the sentence before in the
    /// same document.
    case licensed
}

/// One input: a reading and what is known about it. `answers` is for the evaluation
/// only and is never given to the model.
public struct ProbeInput: Codable, Sendable, Equatable {
    public var version = Contract.version
    public var id: String
    public var reading: String
    public var context: String?
    public var contextSource: ContextSource = .none
    public var category: String?
    public var family: String?
    public var answers: [String] = []

    public init(id: String, reading: String, context: String? = nil, contextSource: ContextSource = .none,
                category: String? = nil, family: String? = nil, answers: [String] = []) {
        self.id = id; self.reading = reading; self.context = context; self.contextSource = contextSource
        self.category = category; self.family = family; self.answers = answers
    }
    enum CodingKeys: String, CodingKey {
        case version, id, reading, context, category, family, answers
        case contextSource = "context_source"
    }
}

/// A candidate as the engine ranked it. The id is what the model answers with.
public struct PoolCandidate: Codable, Sendable, Equatable {
    public var id: String
    public var surface: String
    /// From 0, as the engine answered.
    public var baseRank: Int
    /// How much the engine's validity judge doubts it, when the engine said.
    public var doubt: Double?

    public init(id: String, surface: String, baseRank: Int, doubt: Double? = nil) {
        self.id = id; self.surface = surface; self.baseRank = baseRank; self.doubt = doubt
    }
    enum CodingKeys: String, CodingKey { case id, surface, doubt; case baseRank = "base_rank" }
}

/// An input with the candidates that the engine gave for it, asked once so that
/// every way of reranking starts from the same pool.
public struct PoolRecord: Codable, Sendable, Equatable {
    public var version = Contract.version
    public var input: ProbeInput
    public var candidates: [PoolCandidate]
    /// Set by `Ambiguity`, before any model is asked.
    public var ambiguous: Bool
    public var engineMilliseconds: Double?
    public var error: ErrorClass?

    public init(input: ProbeInput, candidates: [PoolCandidate], ambiguous: Bool, engineMilliseconds: Double? = nil, error: ErrorClass? = nil) {
        self.input = input; self.candidates = candidates; self.ambiguous = ambiguous
        self.engineMilliseconds = engineMilliseconds; self.error = error
    }
    enum CodingKeys: String, CodingKey {
        case version, input, candidates, ambiguous, error
        case engineMilliseconds = "engine_milliseconds"
    }
}

/// What went wrong, if anything. Every one of these leaves the engine's order as it is.
public enum ErrorClass: String, Codable, Sendable, CaseIterable {
    /// No model: not this system, Apple Intelligence off, not downloaded, and so on.
    case unavailable
    case outOfSet = "out_of_set"
    case duplicate
    case malformed
    case refused
    case guardrail
    case empty
    case ambiguous
    case timeout
    case cancelled
    /// The reading, context, a candidate or the prompt is over its limit.
    case tooLong = "too_long"
    case engine
    case other
}

public enum Outcome: String, Codable, Sendable {
    /// The model named one of the candidates.
    case chosen
    /// The model said that it cannot tell.
    case abstained
    /// The model was not asked, or its answer was not used.
    case unchanged
}

/// How one run asks the model.
public struct ProbeMode: Codable, Sendable, Equatable {
    public enum Calls: String, Codable, Sendable { case all, ambiguous }
    public enum Order: String, Codable, Sendable { case base, reversed }
    public var k: Int
    public var context: Bool
    public var calls: Calls
    public var order: Order
    public var prewarm: Bool

    public init(k: Int, context: Bool = false, calls: Calls = .all, order: Order = .base, prewarm: Bool = false) {
        self.k = k; self.context = context; self.calls = calls; self.order = order; self.prewarm = prewarm
    }
}

public struct Timings: Codable, Sendable, Equatable {
    public var engine: Double?
    /// Making the prompt and checking the answer, in milliseconds.
    public var own: Double
    /// From asking the model to its answer.
    public var model: Double?
    public var total: Double
    /// The first request of this run.
    public var first: Bool

    public init(engine: Double? = nil, own: Double, model: Double? = nil, total: Double, first: Bool) {
        self.engine = engine; self.own = own; self.model = model; self.total = total; self.first = first
    }
}

/// One line of the result: the engine's list, and the list after the model.
public struct ProbeOutput: Codable, Sendable, Equatable {
    public var version = Contract.version
    public var id: String
    public var reading: String
    public var category: String?
    public var family: String?
    public var answers: [String]
    public var contextSource: ContextSource
    public var mode: ProbeMode
    public var ambiguous: Bool
    /// Whether the model was asked.
    public var called: Bool
    public var base: [String]
    public var reranked: [String]
    public var chosen: String?
    public var outcome: Outcome
    public var error: ErrorClass?
    public var promptCharacters: Int?
    public var milliseconds: Timings

    enum CodingKeys: String, CodingKey {
        case version, id, reading, category, family, answers, mode, ambiguous, called, base, reranked, chosen, outcome, error, milliseconds
        case contextSource = "context_source"
        case promptCharacters = "prompt_characters"
    }
}

public enum JSONLines {
    public static let encoder: JSONEncoder = {
        let encoder = JSONEncoder(); encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]; return encoder
    }()

    public static func line(_ value: some Encodable) throws -> Data {
        var data = try encoder.encode(value); data.append(10); return data
    }

    /// Every line, or the number of the first that is not of this version.
    public static func read<Value: Decodable>(_ type: Value.Type, from data: Data) throws -> [Value] {
        var values: [Value] = []
        for (number, line) in data.split(separator: 10, omittingEmptySubsequences: true).enumerated() {
            guard let object = try? JSONSerialization.jsonObject(with: line) as? [String: Any],
                  (object["version"] as? Int) == Contract.version,
                  let value = try? JSONDecoder().decode(Value.self, from: line) else {
                throw ProbeError.badLine(number + 1)
            }
            values.append(value)
        }
        return values
    }
}

public enum ProbeError: Error, Equatable, CustomStringConvertible {
    case badLine(Int)
    case usage(String)
    case engine(String)

    public var description: String {
        switch self {
        case .badLine(let number): "line \(number): not a record of version \(Contract.version)"
        case .usage(let text): text
        case .engine(let text): "engine: \(text)"
        }
    }
}
