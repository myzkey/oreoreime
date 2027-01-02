import Foundation
#if canImport(FoundationModels)
import FoundationModels
#endif

/// Apple's on-device model, `SystemLanguageModel.default`, and nothing else: no
/// Private Cloud Compute, no network, no other model. Without the framework, or
/// before macOS 26, it is never available and answers nothing.
public final class AppleChooser: CandidateChooser, @unchecked Sendable {
    private let lock = NSLock()
    /// A session loaded by `prewarm`, for the next request only.
    private var warmed: AnyObject?

    public init() {}

    public func availability() async -> ModelAvailability {
        #if canImport(FoundationModels)
        if #available(macOS 26, *) {
            let model = SystemLanguageModel.default
            switch model.availability {
            case .available:
                var description = ["use_case": "general", "guardrails": "default",
                                   "japanese": String(model.supportsLocale(Locale(identifier: "ja_JP")))]
                description["context_size"] = String(model.contextSize)
                description["variant"] = Self.variant(model)
                return .available(description: description.compactMapValues { $0 })
            case .unavailable(let reason): return .unavailable(String(describing: reason))
            }
        }
        return .unavailable("macOS 26 or later is needed")
        #else
        return .unavailable("built without FoundationModels")
        #endif
    }

    public func prewarm() async {
        #if canImport(FoundationModels)
        if #available(macOS 26, *) {
            let session = Self.session()
            session.prewarm(promptPrefix: nil)
            lock.withLock { warmed = session }
        }
        #endif
    }

    public func choose(_ prompt: Prompt) async throws -> String {
        #if canImport(FoundationModels)
        if #available(macOS 26, *) {
            guard case .available = SystemLanguageModel.default.availability else { throw ChooserError.unavailable }
            // A new session for every request: nothing of one input is kept for the next.
            let session = lock.withLock { () -> LanguageModelSession? in
                defer { warmed = nil }
                return warmed as? LanguageModelSession
            } ?? Self.session()
            let id = DynamicGenerationSchema(name: "CandidateId", anyOf: prompt.ids + [Prompt.abstain])
            let root = DynamicGenerationSchema(name: "Choice", properties: [
                .init(name: "id", description: "The id of one candidate, or none", schema: id)
            ])
            let schema = try GenerationSchema(root: root, dependencies: [])
            let options = GenerationOptions(samplingMode: .greedy, maximumResponseTokens: Contract.maximumResponseTokens)
            do {
                let response = try await session.respond(to: prompt.data, schema: schema, includeSchemaInPrompt: true, options: options)
                return response.content.jsonString
            } catch {
                throw Self.classified(error)
            }
        }
        #endif
        throw ChooserError.unavailable
    }

    #if canImport(FoundationModels)
    @available(macOS 26, *)
    private static func session() -> LanguageModelSession {
        LanguageModelSession(model: .default, instructions: Prompt.instructions)
    }

    @available(macOS 26, *)
    private static func variant(_ model: SystemLanguageModel) -> String? {
        if #available(macOS 27, *) { return model.variant.displayName }
        return nil
    }

    #endif

    /// By the name of the case, which stays the same across the versions of the
    /// framework where the types do not. The description alone is a message for
    /// people, such as "May contain unsafe content" for a guardrail.
    static func classified(_ error: any Error) -> any Error {
        if error is CancellationError { return error }
        let name = (Mirror(reflecting: error).children.first?.label ?? String(describing: error)).lowercased()
        if name.contains("refusal") { return ChooserError.refused }
        if name.contains("guardrail") { return ChooserError.guardrail }
        if name.contains("context") { return ChooserError.tooLong }
        if name.contains("unsupported") || name.contains("assetsunavailable") { return ChooserError.unsupported }
        return error
    }
}
