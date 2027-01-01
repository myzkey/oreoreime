import Foundation
import Testing
import ProcessEngine

/// Made-up app folders in a temporary directory; no app is built.
@Suite("配布版と開発版で動かせるエンジン") struct EngineLaunchPolicyTests {
    private let root: URL, resources: URL, engine: URL, profile: URL, outside: URL

    init() throws {
        let files = FileManager.default
        // The real path, as the policy gives it: /var is a link on macOS.
        var temporary = files.temporaryDirectory.path
        if let resolved = realpath(temporary, nil) { temporary = String(cString: resolved); free(resolved) }
        root = URL(fileURLWithPath: temporary).appendingPathComponent("oreoreime-launch-\(UUID())")
        resources = root.appendingPathComponent("A.app/Contents/Resources")
        engine = resources.appendingPathComponent("Engine/oreoreime-corpus")
        profile = resources.appendingPathComponent("Engine/profile.json")
        outside = root.appendingPathComponent("elsewhere")
        try files.createDirectory(at: engine.deletingLastPathComponent(), withIntermediateDirectories: true)
        try files.createDirectory(at: outside, withIntermediateDirectories: true)
        for program in [engine, outside.appendingPathComponent("engine")] {
            try Data("#!/bin/sh\n".utf8).write(to: program)
            try files.setAttributes([.posixPermissions: 0o755], ofItemAtPath: program.path)
        }
        try Data("{}".utf8).write(to: profile)
        try Data("{}".utf8).write(to: outside.appendingPathComponent("profile.json"))
    }
    private func clean() { try? FileManager.default.removeItem(at: root) }
    private let bundled = ["worker", "--configuration", "@RESOURCES@/Engine/profile.json", "--bundled"]

