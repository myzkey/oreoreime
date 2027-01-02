import Foundation
import InputScenarios
import ProcessEngine

private struct ScenarioOutcome: Encodable {
    let id: String
    let passed: Bool
    /// The issue of a known failure, which has to fail as it says.
    let knownIssue: Int?
    let failures: [String]
}

/// The scenarios of the real engine, key by key (docs/input-scenarios.md). Only
/// the made-up text of the fixture is written out.
@MainActor func runScenarios(fixture: URL, output: URL) async throws -> Bool {
    let scenarios = try ScenarioFile.load(fixture).scenarios.filter { $0.engine == .real }
    guard !scenarios.isEmpty else { throw CocoaError(.fileReadCorruptFile) }
    let engine = try selectedEngine()
    var outcomes: [ScenarioOutcome] = []
    for scenario in scenarios {
        let failures = try await ScenarioRunner(scenario, engine: engine).run()
        let passed: Bool
        if let known = scenario.known {
            passed = failures.contains { $0.kind == known.failure }
        } else {
            passed = failures.isEmpty
        }
        let notes = failures.map(\.description) + (scenario.known != nil && failures.isEmpty ? ["passes now: take out its known failure"] : [])
        outcomes.append(ScenarioOutcome(id: scenario.id, passed: passed, knownIssue: scenario.known?.issue, failures: notes))
        print("\(passed ? "PASS" : "FAIL") \(scenario.id)\(scenario.known.map { " (known, #\($0.issue))" } ?? "")")
        for note in notes { print("  \(note)") }
    }
    await engine.shutdown()
    let encoder = JSONEncoder(); encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
    try encoder.encode(outcomes).write(to: output)
    return outcomes.allSatisfy(\.passed)
}
