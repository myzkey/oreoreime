// swift-tools-version: 6.1
// What every system shares, without anything of macOS, for building it alone.
// The app is built by the Package.swift at the top, from the same sources.
import PackageDescription

let sqlite: [LinkerSetting] = [.linkedLibrary("sqlite3", .when(platforms: [.macOS, .iOS])), .linkedLibrary("winsqlite3", .when(platforms: [.windows]))]
let package = Package(
    name: "IMECore",
    platforms: [.macOS(.v15), .iOS(.v18)],
    products: [.library(name: "IMECore", targets: ["Domain", "Application", "Infrastructure", "Session", "SettingsFeature", "EmbeddedEngine"]),
               .executable(name: "portable-host", targets: ["PortableHost"])],
    targets: [
        .target(name: "Domain"),
        .target(name: "Application", dependencies: ["Domain"]),
        .systemLibrary(name: "CSQLite"),
        .target(name: "Infrastructure", dependencies: ["Domain", "Application", "CSQLite"], linkerSettings: sqlite),
        .target(name: "Session", dependencies: ["Domain", "Application"]),
        .target(name: "SettingsFeature", dependencies: ["Domain", "Application"]),
        .systemLibrary(name: "COreoreIMECore"),
        // `cargo xtask build-core-library` builds the library and says where it is.
        .target(name: "EmbeddedEngine", dependencies: ["Domain", "Application", "Infrastructure", "COreoreIMECore"],
                linkerSettings: [.linkedLibrary("oreoreime_core")]
                    + ["advapi32", "bcrypt", "kernel32", "ntdll", "userenv", "ws2_32"].map { .linkedLibrary($0, .when(platforms: [.windows])) }),
        .executableTarget(name: "PortableHost", dependencies: ["Domain", "Application", "Infrastructure", "Session", "SettingsFeature", "EmbeddedEngine"], path: "Host")
    ]
)
