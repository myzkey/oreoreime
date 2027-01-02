import Foundation
import AppleLLMRerank

// AppleLLMProbe: reranks the engine's candidates with Apple's on-device model, for
// measuring only (docs/apple-llm.md). Reads and writes made-up or licensed
// development data; nothing a person typed.

let usage = """
    usage: AppleLLMProbe availability
           AppleLLMProbe sample --dataset FILE (--per-category N | --ids FILE) [--context-only] [--count N] [--salt TEXT] --output FILE
           AppleLLMProbe pools --runtime EngineRuntime.json --input FILE --output FILE
           AppleLLMProbe rerank --pools FILE --k 8|16|32 [--context] [--calls all|ambiguous] [--order base|reversed]
                                [--prewarm] [--timeout-ms N] [--first N] --output FILE
    """

/// Measured nothing: not the same as having measured.
let skipped: Int32 = 2

struct Arguments {
    var words: [String]
    func value(_ name: String) -> String? {
        guard let at = words.firstIndex(of: name), at + 1 < words.count else { return nil }
        return words[at + 1]
    }
    func has(_ name: String) -> Bool { words.contains(name) }
    func need(_ name: String) throws -> String {
        guard let value = value(name) else { throw ProbeError.usage("\(name) is needed\n\(usage)") }
        return value
    }
    func number(_ name: String, _ fallback: Int) throws -> Int {
        guard let text = value(name) else { return fallback }
        guard let value = Int(text), value > 0 else { throw ProbeError.usage("\(name): a positive number") }
        return value
    }
}

func write(_ data: Data, to path: String) throws {
    let url = URL(fileURLWithPath: path)
    guard !FileManager.default.fileExists(atPath: url.path) else { throw ProbeError.usage("\(path) is there already; nothing is overwritten") }
    try data.write(to: url)
}

func system() -> [String: String] {
    func said(_ program: String, _ words: [String]) -> String {
        let process = Process(), pipe = Pipe()
        process.executableURL = URL(fileURLWithPath: program); process.arguments = words; process.standardOutput = pipe
        guard (try? process.run()) != nil else { return "" }
        process.waitUntilExit()
        return String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
    }
    var found = ["product_version": said("/usr/bin/sw_vers", ["-productVersion"]), "build": said("/usr/bin/sw_vers", ["-buildVersion"]),
                 "processor": said("/usr/sbin/sysctl", ["-n", "machdep.cpu.brand_string"]),
                 "memory_bytes": said("/usr/sbin/sysctl", ["-n", "hw.memsize"]), "model": said("/usr/sbin/sysctl", ["-n", "hw.model"])]
    #if canImport(FoundationModels)
    found["foundation_models"] = "importable"
    #else
    found["foundation_models"] = "not importable"
    #endif
    return found
}

func availability(_ chooser: AppleChooser) async -> [String: Any] {
    var found: [String: Any] = system()
    switch await chooser.availability() {
    case .available(let description): found["available"] = true; found["model"] = description
    case .unavailable(let reason): found["available"] = false; found["reason"] = reason
    }
    return found
}

func json(_ value: Any) throws -> Data {
    var data = try JSONSerialization.data(withJSONObject: value, options: [.sortedKeys, .prettyPrinted, .withoutEscapingSlashes]); data.append(10)
    return data
}

