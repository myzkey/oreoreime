import Foundation
import Testing
import InputScenarios

/// Everyday input, key by key, with the engine of each scenario's words
/// (docs/input-scenarios.md). The scenarios of the real engine are run by
/// `EngineContractTests --scenarios`; here they are only read.
@MainActor @Suite("日常入力のシナリオ", .timeLimit(.minutes(1))) struct InputScenarioTests {
    nonisolated static let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    nonisolated static let fixture = root.appendingPathComponent("Tests/Fixtures/input-scenarios.json")
    nonisolated static let file = Result { try ScenarioFile.load(fixture) }
    nonisolated static var mock: [Scenario] { ((try? file.get())?.scenarios ?? []).filter { $0.engine == .mock } }
    nonisolated static var ids: [String] { mock.map(\.id) }

    @Test func theFixtureIsReadAndCoversEveryArea() throws {
        let scenarios = try Self.file.get().scenarios
        #expect(Set(scenarios.flatMap(\.covers)) == Scenario.areas)
        #expect(scenarios.contains { $0.engine == .real })
        #expect(scenarios.contains { $0.known != nil && $0.engine == .mock })
    }

    /// A scenario that is known to fail has to fail the way it says; when it
    /// passes, it is no longer known to fail and the fixture has to say so.
    @Test(arguments: ids) func scenario(_ id: String) async throws {
        let scenario = try #require(Self.mock.first { $0.id == id })
        let failures = try await ScenarioRunner(scenario).run()
        if let known = scenario.known {
            #expect(!failures.isEmpty, "\(id) passes now: take out its known failure (#\(known.issue))")
            #expect(failures.isEmpty || failures.contains { $0.kind == known.failure },
                    "\(id) fails differently from #\(known.issue): \(failures.map(\.description))")
        } else {
            #expect(failures.isEmpty, "\(id): \(failures.map(\.description).joined(separator: "; "))")
        }
    }

    /// What a scenario expects is really compared: changing a commit it expects
    /// makes it fail as a commit, as a regression would.
    @Test func aChangedExpectationIsFound() async throws {
        let json = try String(contentsOf: Self.fixture, encoding: .utf8)
        var checked = 0
        for scenario in Self.mock where scenario.known == nil {
            guard let last = scenario.steps.last(where: { $0.expect?.committed?.isEmpty == false })?.expect?.committed?.last else { continue }
            // The last expectation of that commit, with something added to it.
            let broken = try ScenarioFile.load(data: Data(Self.replacing(last, in: json, of: scenario.id).utf8)).scenarios.first { $0.id == scenario.id }
            let failures = try await ScenarioRunner(#require(broken)).run()
            #expect(failures.contains { $0.kind == .commit }, "\(scenario.id) did not notice a changed commit")
            checked += 1
        }
        #expect(checked >= 10)
    }

    /// An input method that left keys out would be found too.
    @Test func aBrokenSessionIsFound() async throws {
        let scenario = try #require(Self.mock.first { $0.id == "conversion-word" })
        let runner = try ScenarioRunner(scenario, dropping: { $0.text == "k" })
        let failures = await runner.run()
        #expect(failures.contains { $0.kind == .composition || $0.kind == .commit })
    }

    @Test func documentedExamplesAreStillDocumented() throws {
        for scenario in try Self.file.get().scenarios {
            guard let example = scenario.documented else { continue }
            let text = try String(contentsOf: Self.root.appendingPathComponent(example.file), encoding: .utf8)
            #expect(text.contains(example.quote), "\(scenario.id): \(example.file) no longer says \(example.quote)")
        }
    }

    @Test func keysAreNamedAsOnTheKeyboard() throws {
        #expect(ScenarioKeys.key("shift+left").map { [$0.code, UInt16($0.modifiers.rawValue)] } == [123, 8])
        #expect(ScenarioKeys.key("control+shift+r")?.text == "\u{12}")
        #expect(ScenarioKeys.key("A")?.modifiers == .shift)
        #expect(ScenarioKeys.key("hyper+a") == nil && ScenarioKeys.key("spacebar") == nil)
        #expect(throws: ScenarioError.self) { try ScenarioFile.load(data: Data(#"{"format":1,"scenarios":[{"id":"x","covers":["short"],"summary":"s","steps":[{"keys":"spacebar"}]}]}"#.utf8)) }
        #expect(throws: ScenarioError.self) { try ScenarioFile.load(data: Data(#"{"format":1,"scenarios":[{"id":"x","covers":["nothing"],"summary":"s","steps":[{"type":"a"}]}]}"#.utf8)) }
    }

    /// The expectation of one scenario's last commit, changed in the JSON text.
    private static func replacing(_ commit: String, in json: String, of id: String) throws -> String {
        let start = try #require(json.range(of: "\"id\": \"\(id)\""))
        let end = json.range(of: "\"id\": \"", range: start.upperBound..<json.endIndex)?.lowerBound ?? json.endIndex
        let encoder = JSONEncoder(); encoder.outputFormatting = .withoutEscapingSlashes
        let quoted = try String(decoding: encoder.encode(commit), as: UTF8.self)
        let part = String(json[start.lowerBound..<end])
        let last = try #require(part.range(of: quoted, options: .backwards))
        return json.replacingCharacters(in: start.lowerBound..<end, with: part.replacingCharacters(in: last, with: quoted.dropLast() + "✗\""))
    }
}