    @Test func releaseRunsTheEngineInTheBundle() throws {
        defer { clean() }
        let launch = try EngineLaunchPolicy.launch(executable: "@RESOURCES@/Engine/oreoreime-corpus", arguments: bundled, resources: resources.path, scope: .release)
        #expect(launch == EngineLaunch(executable: engine.path, arguments: [engine.path, "worker", "--configuration", profile.path, "--bundled"]))
    }
    @Test func releaseRefusesAnEngineOutsideTheBundle() {
        defer { clean() }
        #expect(throws: EngineLaunchRefusal.outsideBundle) {
            try EngineLaunchPolicy.launch(executable: outside.appendingPathComponent("engine").path, arguments: bundled, resources: resources.path, scope: .release)
        }
        #expect(throws: EngineLaunchRefusal.outsideBundle) {
            try EngineLaunchPolicy.launch(executable: "@RESOURCES@/Engine/../../../../elsewhere/engine", arguments: bundled, resources: resources.path, scope: .release)
        }
        #expect(throws: EngineLaunchRefusal.outsideBundle) {
            try EngineLaunchPolicy.launch(executable: "@RESOURCES@/Engine/oreoreime-corpus", arguments: ["worker", "--configuration", outside.appendingPathComponent("profile.json").path, "--bundled"], resources: resources.path, scope: .release)
        }
    }
    @Test func releaseRefusesSymbolicLinksThatLeaveTheBundle() throws {
        defer { clean() }
        let link = resources.appendingPathComponent("Engine/link")
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: outside.appendingPathComponent("engine"))
        #expect(throws: EngineLaunchRefusal.outsideBundle) {
            try EngineLaunchPolicy.launch(executable: link.path, arguments: bundled, resources: resources.path, scope: .release)
        }
        let profileLink = resources.appendingPathComponent("Engine/linked.json")
        try FileManager.default.createSymbolicLink(at: profileLink, withDestinationURL: outside.appendingPathComponent("profile.json"))
        #expect(throws: EngineLaunchRefusal.outsideBundle) {
            try EngineLaunchPolicy.launch(executable: engine.path, arguments: ["worker", "--configuration", profileLink.path, "--bundled"], resources: resources.path, scope: .release)
        }
        // An Engine folder that is itself a link out of the bundle.
        let other = root.appendingPathComponent("B.app/Contents/Resources")
        try FileManager.default.createDirectory(at: other, withIntermediateDirectories: true)
        try FileManager.default.createSymbolicLink(at: other.appendingPathComponent("Engine"), withDestinationURL: outside)
        #expect(throws: EngineLaunchRefusal.outsideBundle) {
            try EngineLaunchPolicy.launch(executable: "@RESOURCES@/Engine/engine", arguments: bundled, resources: other.path, scope: .release)
        }
    }
    @Test func releaseRefusesRelativeMissingAndOtherArguments() {
        defer { clean() }
        #expect(throws: EngineLaunchRefusal.notAbsolute) {
            try EngineLaunchPolicy.launch(executable: "Engine/oreoreime-corpus", arguments: bundled, resources: resources.path, scope: .release)
        }
        #expect(throws: EngineLaunchRefusal.notAbsolute) {
            try EngineLaunchPolicy.launch(executable: engine.path, arguments: ["worker", "--configuration", "Engine/profile.json", "--bundled"], resources: resources.path, scope: .release)
        }
        #expect(throws: EngineLaunchRefusal.outsideBundle) {
            try EngineLaunchPolicy.launch(executable: "@RESOURCES@/Engine/oreoreime-corpus", arguments: bundled, resources: "", scope: .release)
        }
        #expect(throws: EngineLaunchRefusal.notExecutable) {
            try EngineLaunchPolicy.launch(executable: "@RESOURCES@/Engine/missing", arguments: bundled, resources: resources.path, scope: .release)
        }
        #expect(throws: EngineLaunchRefusal.notExecutable) {
            try EngineLaunchPolicy.launch(executable: "@RESOURCES@/Engine/profile.json", arguments: bundled, resources: resources.path, scope: .release)
        }
        #expect(throws: EngineLaunchRefusal.unexpectedArguments) {
            try EngineLaunchPolicy.launch(executable: engine.path, arguments: ["--dictionary", outside.path], resources: resources.path, scope: .release)
        }
        // Without --bundled the engine would read files that its profile names anywhere.
        for arguments in [Array(bundled.prefix(3)), bundled + ["--bundled"], ["worker", "--configuration", "@RESOURCES@/Engine/profile.json", "--other"]] {
            #expect(throws: EngineLaunchRefusal.unexpectedArguments) {
                try EngineLaunchPolicy.launch(executable: engine.path, arguments: arguments, resources: resources.path, scope: .release)
            }
        }
        #expect(throws: EngineLaunchRefusal.invalidText) {
            try EngineLaunchPolicy.launch(executable: engine.path, arguments: ["worker\0"], resources: resources.path, scope: .release)
        }
    }
    @Test func releaseReadsOnlyTheBundledConfiguration() {
        defer { clean() }
        let chosen = EngineLaunchPolicy.configurationFile(scope: .release, override: outside.appendingPathComponent("EngineRuntime.json").path, resources: resources)
        #expect(chosen.file == resources.appendingPathComponent("EngineRuntime.json") && chosen.ignoredOverride)
        let plain = EngineLaunchPolicy.configurationFile(scope: .release, override: nil, resources: resources)
        #expect(plain.file == resources.appendingPathComponent("EngineRuntime.json") && !plain.ignoredOverride)
    }
    @Test func developmentKeepsTheOverrideAndAnyAbsoluteEngine() throws {
        defer { clean() }
        let override = outside.appendingPathComponent("EngineRuntime.json")
        let chosen = EngineLaunchPolicy.configurationFile(scope: .development, override: override.path, resources: resources)
        #expect(chosen.file == override && !chosen.ignoredOverride)
        let program = outside.appendingPathComponent("engine").path
        let launch = try EngineLaunchPolicy.launch(executable: program, arguments: ["--dictionary", outside.path], resources: resources.path, scope: .development)
        #expect(launch == EngineLaunch(executable: program, arguments: [program, "--dictionary", outside.path]))
        #expect(throws: EngineLaunchRefusal.notAbsolute) {
            try EngineLaunchPolicy.launch(executable: "engine", arguments: [], resources: resources.path, scope: .development)
        }
        #expect(throws: EngineLaunchRefusal.notExecutable) {
            try EngineLaunchPolicy.launch(executable: outside.appendingPathComponent("profile.json").path, arguments: [], resources: resources.path, scope: .development)
        }
    }
    @Test func theWorkerIsGivenNoneOfTheAppsVariables() {
        let inherited = ["HOME": "/home/someone", "DYLD_INSERT_LIBRARIES": "/tmp/x.dylib", "PATH": "/opt/bin", EngineLaunchPolicy.overrideVariable: "build/engine/EngineRuntime.json"]
        #expect(EngineLaunchPolicy.workerEnvironment(scope: .release, inherited: inherited, directory: "/repo") == ["PATH": "/usr/bin:/bin"])
        // The worker runs in /, so the override is made absolute.
        #expect(EngineLaunchPolicy.workerEnvironment(scope: .development, inherited: inherited, directory: "/repo") == ["PATH": "/usr/bin:/bin", EngineLaunchPolicy.overrideVariable: "/repo/build/engine/EngineRuntime.json"])
        var absolute = inherited; absolute[EngineLaunchPolicy.overrideVariable] = "/a/../b/EngineRuntime.json"
        #expect(EngineLaunchPolicy.workerEnvironment(scope: .development, inherited: absolute, directory: "/repo")[EngineLaunchPolicy.overrideVariable] == "/b/EngineRuntime.json")
        #expect(EngineLaunchPolicy.workerEnvironment(scope: .development, inherited: [:], directory: "/repo") == EngineLaunchPolicy.engineEnvironment)
    }
    @Test func theseTestsAreADevelopmentBuild() {
        #expect(EngineLaunchScope.current == .development)
    }
}
