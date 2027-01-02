// swift-tools-version: 6.1
import PackageDescription

let package = Package(
    name: "OreoreIME",
    platforms: [.macOS(.v15)],
    products: [.executable(name: "OreoreIME", targets: ["InputMethod"]),
               .executable(name: "ime-probe", targets: ["IMEProbe"]),
               .executable(name: "apple-llm-probe", targets: ["AppleLLMProbe"])],
    dependencies: [.package(url: "https://github.com/sparkle-project/Sparkle", exact: "2.11.1")],
    targets: [
        .target(name: "Domain", path: "Packages/IMECore/Sources/Domain"),
        .target(name: "Application", dependencies: ["Domain"], path: "Packages/IMECore/Sources/Application"),
        .systemLibrary(name: "CSQLite", path: "Packages/IMECore/Sources/CSQLite"),
        .target(name: "Infrastructure", dependencies: ["Domain", "Application", "CSQLite"], path: "Packages/IMECore/Sources/Infrastructure", linkerSettings: [.linkedLibrary("sqlite3")]),
        .target(name: "ProcessEngine", dependencies: ["Domain", "Application", "Infrastructure"], path: "Packages/IMECore/Sources/ProcessEngine"),
        .target(name: "Session", dependencies: ["Domain", "Application"], path: "Packages/IMECore/Sources/Session"),
        .target(name: "SettingsFeature", dependencies: ["Domain", "Application"], path: "Packages/IMECore/Sources/SettingsFeature"),
        .target(name: "SettingsUI", dependencies: ["Domain", "SettingsFeature"], path: "Packages/IMECore/Sources/SettingsUI"),
        .target(name: "Updating", dependencies: ["Application", .product(name: "Sparkle", package: "Sparkle")], path: "Packages/IMECore/Sources/Updating"),
        .executableTarget(name: "InputMethod", dependencies: ["Domain", "Application", "Infrastructure", "ProcessEngine", "Session", "SettingsFeature", "SettingsUI", "Updating"], path: "Apps/InputMethod", exclude: ["Info.plist"], linkerSettings: [.unsafeFlags(["-Xlinker", "-rpath", "-Xlinker", "@executable_path/../Frameworks"])]),
        .executableTarget(name: "IMEProbe", dependencies: ["Domain", "Application", "Infrastructure", "ProcessEngine"], path: "Tools/IMEProbe"),
        .target(name: "QualityObservation", dependencies: ["Domain", "Application", "Infrastructure", "ProcessEngine", "Session"], path: "Tools/QualityProbe/Observation"),
        .executableTarget(name: "QualityProbe", dependencies: ["Domain", "Infrastructure", "ProcessEngine", "QualityObservation"], path: "Tools/QualityProbe/Probe"),
        // Measuring only; the app does not use it (docs/apple-llm.md).
        .target(name: "AppleLLMRerank", path: "Tools/AppleLLMProbe/Rerank"),
        .executableTarget(name: "AppleLLMProbe", dependencies: ["AppleLLMRerank"], path: "Tools/AppleLLMProbe/Probe"),
        // Everyday input as keys and what should be seen (docs/input-scenarios.md).
        .target(name: "InputScenarios", dependencies: ["Domain", "Application", "Infrastructure", "Session"], path: "Tests/InputScenarios"),
        .executableTarget(name: "EngineContractTests", dependencies: ["Domain", "Application", "Infrastructure", "ProcessEngine", "Session", "CSQLite", "InputScenarios"], path: "Tests/EngineContractTests"),
        .executableTarget(name: "SettingsUIContractTests", dependencies: ["Domain", "Application", "Infrastructure", "SettingsFeature", "SettingsUI"], path: "Tests/SettingsUIContractTests"),
        .testTarget(name: "CoreTests", dependencies: ["Domain", "Application", "Infrastructure", "ProcessEngine", "Session", "SettingsFeature", "Updating", "CSQLite", "QualityObservation", "InputScenarios"], path: "Tests/CoreTests"),
        .testTarget(name: "AppleLLMProbeTests", dependencies: ["AppleLLMRerank"], path: "Tests/AppleLLMProbeTests")
    ]
)
