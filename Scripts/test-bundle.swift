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
    let japanese = modes["com.apple.inputmethod.Japanese"] ?? [:]
    check("BUNDLE04", modes.count == 2 && modeDict["tsVisibleInputModeOrderedArrayKey"] as? [String] == ["com.apple.inputmethod.Japanese", "com.apple.inputmethod.Roman"], "Two canonical Japanese/English input modes")
    check("BUNDLE17", modeDict["TISUnifiedUIForInputMethodEnabling"] as? Bool == true && (japanese["TISIconLabels"] as? [String: String])?["Primary"] == "あ", "Both input modes are enabled together and advertise their mode labels")
    let brandData = try Data(contentsOf: resources.appendingPathComponent("InputSourceTemplate.tiff"))
    let hiraganaData = try Data(contentsOf: resources.appendingPathComponent("OreoreIME-Hiragana.tiff"))
    check("ICON-Brand", !brandData.isEmpty && brandData != hiraganaData, "Original brand mark is retained separately from the mode glyph")
    check("BUNDLE05", japanese["TISInputSourceID"] as? String == sourceID && japanese["TISIntendedLanguage"] as? String == "ja" && japanese["tsInputModeIsVisibleKey"] as? Bool == true && japanese["tsInputModeDefaultStateKey"] as? Bool == true, "Japanese mode identity, language and visibility")
    let icon = "OreoreIME-Hiragana.tiff"
    check("BUNDLE06", info["tsInputMethodIconFileKey"] as? String == "InputSourceTemplate.tiff" && japanese["tsInputModeMenuIconFileKey"] as? String == icon && info["TISIconIsTemplate"] as? Bool == true, "Brand mark and input-mode template icons are separate")
    let reps = NSBitmapImageRep.imageReps(with: try Data(contentsOf: resources.appendingPathComponent(icon))).compactMap { $0 as? NSBitmapImageRep }
    check("BUNDLE07", Set(reps.map(\.pixelsWide)) == [16, 32] && reps.allSatisfy { $0.size == NSSize(width: 16, height: 16) && $0.hasAlpha }, "Icon contains 1x/2x transparent 16pt representations")
    let roman = modes["com.apple.inputmethod.Roman"] ?? [:]
    check("BUNDLE16", roman["TISInputSourceID"] as? String == bundleID + ".Roman" && roman["tsInputModeMenuIconFileKey"] as? String == "OreoreIME-Roman.tiff" && (roman["TISIconLabels"] as? [String: String])?["Primary"] == "A", "English mode has its own canonical identity and A icon")
    for (name, file) in [("Hiragana", "OreoreIME-Hiragana.tiff"), ("Roman", "OreoreIME-Roman.tiff")] {
        let images = NSBitmapImageRep.imageReps(with: try Data(contentsOf: resources.appendingPathComponent(file))).compactMap { $0 as? NSBitmapImageRep }
        let valid = images.count == 2 && images.allSatisfy { rep in
            var pixels: [(Int, Int)] = []
            for y in 0..<rep.pixelsHigh { for x in 0..<rep.pixelsWide {
                if (rep.colorAt(x: x, y: y)?.alphaComponent ?? 0) > 0.1 { pixels.append((x, y)) }
            } }
            guard let left = pixels.map(\.0).min(), let right = pixels.map(\.0).max(),
                  let top = pixels.map(\.1).min(), let bottom = pixels.map(\.1).max() else { return false }
            return abs(Double(left + right + 1) / 2 - Double(rep.pixelsWide) / 2) <= 1.5 &&
                   abs(Double(top + bottom + 1) / 2 - Double(rep.pixelsHigh) / 2) <= 1.5 &&
                   left > 0 && top > 0 && right < rep.pixelsWide - 1 && bottom < rep.pixelsHigh - 1
        }
        check("ICON-" + name, valid, "Mode glyph has visible, centered ink and transparent margins at both resolutions")
    }
    let licenses = try FileManager.default.contentsOfDirectory(atPath: resources.appendingPathComponent("Licenses").path)
    check("BUNDLE08", !licenses.isEmpty && FileManager.default.fileExists(atPath: resources.appendingPathComponent("ja.lproj/InfoPlist.strings").path), "License and Japanese display-name resources are bundled")
    let runtime = try JSONSerialization.jsonObject(with: Data(contentsOf: resources.appendingPathComponent("EngineRuntime.json"))) as? [String: Any]
    check("BUNDLE09", runtime?["executable"] as? String != nil && FileManager.default.isExecutableFile(atPath: resources.appendingPathComponent("Engine/oreoreime-corpus").path), "Own engine runtime configuration and Rust worker are bundled")
    let engineArguments = runtime?["arguments"] as? [String] ?? []
    let profile = engineArguments.firstIndex(of: "--configuration").map { engineArguments.index(after: $0) }.flatMap { engineArguments.indices.contains($0) ? engineArguments[$0] : nil }
    check("BUNDLE20", profile == nil || profile == "@RESOURCES@/Engine/profile.json" && FileManager.default.fileExists(atPath: resources.appendingPathComponent("Engine/profile.json").path), "The engine settings are a copy inside the bundle")
    let postal = try String(contentsOf: resources.appendingPathComponent("postal-codes.tsv"), encoding: .utf8)
    check("BUNDLE18", postal.contains("\n1000001\t東京都千代田区千代田\n"), "Postal codes are bundled for offline use")
    let loanwords = try String(contentsOf: resources.appendingPathComponent("loanwords.tsv"), encoding: .utf8)
    check("BUNDLE19", loanwords.contains("\nよっと\tyacht\n"), "English spellings of loanwords are bundled for offline use")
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
