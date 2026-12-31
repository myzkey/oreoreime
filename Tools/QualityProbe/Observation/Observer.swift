import CoreGraphics
import Foundation
import Domain
import Application
import Infrastructure
import ProcessEngine
import Session

public protocol TraceableEngine: ConversionEngine {
    func trace(reading: String, limit: Int) async throws -> EngineTrace
}
extension EngineAdapter: TraceableEngine {}

/// Notes what the app asks the engine for, and what it answers.
private actor WatchedEngine: ConversionEngine {
    struct Call { let reading: String, limit: Int; var found: [Candidate] = [], error: String? }
    private let engine: any ConversionEngine
    private(set) var calls: [Call] = []
    init(_ engine: any ConversionEngine) { self.engine = engine }
    func forget() { calls = [] }
    func candidates(reading: String, limit: Int, privacy: RequestPrivacy) async throws -> [Candidate] {
        do {
            let found = try await engine.candidates(reading: reading, limit: limit, privacy: privacy)
            calls.append(Call(reading: reading, limit: limit, found: found)); return found
        } catch let error as CancellationError { throw error } catch {
            calls.append(Call(reading: reading, limit: limit, error: String(describing: error))); throw error
        }
    }
    func readings(of text: String, limit: Int, privacy: RequestPrivacy) async throws -> [String] { try await engine.readings(of: text, limit: limit, privacy: privacy) }
    func compare(_ readings: [String], privacy: RequestPrivacy) async throws -> [ReadingCost] { try await engine.compare(readings, privacy: privacy) }
}
/// No rules, words or history of anyone, and nothing is kept.
private actor NobodysStore: SessionPolicyStore {
    func snapshot() -> PolicySnapshot { PolicySnapshot() }
    func setRule(_ rule: CandidateRule) {}
    func removeRule(_ id: UUID) {}
    func undoRule() {}
    func recordConfirmation(_ key: CandidateKey, passedOver: [CandidateKey], pairs: [PhrasePair], application: String?, secure: Bool) {}
    func learns(from application: String?) -> Bool { false }
    func withdrawConfirmations(_ keys: [CandidateKey]) {}
}
@MainActor private final class Field: SessionClient {
    var applicationIdentifier: String? { "io.github.myzkey.oreoreime.quality-probe" }
    var secureInput: Bool { false }
    var caret: CGRect? { nil }
    func setMarkedText(_ text: String, cursorUTF16: Int) {}
    func insertText(_ text: String) {}
}
@MainActor private final class Panel: CandidatePresenting {
    var onChoose: ((Int) -> Void)?, onPage: ((Int) -> Void)?, onRule: ((Candidate.ID, RuleKind) -> Void)?, onUndo: (() -> Void)?
    private(set) var shown: [(suggesting: Bool, candidates: [Candidate])] = []
    private var suggesting = false
    func forget() { shown = [] }
    func setSuggestionMode(_ suggesting: Bool) { self.suggesting = suggesting }
    func setUndoAvailable(_ available: Bool) {}
    func show(candidates: [Candidate], selected: Int, reading: String, caret: CGRect?, message: String?) { shown.append((suggesting, candidates)) }
    func hide() {}
    func selectionMatches(_ index: Int) -> Bool { false }
    func selectLineIndex(_ line: Int) -> Int? { nil }
}

/// Puts made-up input through the parts that the app consists of and writes down
/// what comes out of each. Nothing is converted, ranked or left out here.
@MainActor public final class QualityObserver {
    public nonisolated static let limit = 100, firstPage = 8
    /// 2026-01-15, a Thursday, at noon in Japan: dates have to be the same each time.
    public nonisolated static let clock = LocalClock(now: { Date(timeIntervalSince1970: 1_768_446_000) }, timeZone: { TimeZone(secondsFromGMT: 9 * 3600)! })
    public nonisolated static let greeting = ProbeGreeting(protocol: ProbeProtocol.version, limit: limit, firstPage: firstPage, clock: "2026-01-15T12:00:00+09:00")
    private let engine: any TraceableEngine
    private let addresses: (any AddressLookup)?, loanwords: (any LoanwordLookup)?
    private let store = NobodysStore()
    public init(engine: any TraceableEngine, addresses: (any AddressLookup)? = nil, loanwords: (any LoanwordLookup)? = nil) {
        self.engine = engine; self.addresses = addresses; self.loanwords = loanwords
    }

