import Foundation
import Testing
import Domain
import Application
import ProcessEngine
@testable import Session

/// What a failure report was given, and the one line a log would keep of it.
private final class Reports: @unchecked Sendable {
    private let lock = NSLock()
    private var value: [(stage: FailureStage, error: any Error)] = []
    var stages: [FailureStage] { lock.withLock { value.map(\.stage) } }
    var lines: [String] { lock.withLock { value.map { FailureReport.line($0.stage, $0.error) } } }
    var errors: [any Error] { lock.withLock { value.map(\.error) } }
    var reporter: FailureReporter { { [self] stage, error in lock.withLock { value.append((stage, error)) } } }
}

/// An error that carries what was typed, as an engine's or a database's may.
private struct TextError: Error, CustomStringConvertible, LocalizedError {
    let text: String
    var description: String { "failed on \(text)" }
    var errorDescription: String? { description }
}

private actor TextFailingEngine: ConversionEngine {
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) throws -> [Candidate] { throw TextError(text: reading) }
}

private let typed = "soshiki", reading = "そしき"
private func leaks(_ line: String) -> Bool { line.contains(typed) || line.contains(reading) || line.contains("候補") }

@Suite("失敗の報告") @MainActor struct FailureReportTests {
    @Test func lineNamesOnlyTheStageAndTheType() {
        let line = FailureReport.line(.conversion, TextError(text: reading))
        #expect(line.hasPrefix("stage=conversion error=") && line.hasSuffix("TextError") && !leaks(line))
        #expect(Set(FailureStage.allCases.map(\.rawValue)).count == FailureStage.allCases.count)
    }

    @Test func aFailedConversionIsReportedWithoutTheReading() async throws {
        let reports = Reports()
        let h = try SessionFixture(engine: TextFailingEngine(), report: reports.reporter)
        await h.convert(typed)
        // What the user sees is as before.
        #expect(h.session.message == "変換できません。Enterで読みを確定")
        #expect(reports.stages.contains(.conversion))
        // The error itself holds the reading; what is written of it does not.
        #expect(reports.errors.contains { String(describing: $0).contains(reading) })
        #expect(!reports.lines.contains(where: leaks))
    }

    @Test func aLostConfirmationIsReportedWithoutTheWord() async throws {
        let reports = Reports()
        let h = try SessionFixture(report: reports.reporter); await h.store.configure(failLearning: true)
        await h.convert(typed); h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補1"])
        #expect(reports.stages == [.learningRecord])
        #expect(!reports.lines.contains(where: leaks))
    }

    @Test func nothingIsReportedWhenAllGoesWell() async throws {
        let reports = Reports()
        let h = try SessionFixture(report: reports.reporter)
        await h.convert(typed); h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["候補1"] && reports.stages.isEmpty)
    }

    @Test func anEngineThatDoesNotStartIsReportedOnce() async {
        let reports = Reports()
        let engine = EngineAdapter(executable: URL(fileURLWithPath: "/nonexistent/oreoreime-test-worker"), report: reports.reporter)
        await engine.prepare(); await engine.prepare()
        #expect(reports.stages == [.enginePreparation])
        #expect(!reports.lines.contains { $0.contains("/nonexistent") || $0.contains("あ") })
    }
}
