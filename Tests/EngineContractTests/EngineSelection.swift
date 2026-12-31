import Application
import Domain
import Infrastructure
import ProcessEngine

func selectedEngine() throws -> EngineAdapter { EngineAdapter() }

/// Everything asked here is made up.
extension ConversionEngine {
    func candidates(reading: String, limit: Int) async throws -> [Candidate] { try await candidates(reading: reading, limit: limit, privacy: .ordinary) }
    func readings(of text: String, limit: Int) async throws -> [String] { try await readings(of: text, limit: limit, privacy: .ordinary) }
}
