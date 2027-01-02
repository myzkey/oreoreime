import Foundation

/// Everyday input written down as keys and what should be seen after them
/// (docs/input-scenarios.md). Every text in a scenario is made up.
public struct ScenarioFile: Decodable, Sendable {
    public let format: Int
    public let scenarios: [Scenario]

    public static func load(_ url: URL) throws -> ScenarioFile { try load(data: Data(contentsOf: url)) }
    public static func load(data: Data) throws -> ScenarioFile {
        let file = try JSONDecoder().decode(ScenarioFile.self, from: data)
        guard file.format == 1 else { throw ScenarioError.invalid("format \(file.format) is not known") }
        var seen = Set<String>()
        for scenario in file.scenarios {
            guard seen.insert(scenario.id).inserted else { throw ScenarioError.invalid("\(scenario.id) is there twice") }
            try scenario.validate()
        }
        return file
    }
}

public enum ScenarioError: Error, CustomStringConvertible {
    case invalid(String)
    public var description: String { switch self { case .invalid(let reason): "invalid scenario: \(reason)" } }
}

public struct Scenario: Decodable, Sendable {
    public enum Engine: String, Decodable, Sendable {
        /// Answers from `words`; fast, and run by `swift test`.
        case mock
        /// The engine that the app uses, run by `EngineContractTests --scenarios`.
        case real
    }
    public let id: String
    /// The everyday flows it is about, from `Scenario.areas`.
    public let covers: [String]
    public let summary: String
    public let engine: Engine
    public let settings: ScenarioSettings
    /// For the mock engine: a reading and its spellings, best first. 「/」 divides a
    /// reading and its spellings into phrases; a reading not listed is given back as it is.
    public let words: [String: [String]]
    /// For the mock engine: how a written text may be read, for reconversion.
    public let readings: [String: [String]]
    public let steps: [ScenarioStep]
    /// Something the input method does not do yet. The scenario has to fail this
    /// way: when it passes, `known` is taken out.
    public let known: KnownFailure?
    /// A line of the documentation that says what the scenario shows.
    public let documented: DocumentedExample?

    enum CodingKeys: String, CodingKey { case id, covers, summary, engine, settings, words, readings, steps, known, documented }
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        covers = try c.decode([String].self, forKey: .covers)
        summary = try c.decode(String.self, forKey: .summary)
        engine = try c.decodeIfPresent(Engine.self, forKey: .engine) ?? .mock
        settings = try c.decodeIfPresent(ScenarioSettings.self, forKey: .settings) ?? ScenarioSettings()
        words = try c.decodeIfPresent([String: [String]].self, forKey: .words) ?? [:]
        readings = try c.decodeIfPresent([String: [String]].self, forKey: .readings) ?? [:]
        steps = try c.decode([ScenarioStep].self, forKey: .steps)
        known = try c.decodeIfPresent(KnownFailure.self, forKey: .known)
        documented = try c.decodeIfPresent(DocumentedExample.self, forKey: .documented)
    }

    /// What a scenario may be about; the fixture has to cover each of them.
    public static let areas: Set<String> = [
        "short", "long", "mixed-english", "delete-while-editing", "candidate-selection", "partial-commit",
        "segment-resize", "reconversion", "fast-typing", "async-order", "app-switch", "protected-input",
        "private-input", "live-conversion", "numbers", "snippets", "undo", "mode-switch", "symbols", "calculation"
    ]

    func validate() throws {
        guard !id.isEmpty, !summary.isEmpty, !steps.isEmpty else { throw ScenarioError.invalid("\(id) needs an id, a summary and steps") }
        guard !covers.isEmpty, covers.allSatisfy(Self.areas.contains) else { throw ScenarioError.invalid("\(id) covers \(covers), not from Scenario.areas") }
        guard engine == .mock || (words.isEmpty && readings.isEmpty) else { throw ScenarioError.invalid("\(id) gives words to the real engine") }
        if let known, known.issue <= 0 || known.reason.isEmpty { throw ScenarioError.invalid("\(id) says it is known without an issue and a reason") }
        for (index, step) in steps.enumerated() {
            guard step.actionCount <= 1, step.actionCount == 1 || step.expect != nil else {
                throw ScenarioError.invalid("\(id) step \(index + 1) has to do one thing or expect something")
            }
            if let keys = step.keys { for name in keys.split(separator: " ") where ScenarioKeys.key(String(name)) == nil {
                throw ScenarioError.invalid("\(id) step \(index + 1): key \(name) is not known")
            } }
        }
    }
}

public struct ScenarioSettings: Decodable, Sendable {
    public var live = "off"
    public var suggestions = false
    public var secure = false
    public var privateInput = false
    public var application = "test.editor"
    /// What is in the field before the first key, and the selection in it.
    public var text = ""
    public var selection: [Int]?
    public var snippets: [ScenarioSnippet] = []