    public func answer(_ request: ProbeRequest) async throws -> ProbeAnswer {
        var answer = ProbeAnswer(id: request.id)
        guard let typed = request.keys ?? request.reading, !typed.isEmpty, (request.keys == nil) != (request.reading == nil), typed.count <= 256, (1...Self.limit).contains(request.limit ?? Self.limit),
              !typed.unicodeScalars.contains(where: { $0.properties.generalCategory == .control }) else {
            answer.error = "either a reading or keys, of 1 to 256 characters, and a limit up to 100"; return answer
        }
        // As far as the keys are kana; the app suggests nothing for the rest.
        let keys = typed.map(String.init)
        var composer = RomanComposer(), settled = 0, reading = ""
        for (index, key) in keys.enumerated() {
            composer.insert(key)
            let letters = String(composer.text.reversed().prefix { $0.isASCII && $0.isLetter })
            if letters.isEmpty || letters == "n", let key = try? CandidateKey(reading: composer.committedText, surface: "x") { settled = index + 1; reading = key.reading }
        }
        answer.reading = reading; answer.unfinished = keys.dropFirst(settled).joined()
        guard settled > 0, let whole = try? CandidateKey(reading: composer.committedText, surface: "x").reading else { return answer }
        let modes = request.modes ?? ProbeMode.allCases, limit = request.limit ?? Self.limit
        var origins: [String: String] = [:]
        if modes.contains(.diagnostic) {
            do {
                let trace = try await engine.trace(reading: reading, limit: limit)
                origins = Dictionary(zip(trace.ranked, trace.origins), uniquingKeysWith: { first, _ in first })
                answer.stages = trace.milliseconds
                answer.observations.append(Observation(stage: .decoder, mode: .diagnostic, reading: reading, limit: limit, candidates: trace.decoder.map { ObservedCandidate(reading: reading, surface: $0, origin: "search") }, milliseconds: trace.milliseconds["search"]))
                answer.observations.append(Observation(stage: .ranked, mode: .diagnostic, reading: reading, limit: limit, candidates: zip(trace.ranked, trace.origins).map { ObservedCandidate(reading: reading, surface: $0, origin: $1) }, milliseconds: trace.milliseconds["worker"]))
            } catch let error as CancellationError { throw error } catch {
                for stage in [Stage.decoder, .ranked] { answer.observations.append(Observation(stage: stage, mode: .diagnostic, reading: reading, limit: limit, error: String(describing: error))) }
            }
        }
        if modes.contains(.suggestion) || modes.contains(.handover) {
            let run = Run(self, suggesting: true)
            let suggested = try await run.observe(.suggestion, reading: reading, origins: origins) { keys.prefix(settled).forEach(run.press) }
            if modes.contains(.suggestion) { answer.observations += suggested }
            if modes.contains(.handover) { answer.observations += try await run.observe(.handover, reading: whole, origins: origins) { keys.dropFirst(settled).forEach(run.press); run.convert() } }
            run.end()
        }
        if modes.contains(.conversion) {
            let run = Run(self, suggesting: false)
            answer.observations += try await run.observe(.conversion, reading: whole, origins: origins) { keys.forEach(run.press); run.convert() }
            run.end()
        }
        return answer
    }

    /// One field with a session of its own, as the app makes it.
    @MainActor private final class Run {
        private let owner: QualityObserver, engine: WatchedEngine
        private let field = Field(), panel = Panel()
        private let session: InputSession
        private var limit: Int?, asked = Set<String>()
        init(_ owner: QualityObserver, suggesting: Bool) {
            self.owner = owner; engine = WatchedEngine(owner.engine)
            // The pause before mistakes are looked for only spares work while typing.
            session = InputSession(composer: RomanComposer(), engine: engine, store: owner.store, presenter: panel, automaticSuggestionsEnabled: { suggesting }, liveDelay: .milliseconds(1),
                                   clock: QualityObserver.clock, addresses: owner.addresses, loanwords: owner.loanwords, correctsMistakes: { true })
            session.activate(field)
        }
        func press(_ text: String) { session.perform(.type(text), client: field) }
        func convert() { session.perform(.action(.convert), client: field) }
        func end() { session.perform(.action(.cancel), client: field); session.deactivate() }
        func observe(_ mode: ProbeMode, reading: String, origins: [String: String], _ action: () -> Void) async throws -> [Observation] {
            await engine.forget(); panel.forget()
            action(); await session.waitForIdle()
            try Task.checkCancellation()
            // Other readings are those on the way there.
            let calls = await engine.calls.filter { $0.reading == reading }
            asked.formUnion(calls.flatMap(\.found).map(\.key.surface))
            let found = asked
            func candidate(_ value: Candidate) -> ObservedCandidate {
                ObservedCandidate(reading: value.key.reading, surface: value.key.surface, origin: origin(value, reading: reading, found: found, origins: origins))
            }
            var seen = Set<Int>()
            var result = calls.filter { seen.insert($0.limit).inserted }.map { call in
                Observation(stage: .ranked, mode: mode, reading: reading, limit: call.limit, candidates: call.found.map(candidate), error: call.error)
            }
            // Taking over what is shown asks the engine for nothing.
            limit = calls.last?.limit ?? limit
            guard let limit else { return result }
            if let error = calls.last?.error { result.append(Observation(stage: .presented, mode: mode, reading: reading, limit: limit, error: error)); return result }
            let lists = panel.shown.filter { $0.suggesting == (mode == .suggestion) && !$0.candidates.isEmpty && $0.candidates.allSatisfy { $0.key.reading == reading } }.map(\.candidates)
            result.append(Observation(stage: .presented, mode: mode, reading: reading, limit: limit, candidates: (lists.first ?? []).map(candidate)))
            if let first = lists.first, let last = lists.last, last.map(\.key) != first.map(\.key) { result.append(Observation(stage: .corrected, mode: mode, reading: reading, limit: limit, candidates: last.map(candidate))) }
            return result
        }
        /// Says where a candidate comes from by asking the same sources again.
        private func origin(_ value: Candidate, reading: String, found: Set<String>, origins: [String: String]) -> String {
            let surface = value.key.surface
            if value.corrected != nil { return "correction" }
            if let known = origins[surface], found.contains(surface) { return known }
            if found.contains(surface) { return "engine" }
            if owner.loanwords?.spellings(reading: reading).contains(surface) == true { return "loanword" }
            if Calculation.result(of: reading) == surface { return "calculation" }
            if let digits = PostalCode.digits(of: reading), owner.addresses?.addresses(postalCode: digits).contains(surface) == true { return "address" }
            if DateConversion.candidates(for: reading, clock: QualityObserver.clock).contains(surface) { return "date" }
            if Kaomoji.candidates(for: reading).contains(surface) { return "kaomoji" }
            return surface.unicodeScalars.allSatisfy(\.isASCII) ? "typed" : "other"
        }
    }
}