let arguments = Arguments(words: Array(CommandLine.arguments.dropFirst()))
do {
    switch arguments.words.first {
    case "availability":
        let found = await availability(AppleChooser())
        FileHandle.standardOutput.write(try json(found))
        if found["available"] as? Bool != true { exit(skipped) }

    case "sample":
        let rows = try JSONDecoder().decode([Sample.Row].self, from: Data(contentsOf: URL(fileURLWithPath: try arguments.need("--dataset"))))
        let ids = try arguments.value("--ids").map {
            try String(contentsOfFile: $0, encoding: .utf8).split(whereSeparator: \.isNewline).map(String.init)
        }
        guard ids != nil || arguments.value("--per-category") != nil else { throw ProbeError.usage(usage) }
        var inputs = Sample.inputs(rows, salt: arguments.value("--salt") ?? "apple-llm-247:", perCategory: try arguments.number("--per-category", .max),
                                   ids: ids, withContextOnly: arguments.has("--context-only"))
        if arguments.value("--count") != nil { inputs = Array(inputs.prefix(try arguments.number("--count", 1))) }
        var data = Data()
        for input in inputs { data.append(try JSONLines.line(input)) }
        try write(data, to: try arguments.need("--output"))
        print("\(inputs.count) inputs, \(inputs.filter { $0.context != nil }.count) with the sentence before")

    case "pools":
        let inputs = try JSONLines.read(ProbeInput.self, from: Data(contentsOf: URL(fileURLWithPath: try arguments.need("--input"))))
        let engine = try EngineClient(runtime: URL(fileURLWithPath: try arguments.need("--runtime")))
        defer { engine.close() }
        var data = Data(), failed = 0
        for input in inputs {
            var record: PoolRecord
            do {
                let answer = try engine.candidates(input.reading, limit: 32)
                if answer.ranking != nil { throw ProbeError.engine("the engine answered from the dictionary alone (\(answer.ranking!))") }
                let pool = PoolCandidate.pool(answer.surfaces, doubts: answer.doubts)
                record = PoolRecord(input: input, candidates: pool, ambiguous: Ambiguity.of(pool), engineMilliseconds: answer.milliseconds)
            } catch let error as ProbeError where error.description.contains("dictionary alone") {
                throw error
            } catch {
                failed += 1
                record = PoolRecord(input: input, candidates: [], ambiguous: false, error: .engine)
            }
            data.append(try JSONLines.line(record))
        }
        try write(data, to: try arguments.need("--output"))
        let profile = (try? Data(contentsOf: engine.configuration)).map(Sample.sha256) ?? "-"
        print("\(inputs.count) pools, \(failed) without an answer; profile sha256 \(profile)")

    case "rerank":
        let poolsPath = try arguments.need("--pools"), output = try arguments.need("--output")
        let poolsData = try Data(contentsOf: URL(fileURLWithPath: poolsPath))
        var pools = try JSONLines.read(PoolRecord.self, from: poolsData)
        if arguments.value("--first") != nil { pools = Array(pools.prefix(try arguments.number("--first", 1))) }
        let calls = ProbeMode.Calls(rawValue: arguments.value("--calls") ?? "all")
        let order = ProbeMode.Order(rawValue: arguments.value("--order") ?? "base")
        guard let calls, let order else { throw ProbeError.usage(usage) }
        let mode = ProbeMode(k: try arguments.number("--k", 16), context: arguments.has("--context"), calls: calls, order: order, prewarm: arguments.has("--prewarm"))
        let chooser = AppleChooser()
        let run = try Run(reranker: Reranker(chooser: chooser, limits: Limits(timeout: .milliseconds(try arguments.number("--timeout-ms", 2_000)))), mode: mode)
        let found = await availability(chooser)
        guard found["available"] as? Bool == true else {
            FileHandle.standardError.write(Data("skipped, nothing measured: \(found["reason"] ?? "unavailable")\n".utf8))
            exit(skipped)
        }
        var data = Data(), chosen = 0, changed = 0, errors = 0
        let started = Date()
        for (number, pool) in pools.enumerated() {
            let result = await run.rerank(pool, first: number == 0)
            if result.outcome == .chosen { chosen += 1 }
            if result.reranked != result.base { changed += 1 }
            if result.called, result.error != nil { errors += 1 }
            data.append(try JSONLines.line(result))
        }
        try write(data, to: output)
        let manifest: [String: Any] = ["version": Contract.version, "system": found, "mode": try JSONSerialization.jsonObject(with: JSONLines.encoder.encode(mode)),
                                       "timeout_ms": try arguments.number("--timeout-ms", 2_000), "pools_sha256": Sample.sha256(poolsData),
                                       "instructions_sha256": Sample.sha256(Data(Prompt.instructions.utf8)), "inputs": pools.count,
                                       "started": ISO8601DateFormatter().string(from: started), "seconds": Date().timeIntervalSince(started)]
        try write(try json(manifest), to: output + ".manifest.json")
        print("\(pools.count) inputs: \(chosen) chosen, \(changed) changed, \(errors) errors")

    default:
        throw ProbeError.usage(usage)
    }
} catch {
    FileHandle.standardError.write(Data("\(error)\n".utf8))
    exit(1)
}
