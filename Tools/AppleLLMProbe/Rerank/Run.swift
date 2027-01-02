import Foundation

/// Reranks pools one after the other, in one way.
public struct Run: Sendable {
    public let reranker: Reranker
    public let mode: ProbeMode

    /// With `mode.prewarm`, how long before the request the model is loaded: about the
    /// time of typing a reading. Not counted in the timings.
    public let lead: Duration

    public init(reranker: Reranker, mode: ProbeMode, lead: Duration = .milliseconds(500)) throws {
        guard Contract.poolSizes.contains(mode.k) else { throw ProbeError.usage("k must be one of \(Contract.poolSizes.sorted())") }
        self.reranker = reranker; self.mode = mode; self.lead = lead
    }

    /// Whether the model can be asked at all. When it cannot, nothing is measured.
    public func check() async -> ModelAvailability { await reranker.chooser.availability() }

    public func rerank(_ record: PoolRecord, first: Bool) async -> ProbeOutput {
        var start = ContinuousClock.now
        let pool = Array(record.candidates.prefix(mode.k))
        let base = record.candidates.map(\.surface)
        let context = mode.context ? record.input.context : nil
        var output = ProbeOutput(id: record.input.id, reading: record.input.reading, category: record.input.category,
                                 family: record.input.family, answers: record.input.answers,
                                 contextSource: context == nil ? .none : record.input.contextSource, mode: mode,
                                 ambiguous: record.ambiguous, called: false, base: base, reranked: base, chosen: nil,
                                 outcome: .unchanged, error: record.error, promptCharacters: nil,
                                 milliseconds: Timings(engine: record.engineMilliseconds, own: 0, total: 0, first: first))
        let finish = { (output: inout ProbeOutput, model: Double?) in
            let total = Reranker.milliseconds(start.duration(to: .now))
            output.milliseconds.model = model; output.milliseconds.total = total
            output.milliseconds.own = max(0, total - (model ?? 0))
        }
        guard record.error == nil, pool.count > 1, !(mode.calls == .ambiguous && !record.ambiguous) else {
            finish(&output, nil); return output
        }
        let shown = mode.order == .base ? pool : pool.reversed()
        guard let prompt = Prompt(reading: record.input.reading, context: context, candidates: shown) else {
            output.error = .tooLong; finish(&output, nil); return output
        }
        if mode.prewarm {
            await reranker.chooser.prewarm()
            try? await Task.sleep(for: lead)
            start = ContinuousClock.now
        }
        output.called = true; output.promptCharacters = prompt.characters
        let answer = await reranker.ask(prompt)
        switch answer.decision {
        case .chosen(let id):
            output.outcome = .chosen; output.chosen = id
            let page = Reorder.apply(answer.decision, to: pool).map(\.surface)
            output.reranked = page + base.dropFirst(pool.count)
        case .abstained: output.outcome = .abstained
        case .failed(let error): output.error = error
        }
        finish(&output, answer.modelMilliseconds)
        return output
    }
}