    init() {}
    enum CodingKeys: String, CodingKey { case live, suggestions, secure, privateInput = "private", application, text, selection, snippets }
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        live = try c.decodeIfPresent(String.self, forKey: .live) ?? "off"
        guard ["off", "learned", "always"].contains(live) else { throw ScenarioError.invalid("live \(live) is not off, learned or always") }
        suggestions = try c.decodeIfPresent(Bool.self, forKey: .suggestions) ?? false
        secure = try c.decodeIfPresent(Bool.self, forKey: .secure) ?? false
        privateInput = try c.decodeIfPresent(Bool.self, forKey: .privateInput) ?? false
        application = try c.decodeIfPresent(String.self, forKey: .application) ?? "test.editor"
        text = try c.decodeIfPresent(String.self, forKey: .text) ?? ""
        selection = try c.decodeIfPresent([Int].self, forKey: .selection)
        snippets = try c.decodeIfPresent([ScenarioSnippet].self, forKey: .snippets) ?? []
    }
}

public struct ScenarioSnippet: Decodable, Sendable {
    public let name: String
    public let command: String?
    public let text: String
}

public struct KnownFailure: Decodable, Sendable {
    public let issue: Int
    /// The kind of difference that is expected, a `FailureKind`.
    public let failure: FailureKind
    public let reason: String
}

public struct DocumentedExample: Decodable, Sendable {
    /// From the top of the repository.
    public let file: String
    /// Text that has to stay in that file word for word.
    public let quote: String
}

/// One thing done, then what should be seen. Keys of one step follow each other
/// without a pause, like fast typing; the step ends when the work they started is done.
public struct ScenarioStep: Decodable, Sendable {
    /// Characters typed one by one; an upper-case letter is typed with Shift.
    public let type: String?
    /// Key names divided by spaces, as `ScenarioKeys` knows them: `space`, `shift+left`.
    public let keys: String?
    /// Moves the selection down to the candidate with this spelling.
    public let choose: String?
    /// Leaves the field for a new field of this application.
    public let app: String?
    /// The field becomes protected, or no longer.
    public let secure: Bool?
    /// Private input is turned on or off.
    public let privateInput: Bool?
    /// The engine keeps its answers until they are released, or stops keeping them.
    public let hold: Bool?
    /// Waits until the engine has been asked for this reading.
    public let awaitCalls: String?
    /// Answers what was held for this reading, and whatever is asked for it later.
    public let release: String?
    public let expect: ScenarioExpectation?

    enum CodingKeys: String, CodingKey { case type, keys, choose, app, secure, privateInput = "private", hold, awaitCalls = "asked", release, expect }

    var actionCount: Int {
        [type != nil, keys != nil, choose != nil, app != nil, secure != nil, privateInput != nil, hold != nil, awaitCalls != nil, release != nil].filter { $0 }.count
    }
}

/// What the application and the candidate window show after a step. Only what is
/// given is compared.
public struct ScenarioExpectation: Decodable, Sendable {
    /// The text being composed, as the application shows it; "" when there is none.
    public let marked: String?
    /// Its phrases; the one being corrected in 「[ ]」.
    public let phrases: [String]?
    /// Whether the candidate window is shown.
    public let panel: Bool?
    /// The first candidates shown, in order.
    public let candidates: [String]?
    public let includes: [String]?
    public let excludes: [String]?
    /// The selected candidate, from 0.
    public let selected: Int?
    /// Everything put into applications until now, in order.
    public let committed: [String]?
    /// The whole text of the current field.
    public let text: String?
    /// The readings that the engine was asked for until now.
    public let calls: [String]?
    /// How many confirmations were learned until now.
    public let learned: Int?
    /// `hiragana` or `alphabetic`, as the menu bar shows it.
    public let mode: String?
    public let direct: Bool?
    public let latin: Bool?
    public let privateInput: Bool?
    /// Whether the input method used the last key, or left it to the application.
    public let handled: Bool?

    enum CodingKeys: String, CodingKey {
        case marked, phrases, panel, candidates, includes, excludes, selected, committed, text, calls, learned, mode, direct, latin, privateInput = "private", handled
    }
}

/// Why a scenario did not give what it expected.
public enum FailureKind: String, Codable, Sendable, CaseIterable {
    /// The text being composed, or its phrases.
    case composition
    /// The candidate window or what is in it.
    case candidates
    /// What was put into the application.
    case commit
    /// What the engine was asked.
    case engine
    case learning
    case mode
    /// Whether a key was used or left to the application.
    case key
    /// Something waited for did not happen in time.
    case timing
    /// The scenario cannot be carried out as written.
    case scenario
}

public struct ScenarioFailure: Sendable, CustomStringConvertible {
    public let step: Int
    public let kind: FailureKind
    public let field: String
    public let expected: String
    public let actual: String
    public var description: String { "step \(step) [\(kind.rawValue)] \(field): expected \(expected), got \(actual)" }
}
