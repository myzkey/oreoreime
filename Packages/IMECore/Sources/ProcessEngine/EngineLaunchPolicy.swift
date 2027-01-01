import Foundation
import Darwin

/// Which engine a build may start (docs/security.md#変換エンジンの実行). Fixed when
/// the app is compiled: `RELEASE_BUILD=1 Scripts/build.sh` passes
/// `-DOREOREIME_RELEASE`, and nothing at run time changes it.
public enum EngineLaunchScope: Sendable, Equatable {
    /// Any executable that a configuration names, also through `OREOREIME_ENGINE_CONFIG`.
    case development
    /// Only the engine in the app's `Resources/Engine`, with the settings there.
    case release

    public static var current: EngineLaunchScope {
        #if OREOREIME_RELEASE
        .release
        #else
        .development
        #endif
    }
}

/// Why an engine is not started. The messages name no path and no input.
public enum EngineLaunchRefusal: Error, Equatable, Sendable {
    case invalidText, notAbsolute, outsideBundle, notExecutable, unexpectedArguments

    public var message: StaticString {
        switch self {
        case .invalidText: "The engine configuration holds a NUL character"
        case .notAbsolute: "The engine path is not absolute"
        case .outsideBundle: "The engine or its settings are outside the app's Engine folder"
        case .notExecutable: "The engine is not an executable file"
        case .unexpectedArguments: "The engine arguments are not the bundled worker's with --bundled"
        }
    }
}

public struct EngineLaunch: Equatable, Sendable {
    /// What is run, and the whole argument list, the executable first.
    public let executable: String, arguments: [String]
    public init(executable: String, arguments: [String]) { self.executable = executable; self.arguments = arguments }
}

public enum EngineLaunchPolicy {
    public static let overrideVariable = "OREOREIME_ENGINE_CONFIG"
    public static let ignoredOverride: StaticString = "OREOREIME_ENGINE_CONFIG is ignored in release builds"

    /// The configuration to read. A release build reads only the app's own and
    /// says whether it passed over an override.
    public static func configurationFile(scope: EngineLaunchScope, override: String?, resources: URL?) -> (file: URL?, ignoredOverride: Bool) {
        let bundled = resources?.appendingPathComponent("EngineRuntime.json")
        guard let override else { return (bundled, false) }
        switch scope {
        case .development: return (URL(fileURLWithPath: override), false)
        case .release: return (bundled, true)
        }
    }

    /// What to run for a configuration whose paths may start with `@RESOURCES@`.
    /// In a release build the executable and the `--configuration` file must be
    /// in `resources/Engine` once every symbolic link is resolved, and they are
    /// run by those resolved paths, with `--bundled`: the engine then reads only
    /// files in the profile's folder.
    public static func launch(executable: String, arguments: [String], resources: String, scope: EngineLaunchScope) throws -> EngineLaunch {
        func expanded(_ value: String) -> String { value.replacingOccurrences(of: "@RESOURCES@", with: resources) }
        let program = expanded(executable), values = arguments.map(expanded)
        guard !([program] + values).contains(where: { $0.contains("\0") }) else { throw EngineLaunchRefusal.invalidText }
        guard program.hasPrefix("/") else { throw EngineLaunchRefusal.notAbsolute }
        guard scope == .release else {
            guard FileManager.default.isExecutableFile(atPath: program) else { throw EngineLaunchRefusal.notExecutable }
            return EngineLaunch(executable: program, arguments: [program] + values)
        }
        // Engine itself is not resolved: a link there to elsewhere leads out of the bundle.
        guard resources.hasPrefix("/"), let folder = resolved(resources).map({ $0 + "/Engine" }) else { throw EngineLaunchRefusal.outsideBundle }
        func inside(_ path: String) throws -> String {
            guard path.hasPrefix("/") else { throw EngineLaunchRefusal.notAbsolute }
            guard let real = resolved(path) else { throw EngineLaunchRefusal.notExecutable }
            guard real.hasPrefix(folder + "/") else { throw EngineLaunchRefusal.outsideBundle }
            guard isRegularFile(real) else { throw EngineLaunchRefusal.notExecutable }
            return real
        }
        let engine = try inside(program)
        guard FileManager.default.isExecutableFile(atPath: engine) else { throw EngineLaunchRefusal.notExecutable }
        guard values.count == 4, values[0] == "worker", values[1] == "--configuration", values[3] == "--bundled" else { throw EngineLaunchRefusal.unexpectedArguments }
        let profile = try inside(values[2])
        return EngineLaunch(executable: engine, arguments: [engine, values[0], values[1], profile, values[3]])
    }

    /// Everything the engine is given of the environment: nothing of the app's.
    public static let engineEnvironment = ["PATH": "/usr/bin:/bin"]

    /// What the app gives its `--engine-worker` child, which runs in `/`: the
    /// engine's, and in a development build the override, made absolute.
    public static func workerEnvironment(scope: EngineLaunchScope, inherited: [String: String], directory: String) -> [String: String] {
        var environment = engineEnvironment
        if scope == .development, let override = inherited[overrideVariable], !override.isEmpty {
            environment[overrideVariable] = URL(fileURLWithPath: override, relativeTo: URL(fileURLWithPath: directory, isDirectory: true)).standardizedFileURL.path
        }
        return environment
    }

    private static func resolved(_ path: String) -> String? {
        guard let pointer = realpath(path, nil) else { return nil }
        defer { free(pointer) }
        return String(cString: pointer)
    }
    private static func isRegularFile(_ path: String) -> Bool {
        var status = stat()
        return stat(path, &status) == 0 && status.st_mode & S_IFMT == S_IFREG
    }
}
