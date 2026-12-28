import AppKit

struct Check: Codable { let id: String; let passed: Bool; let detail: String }
guard CommandLine.arguments.count >= 2 else { print("Usage: swift Scripts/test-bundle.swift APP [OUTPUT.json]"); exit(2) }
let app = URL(fileURLWithPath: CommandLine.arguments[1]), resources = app.appendingPathComponent("Contents/Resources")
var checks: [Check] = []
func check(_ id: String, _ passed: Bool, _ detail: String) { checks.append(Check(id: id, passed: passed, detail: detail)) }
do {
    let info = try PropertyListSerialization.propertyList(from: Data(contentsOf: app.appendingPathComponent("Contents/Info.plist")), format: nil) as? [String: Any] ?? [:]
    let bundleID = "io.github.myzkey.inputmethod.oreoreime", sourceID = bundleID + ".Japanese"
    check("BUNDLE01", info["CFBundleIdentifier"] as? String == bundleID && info["CFBundleExecutable"] as? String == "OreoreIME", "Canonical bundle and executable identity")
    check("BUNDLE02", info["InputMethodConnectionName"] as? String == bundleID + "_Connection" && info["InputMethodServerControllerClass"] as? String == "OreoreInputController", "IMK connection and Objective-C controller class")
    check("BUNDLE03", info["LSBackgroundOnly"] as? Bool == true && info["NSPrincipalClass"] as? String == "NSApplication", "Background input method application metadata")
    let modeDict = info["ComponentInputModeDict"] as? [String: Any] ?? [:]
    let modes = modeDict["tsInputModeListKey"] as? [String: [String: Any]] ?? [:]
    let japanese = modes[sourceID] ?? [:]
    check("BUNDLE04", modes.count == 1 && modeDict["tsVisibleInputModeOrderedArrayKey"] as? [String] == [sourceID], "Exactly one canonical visible input mode")
    check("BUNDLE05", japanese["TISInputSourceID"] as? String == sourceID && japanese["TISIntendedLanguage"] as? String == "ja" && japanese["tsInputModeIsVisibleKey"] as? Bool == true && japanese["tsInputModeDefaultStateKey"] as? Bool == true, "Japanese mode identity, language and visibility")
    let icon = "InputSourceTemplate.tiff"
    check("BUNDLE06", info["tsInputMethodIconFileKey"] as? String == icon && japanese["tsInputModeMenuIconFileKey"] as? String == icon && info["TISIconIsTemplate"] as? Bool == true, "Input source and mode use the same template icon")
    let reps = NSBitmapImageRep.imageReps(with: try Data(contentsOf: resources.appendingPathComponent(icon))).compactMap { $0 as? NSBitmapImageRep }
    check("BUNDLE07", Set(reps.map(\.pixelsWide)) == [16, 32] && reps.allSatisfy { $0.size == NSSize(width: 16, height: 16) && $0.hasAlpha }, "Icon contains 1x/2x transparent 16pt representations")
    let licenses = try FileManager.default.contentsOfDirectory(atPath: resources.appendingPathComponent("Licenses").path)
    check("BUNDLE08", !licenses.isEmpty && FileManager.default.fileExists(atPath: resources.appendingPathComponent("ja.lproj/InfoPlist.strings").path), "License and Japanese display-name resources are bundled")
    let runtime = try JSONSerialization.jsonObject(with: Data(contentsOf: resources.appendingPathComponent("EngineRuntime.json"))) as? [String: Any]
    check("BUNDLE09", runtime?["executable"] as? String != nil && FileManager.default.isExecutableFile(atPath: resources.appendingPathComponent("Engine/oreoreime-corpus").path), "Own engine runtime configuration and Rust worker are bundled")
    let framework = app.appendingPathComponent("Contents/Frameworks/Sparkle.framework")
    check("BUNDLE12", FileManager.default.fileExists(atPath: framework.path) && licenses.contains("Sparkle.txt"), "Pinned updater framework and its full license are bundled")
    let updatesEnabled = info["OreoreIMEUpdatesEnabled"] as? Bool == true
    let key = (info["SUPublicEDKey"] as? String).flatMap { Data(base64Encoded: $0) }
    let feed = (info["SUFeedURL"] as? String).flatMap(URL.init(string:))
    check("BUNDLE14", !updatesEnabled || (key?.count == 32 && feed?.scheme == "https" &&
        ["SUVerifyUpdateBeforeExtraction", "SURequireSignedFeed", "SURequireFeedBundleIdentifier", "SUAutomaticallyUpdate"].allSatisfy { info[$0] as? Bool == true } && info["SUEnableSystemProfiling"] as? Bool == false), "Enabled updates require HTTPS, signatures, feed identity and disabled profiling")
    let files = FileManager.default.enumerator(at: app, includingPropertiesForKeys: nil)?.allObjects as? [URL] ?? []
    check("BUNDLE15", !files.contains { $0.pathExtension == "private" }, "Private update signing files are not bundled")
    for (id, path, arguments) in [("BUNDLE10", "/usr/bin/codesign", ["--verify", "--strict", "--deep", app.path]),
                                  ("BUNDLE11", app.appendingPathComponent("Contents/MacOS/OreoreIME").path, ["--check-controller"]),
                                  ("BUNDLE13", app.appendingPathComponent("Contents/MacOS/OreoreIME").path, ["--check-updater-framework"])] {
        if id != "BUNDLE10", !checks.allSatisfy(\.passed) { check(id, false, "Execution blocked by invalid bundle metadata"); continue }
        let process = Process(); process.executableURL = URL(fileURLWithPath: path); process.arguments = arguments
        process.standardOutput = FileHandle.nullDevice; process.standardError = FileHandle.nullDevice
        try process.run(); process.waitUntilExit(); check(id, process.terminationStatus == 0, id == "BUNDLE10" ? "Strict recursive code signature verification" : id == "BUNDLE13" ? "Real executable loads its embedded updater framework" : "Real executable resolves the IMK controller class")
    }
    let encoder = JSONEncoder(); encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
    let output = CommandLine.arguments.count > 2 ? CommandLine.arguments[2] : "build/qa/bundle-tests.json"
    try encoder.encode(checks).write(to: URL(fileURLWithPath: output), options: .atomic)
    for item in checks { print("\(item.passed ? "PASS" : "FAIL") \(item.id): \(item.detail)") }
    exit(checks.allSatisfy(\.passed) ? 0 : 1)
} catch { print("Bundle test setup failed: \(error)"); exit(1) }
