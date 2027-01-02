import AppKit
import SwiftUI
import ApplicationServices
import Domain
import Application
import Infrastructure
import SettingsFeature
import SettingsUI

@MainActor final class TestClipboard: ClipboardSource {
    private(set) var changeCount = 0
    private var text = ""
    var readsFreely = true
    func copy(_ value: String) { text = value; changeCount += 1 }
    func content() async -> ClipboardContent { text.isEmpty ? .empty : .text(text) }
}
struct Check: Codable { let id: String; let appearance: String; let passed: Bool; let detail: String }
@MainActor final class SettingsUpdateDriver: UpdateDriving {
    var onEvent: ((UpdateEvent) -> Void)?
    var isAvailable = true
    var busy = true
    var installs = 0
    func start(automatic: Bool) {}
    func check() { onEvent?(.checking) }
    func setAutomatic(_ enabled: Bool) {}
    func install() { installs += 1; onEvent?(.installing) }
}
@MainActor struct AccessibleNode {
    let value: NSObject
    func object(_ name: String) -> AnyObject? {
        let selector = NSSelectorFromString(name)
        guard value.responds(to: selector) else { return nil }
        return value.perform(selector)?.takeUnretainedValue()
    }
    func bool(_ name: String) -> Bool {
        let selector = NSSelectorFromString(name)
        guard value.responds(to: selector), let imp = value.method(for: selector) else { return false }
        typealias Getter = @convention(c) (AnyObject, Selector) -> Bool
        return unsafeBitCast(imp, to: Getter.self)(value, selector)
    }
    func accessibilityIdentifier() -> String? { object("accessibilityIdentifier") as? String }
    func accessibilityLabel() -> String? { object("accessibilityLabel") as? String }
    func accessibilityPerformPress() -> Bool { bool("accessibilityPerformPress") }
    func accessibilityPerformDecrement() -> Bool { bool("accessibilityPerformDecrement") }
    func isAccessibilityEnabled() -> Bool { bool("isAccessibilityEnabled") }
    func setAccessibilityValue(_ text: String) -> Bool {
        let control = (value as? NSTextField) ?? (value as? NSCell)?.controlView as? NSTextField
        if let control, let window = control.window {
            guard window.makeFirstResponder(control), let editor = control.currentEditor() as? NSTextView else { return false }
            editor.insertText(text, replacementRange: NSRange(location: 0, length: editor.string.utf16.count))
            return true
        }
        if let editor = value as? NSTextView, editor.isEditable {
            editor.insertText(text, replacementRange: NSRange(location: 0, length: editor.string.utf16.count))
            return true
        }
        print("No native text editor for \(type(of: value)) \(accessibilityIdentifier() ?? "")")
        return false
    }
}
@MainActor func elements() -> [AccessibleNode] {
    var result: [AccessibleNode] = [], seen: Set<ObjectIdentifier> = []
    func visit(_ value: Any, depth: Int = 0) {
        guard depth < 35, let object = value as? NSObject, seen.insert(ObjectIdentifier(object)).inserted else { return }
        let node = AccessibleNode(value: object); result.append(node)
        for child in node.object("accessibilityChildren") as? [Any] ?? [] { visit(child, depth: depth + 1) }
        if let view = object as? NSView { for child in view.subviews { visit(child, depth: depth + 1) } }
    }
    // Closed SwiftUI windows can remain in NSApp accessibility children.
    // Scope each command to visible fixture windows.
    for window in NSApp.windows where window.isVisible { visit(window); if let content = window.contentView { visit(content) } }
    return result
}
@MainActor func node(_ id: String) -> AccessibleNode? { elements().first { $0.accessibilityIdentifier() == id } }
@MainActor func settle() async { try? await Task.sleep(for: .milliseconds(80)) }
@MainActor func wait(_ predicate: () -> Bool) async -> Bool {
    for _ in 0..<100 { if predicate() { return true }; try? await Task.sleep(for: .milliseconds(20)) }
    return predicate()
}
@MainActor func runTests() async throws -> [Check] {
    var checks: [Check] = []
    for appearance in [NSAppearance.Name.aqua, .darkAqua] {
        NSApp.appearance = NSAppearance(named: appearance)
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("oreoreime-settings-ui-\(UUID())")
        let store = try SQLiteStore(url: dir.appendingPathComponent("test.sqlite3"))
        let model = SettingsModel(store: store)
        let appleFixture = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .deletingLastPathComponent().appendingPathComponent("Fixtures/apple-user-dictionary.plist")
        var selectedDictionaryURL: URL? = appleFixture
        var dictionarySelections = 0
        let backupURL = dir.appendingPathComponent("backup.json")
        func check(_ id: String, _ passed: Bool, _ detail: String) {
            checks.append(Check(id: id, appearance: appearance.rawValue, passed: passed, detail: detail))
            if !passed || (Int(id.dropFirst(5)) ?? 0) >= 45 {
                try? FileHandle.standardOutput.write(contentsOf: Data("\(passed ? "PASS" : "FAIL") \(id) [\(appearance.rawValue)]: \(detail)\n".utf8))
            }
        }
        let clipboardKeys = [ClipboardHistory.collectsKey, ClipboardHistory.hidesPreviewKey], oldClipboard = clipboardKeys.map { UserDefaults.standard.object(forKey: $0) }
        for key in clipboardKeys { UserDefaults.standard.removeObject(forKey: key) }
        let copied = TestClipboard(), clipboard = ClipboardModel(source: copied, isPrivate: { false })
        func present(_ section: SettingsSection, model: SettingsModel, updates: UpdateModel? = nil) -> NSWindow {
            let window = NSWindow(contentRect: NSRect(x: 150, y: 150, width: 900, height: 760), styleMask: [.titled, .closable], backing: .buffered, defer: false)
            window.title = "OreoreIME settings UI tests"; window.isReleasedWhenClosed = false
            window.contentView = NSHostingView(rootView: SettingsView(model: model, resources: SettingsResources(storageURL: dir.appendingPathComponent("test.sqlite3"), licensesURL: nil, versionLabel: "Test", selectApplications: { ["test.selected-app"] }, selectDictionary: { dictionarySelections += 1; return selectedDictionaryURL }, selectBackup: { backupURL }, selectBackupDestination: { backupURL }, clipboard: clipboard), initialSection: section, updates: updates))
            window.makeKeyAndOrderFront(nil); NSApp.activate(); window.contentView?.layoutSubtreeIfNeeded(); window.displayIfNeeded()
            // Query only this test process. This initializes SwiftUI's lazy AX
            // bridge without requesting permissions or accessing another app.
            var ownWindows: CFTypeRef?
            let status = AXUIElementCopyAttributeValue(AXUIElementCreateApplication(getpid()), kAXWindowsAttribute as CFString, &ownWindows)
            if status != .success { print("Self accessibility setup: \(status.rawValue)") }
            return window
        }
        func press(_ id: String) -> Bool {
            guard let control = node(id) else { return false }
            _ = control.accessibilityPerformPress()
            return true // Judge the resulting UI/model state, not the API Boolean.
        }
        func dismiss(_ window: NSWindow) {
            if let sheet = window.attachedSheet { window.endSheet(sheet); sheet.orderOut(nil) }
            window.orderOut(nil); window.close()
            // Closed fixture windows are retained for the test's lifetime. Drop
            // their hosting views so they cannot present sheets for this shared model.
            window.contentView = nil
        }
        func fill(_ id: String, _ value: String) -> Bool {
            if let element = node(id), element.setAccessibilityValue(value) { return true }
            if id == "settings.learning.applications", let editor = elements().compactMap({ $0.value as? NSTextView }).first(where: { $0.isEditable && !$0.isFieldEditor }) {
                editor.insertText(value, replacementRange: NSRange(location: 0, length: editor.string.utf16.count)); return true
            }
            return false
        }
        let rules = present(.rules, model: model); await settle()
        check("SETUI01", node("settings.rule.reading") != nil && node("settings.rule.surface") != nil && node("settings.rule.save")?.isAccessibilityEnabled() == false && node("settings.rule.undo")?.isAccessibilityEnabled() == false, "Required fields exist; empty save and unavailable undo are disabled")
        let ruleFilled = fill("settings.rule.reading", "ソシキ") && fill("settings.rule.surface", "組織")
        await settle()
        check("SETUI02", ruleFilled && model.reading == "ソシキ" && model.surface == "組織" && node("settings.rule.save")?.isAccessibilityEnabled() == true, "Native accessibility field edits update actual SwiftUI bindings and enable save")
        let saved = press("settings.rule.save"); let savedState = await wait { model.snapshot.rules.count == 1 && !model.busy }
        check("SETUI03", saved && savedState && model.reading.isEmpty && !model.statusIsError, "Actual save button writes and reloads the rule")
        if let rule = model.filteredRules.first {
            await settle(); let edited = press("settings.rule.edit.\(rule.id)"); await settle()
            check("SETUI04", edited && model.editingRule == rule.id, "Table edit button loads the selected rule draft")
            let changed = fill("settings.rule.surface", "変更組織"); await settle(); let saveEdit = press("settings.rule.save")
            let changedState = await wait { model.filteredRules.first?.key.surface == "変更組織" && !model.busy }
            check("SETUI05", changed && saveEdit && changedState && model.filteredRules.first?.id == rule.id, "Edited rule keeps identity and replaces the old key")
            await settle(); let removed = press("settings.rule.delete.\(rule.id)")
            let removedState = await wait { model.filteredRules.isEmpty && !model.busy }
            check("SETUI06", removed && removedState, "Table delete button removes the rule")
            await settle(); let undone = press("settings.rule.undo")
            let undoState = await wait { model.filteredRules.count == 1 && !model.busy }
            check("SETUI07", undone && undoState, "Undo button restores the deletion")
        } else { for id in 4...7 { check("SETUI0\(id)", false, "Rule setup failed") } }
        dismiss(rules)
        let dictionary = present(.dictionary, model: model); await settle()
        check("SETUI08", node("settings.dictionary.save")?.isAccessibilityEnabled() == false && node("settings.dictionary.annotation") != nil, "Dictionary fields and disabled empty save exist")
        let dictionaryFilled = fill("settings.dictionary.reading", "そしき") && fill("settings.dictionary.surface", "個人組織") && fill("settings.dictionary.annotation", "注釈😀")
        await settle(); let dictSaved = press("settings.dictionary.save")
        let dictState = await wait { model.snapshot.dictionary.count == 1 && !model.busy }
        check("SETUI09", dictionaryFilled && dictSaved && dictState && model.filteredEntries.first?.annotation == "注釈😀", "Actual dictionary fields/save preserve annotation")
        if let entry = model.filteredEntries.first {
            await settle(); let edited = press("settings.dictionary.edit.\(entry.id)"); await settle()
            check("SETUI10", edited && model.editingEntry == entry.id && model.dictionarySurface == "個人組織", "Dictionary edit button uses its independent draft")
            let removed = press("settings.dictionary.delete.\(entry.id)")
            let empty = await wait { model.snapshot.dictionary.isEmpty && !model.busy }
            check("SETUI11", removed && empty, "Dictionary delete button removes only its entry")
        } else { check("SETUI10", false, "Dictionary setup failed"); check("SETUI11", false, "Dictionary setup failed") }
        dismiss(dictionary)
        let existingAppleWord = DictionaryEntry(key: try CandidateKey(reading: "そしき", surface: "組織"), annotation: "保持する注釈")
        try await store.saveEntry(existingAppleWord); await model.reload()
        let importWindow = present(.dictionary, model: model); await settle()
        check("SETUI45", node("settings.dictionary.import")?.isAccessibilityEnabled() == true, "Dictionary page exposes the Apple file import action")
        selectedDictionaryURL = nil
        let cancelledPicker = press("settings.dictionary.import"); await settle()
        check("SETUI46", cancelledPicker && dictionarySelections == 1 && model.dictionaryImport == nil && model.snapshot.dictionary == [existingAppleWord], "Cancelling the injected file picker leaves existing words unchanged")
        selectedDictionaryURL = appleFixture
        let requestedImport = press("settings.dictionary.import")
        let previewVisible = await wait { model.dictionaryImport != nil && !model.busy && node("settings.dictionary.import-confirm") != nil }
        check("SETUI47", requestedImport && previewVisible && model.dictionaryImportNewCount == 2 && model.dictionaryImport?.duplicateCount == 1 && model.dictionaryImport?.issues.count == 1 && model.snapshot.dictionary.count == 1,
              "Actual import action parses a synthetic Apple plist and previews new, existing, duplicate, and invalid records before writing")
        let reasonsExpanded = press("settings.dictionary.import-issues")
        let reasonVisible = await wait { node("settings.dictionary.import-issue.5") != nil }
        check("SETUI48", reasonsExpanded && reasonVisible, "Preview exposes the skipped record reason")
        if let content = (importWindow.attachedSheet ?? importWindow).contentView,
           let bitmap = content.bitmapImageRepForCachingDisplay(in: content.bounds) {
            content.cacheDisplay(in: content.bounds, to: bitmap)
            let outputIndex = CommandLine.arguments.firstIndex(of: "--output")!
            let imageURL = URL(fileURLWithPath: CommandLine.arguments[outputIndex + 1]).deletingLastPathComponent()
                .appendingPathComponent("settings-ui-tests/apple-import-\(appearance.rawValue).png")
            try bitmap.representation(using: .png, properties: [:])?.write(to: imageURL)
        }
        let cancelledPreview = press("settings.dictionary.import-cancel"); _ = await wait { node("settings.dictionary.import-confirm") == nil }
        check("SETUI49", cancelledPreview && model.dictionaryImport == nil && model.snapshot.dictionary == [existingAppleWord], "Preview cancel does not import any words")
        _ = press("settings.dictionary.import")
        _ = await wait { model.dictionaryImport != nil && !model.busy && node("settings.dictionary.import-confirm") != nil }
        let confirmedImport = press("settings.dictionary.import-confirm")
        let importedState = await wait { model.dictionaryImport == nil && !model.busy && model.snapshot.dictionary.count == 3 && node("settings.dictionary.import-confirm") == nil }
        check("SETUI50", confirmedImport && importedState && model.snapshot.dictionary.contains(existingAppleWord) && model.status.contains("2件を取り込みました"), "Confirm appends new words and keeps the original identity and annotation")
        _ = press("settings.dictionary.import")
        _ = await wait { model.dictionaryImport != nil && !model.busy && node("settings.dictionary.import-confirm") != nil }
        check("SETUI51", model.dictionaryImportNewCount == 0 && node("settings.dictionary.import-confirm")?.isAccessibilityEnabled() == false && model.snapshot.dictionary.count == 3, "Reimporting the same file adds nothing and disables confirmation")
        _ = press("settings.dictionary.import-cancel"); _ = await wait { node("settings.dictionary.import-confirm") == nil }
        let invalidAppleFile = dir.appendingPathComponent("invalid.plist")
        try Data("invalid synthetic file".utf8).write(to: invalidAppleFile)
        selectedDictionaryURL = invalidAppleFile
        _ = press("settings.dictionary.import")
        let importErrorVisible = await wait { !model.dictionaryImportError.isEmpty && node("settings.dictionary.import-error-close") != nil }
        check("SETUI52", importErrorVisible && model.dictionaryImport == nil && model.snapshot.dictionary.count == 3, "Malformed files show an actual error alert without changing the dictionary")
        let closedImportError = press("settings.dictionary.import-error-close"); await settle()
        check("SETUI53", closedImportError && model.dictionaryImportError.isEmpty, "Import error alert can be dismissed")
        let csvFile = dir.appendingPathComponent("words.csv")
        try Data("組織,そしき,社内での呼び方\n\"@変換\n\",へんかん,\n".utf8).write(to: csvFile)
        selectedDictionaryURL = csvFile
        _ = press("settings.dictionary.import")
        let columnsVisible = await wait { !model.busy && node("settings.dictionary.import-column.reading") != nil && node("settings.dictionary.import-replace") != nil }
        await model.assignImportColumns(.init(reading: 1, surface: 0, annotation: 2), hasHeader: false); await settle()
        check("SETUI58", columnsVisible && model.dictionaryImportNewCount == 1 && node("settings.dictionary.import-confirm") != nil, "A CSV file shows its columns, and assigning them again keeps the preview open")
        if let content = (importWindow.attachedSheet ?? importWindow).contentView,
           let bitmap = content.bitmapImageRepForCachingDisplay(in: content.bounds) {
            content.cacheDisplay(in: content.bounds, to: bitmap)
            let outputIndex = CommandLine.arguments.firstIndex(of: "--output")!
            try bitmap.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: CommandLine.arguments[outputIndex + 1])
                .deletingLastPathComponent().appendingPathComponent("settings-ui-tests/csv-import-\(appearance.rawValue).png"))
        }
        check("SETUI64", model.dictionaryImport?.cautions.count == 1 && node("settings.dictionary.import-cautions") != nil, "A word with a line break is pointed out before it is added")
        let replacing = press("settings.dictionary.import-replace"); await settle()
        let counted = model.importReplacesAnnotations && model.dictionaryImportUpdatedKeys == [existingAppleWord.key]
        _ = press("settings.dictionary.import-confirm")
        let csvImported = await wait { model.dictionaryImport == nil && !model.busy && model.snapshot.dictionary.count == 4 }
        check("SETUI59", replacing && counted && csvImported && model.snapshot.dictionary.contains { $0.id == existingAppleWord.id && $0.annotation == "社内での呼び方" },
              "The annotation of a registered word is replaced only when asked")
        check("SETUI60", node("settings.dictionary.export")?.isAccessibilityEnabled() == true, "The dictionary can be written out")
        check("SETUI65", await wait { model.formulaCount == 1 && node("settings.dictionary.export-spreadsheet") != nil }, "A file for spreadsheets is offered when a word looks like a formula")
        dismiss(importWindow)
        for entry in model.snapshot.dictionary { try await store.removeEntry(entry.id) }
        await model.reload()
        let learning = present(.learning, model: model); await settle()
        check("SETUI12", node("settings.learning.enabled") != nil && node("settings.learning.save") != nil && model.learning && model.learnsEverywhere && node("settings.learning.add") == nil, "Learning opens ON for every application")
        check("SETUI18", node("settings.learning.save")?.isAccessibilityEnabled() == false && !model.learningDirty, "Unchanged preferences cannot be saved again")
        let privateKeys = [PrivateInput.enabledKey, PrivateInput.applicationsKey, PrivateInput.dictionaryKey, PrivateInput.snippetsKey]
        let oldPrivate = privateKeys.map { UserDefaults.standard.object(forKey: $0) }
        for key in privateKeys { UserDefaults.standard.removeObject(forKey: key) }
        let learningHasNoPrivate = node("settings.private.enabled") == nil
        let privateWindow = present(.privateInput, model: model); await settle()
        func privacy() -> PrivateInput { PrivateInput(preferences: .standard) }
        let startsOff = privacy() == PrivateInput()
        let switchedOn = press("settings.private.enabled"), withoutWords = press("settings.private.dictionary"), addsPrivate = press("settings.private.add")
        let privateState = await wait { privacy().enabled && !privacy().usesDictionary && privacy().usesSnippets && !privacy().applications.isEmpty }
        let chosenApplication = privacy().applications.first ?? ""
        let removesPrivate = await wait { node("settings.private.remove.\(chosenApplication)") != nil } && press("settings.private.remove.\(chosenApplication)")
        let applicationGone = await wait { !privacy().applications.contains(chosenApplication) }
        check("SETUI69", learningHasNoPrivate && startsOff && switchedOn && withoutWords && addsPrivate && privateState && removesPrivate && applicationGone, "Private input has a page of its own, is off at first, and can be set by hand and for applications")
        for (key, old) in zip(privateKeys, oldPrivate) { if let old { UserDefaults.standard.set(old, forKey: key) } else { UserDefaults.standard.removeObject(forKey: key) } }
        dismiss(privateWindow)
        await settle()
        let narrowed = press("settings.learning.everywhere"); _ = await wait { node("settings.learning.add") != nil }
        let picked = press("settings.learning.add")
        let pickedState = await wait { model.applicationIDs == ["test.selected-app"] && model.learningDirty }
        check("SETUI19", narrowed && picked && pickedState && node("settings.learning.unsaved") != nil, "Application picker updates only the draft and exposes unsaved state")
        let discarded = press("settings.learning.discard"); await settle()
        check("SETUI20", discarded && model.learnsEverywhere && model.applicationIDs.isEmpty && !model.learningDirty && node("settings.learning.save")?.isAccessibilityEnabled() == false, "Discard restores persisted preferences and disables save")
        let toggled = press("settings.learning.everywhere"); _ = await wait { node("settings.learning.advanced") != nil }
        _ = press("settings.learning.advanced")
        _ = await wait { node("settings.learning.applications") != nil }
        let appsFilled = fill("settings.learning.applications", "test.settings-ui")
        await settle(); let learningRevision = model.snapshot.revision; let learningSaved = press("settings.learning.save")
        let learnedState = await wait { model.snapshot.revision > learningRevision && !model.busy && model.learning && !model.learnsEverywhere && model.applications == "test.settings-ui" }
        if !(toggled && appsFilled && learningSaved && learnedState) {
            print("Learning details: toggled=\(toggled) filled=\(appsFilled) saved=\(learningSaved) state=\(learnedState) enabled=\(model.learning) apps=\(model.applications.debugDescription)")
        }
        check("SETUI13", toggled && appsFilled && learningSaved && learnedState, "Learning controls save the allowed application")
        _ = press("settings.learning.advanced"); await settle()
        let sample = try CandidateKey(reading: "そしき", surface: "組織")
        let data = try CandidateKey(reading: "でーた", surface: "データ")
        let historyOnly = try CandidateKey(reading: "りれき", surface: "履歴")
        for key in [sample, data, data, historyOnly] {
            try await store.recordConfirmation(key, application: "test.settings-ui", secure: false)
        }
        // Refreshing the learning page must show new confirmations without saving preferences.
        let openedHistory = press("settings.history.refresh")
        let historyVisible = await wait { node("settings.history.search") != nil && model.filteredHistory.count == 3 }
        check("SETUI38", openedHistory && historyVisible && model.filteredHistory.first?.key == data,
              "Learning shows its history on the same page, reloads saved confirmations, and defaults to frequency order")
        let searchedReading = fill("settings.history.search", "データ"); await settle()
        check("SETUI39", searchedReading && model.filteredHistory.map(\.key) == [data], "Native history search matches a katakana reading")
        let searchedSurface = fill("settings.history.search", "組織"); await settle()
        check("SETUI40", searchedSurface && model.filteredHistory.map(\.key) == [sample], "Native history search also matches surface text")
        let searchedMissing = fill("settings.history.search", "一致なし"); await settle()
        check("SETUI41", searchedMissing && node("settings.history.clear-search") != nil && model.snapshot.statistics.count == 3,
              "No-match state keeps stored history and exposes clear search")
        let cleared = press("settings.history.clear-search"); await settle()
        check("SETUI42", cleared && model.historySearch.isEmpty && model.filteredHistory.count == 3, "Clear search restores the complete list")
        // Capture the actual hosted native view in both appearances, using synthetic history only.
        if let content = learning.contentView, let bitmap = content.bitmapImageRepForCachingDisplay(in: content.bounds) {
            content.cacheDisplay(in: content.bounds, to: bitmap)
            let outputIndex = CommandLine.arguments.firstIndex(of: "--output")!
            let imageURL = URL(fileURLWithPath: CommandLine.arguments[outputIndex + 1]).deletingLastPathComponent()
                .appendingPathComponent("settings-ui-tests/history-\(appearance.rawValue).png")
            try bitmap.representation(using: .png, properties: [:])?.write(to: imageURL)
        }
        // The history is below the learning settings on the same page; its rows are made once they are on screen.
        func table(in view: NSView) -> NSTableView? { view as? NSTableView ?? view.subviews.lazy.compactMap { table(in: $0) }.first }
        if let history = learning.contentView.flatMap({ table(in: $0) }) {
            var inner: NSView? = history.enclosingScrollView
            while let current = inner, let outer = current.superview?.enclosingScrollView, let document = outer.documentView {
                _ = document.scrollToVisible(current.convert(current.bounds, to: document)); inner = outer
            }
        }
        _ = await wait { node("settings.history.delete.りれき.履歴") != nil }
        let removedHistory = press("settings.history.delete.りれき.履歴")
        let removedHistoryState = await wait { model.snapshot.statistics[historyOnly] == nil && !model.busy }
        check("SETUI43", removedHistory && removedHistoryState && model.snapshot.statistics.count == 2 && model.snapshot.statistics[data]?.positiveCount == 2,
              "Individual delete removes only the selected learned word")
        let openedCancel = press("settings.learning.reset-all"); await settle()
        let cancelled = press("settings.learning.cancel-reset"); await settle()
        check("SETUI14", openedCancel && cancelled && node("settings.learning.confirm-reset") == nil && model.snapshot.statistics.count == 2, "Cancel in actual reset confirmation keeps learning data")
        let openedConfirm = press("settings.learning.reset-all"); await settle()
        let confirmed = press("settings.learning.confirm-reset")
        let resetState = await wait { model.snapshot.statistics.isEmpty && !model.busy }
        check("SETUI15", openedConfirm && confirmed && resetState && model.snapshot.rules.count == 1, "Confirmed reset removes statistics while preserving rules")
        await settle()
        check("SETUI44", node("settings.history.empty") != nil && node("settings.history.configure") == nil && node("settings.learning.reset-all")?.isAccessibilityEnabled() == false,
              "Empty history says so and disables clear all")
        dismiss(learning)
        let looks = [CandidateAppearance.transparencyKey, CandidateAppearance.animationKey, CandidateAppearance.marksRegisteredKey]
        let oldLooks = looks.map { UserDefaults.standard.object(forKey: $0) }
        looks.forEach { UserDefaults.standard.removeObject(forKey: $0) }
        let looksWindow = present(.appearance, model: model); await settle()
        if let view = looksWindow.contentView, let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) {
            view.cacheDisplay(in: view.bounds, to: bitmap)
            let outputIndex = CommandLine.arguments.firstIndex(of: "--output")!
            let imageURL = URL(fileURLWithPath: CommandLine.arguments[outputIndex + 1]).deletingLastPathComponent()
                .appendingPathComponent("settings-ui-tests/appearance-\(appearance.rawValue).png")
            try bitmap.representation(using: .png, properties: [:])?.write(to: imageURL)
        }
        let sampleVisible = node("settings.panel.preview") != nil && node("settings.panel.horizontal") == nil
        let slider = node("settings.panel.transparency"), lowered = slider?.accessibilityPerformDecrement() != nil; await settle()
        let animationToggled = press("settings.panel.animation"); await settle()
        let markToggled = press("settings.panel.marksRegistered"); await settle()
        let look = CandidateAppearance(preferences: .standard)
        check("SETUI54", sampleVisible && lowered && look.transparency < 1 && look.transparency > 0.5 && animationToggled && !look.animates && markToggled && !look.marksRegistered, "Panel transparency, animation and the user dictionary mark persist through native controls")
        for (key, value) in zip(looks, oldLooks) {
            if let value { UserDefaults.standard.set(value, forKey: key) } else { UserDefaults.standard.removeObject(forKey: key) }
        }
        dismiss(looksWindow)
        try await store.saveEntry(existingAppleWord); await model.reload()
        let backupWindow = present(.backup, model: model); await settle()
        model.backupEncrypts = false; await settle()
        let exported = press("settings.backup.export"); let written = await wait { !model.busy && FileManager.default.fileExists(atPath: backupURL.path) }
        try await store.removeEntry(existingAppleWord.id); await model.reload()
        let chosen = press("settings.backup.restore"); let shown = await wait { !model.busy && model.backupPreview != nil && node("settings.backup.confirm") != nil }
        check("SETUI61", exported && written && chosen && shown && model.restoreCounts.entries.added == 1 && node("settings.backup.history") == nil && model.snapshot.dictionary.isEmpty,
              "A backup is written, and choosing it shows what would change before anything does")
        model.restoreOptions.settings = false; await settle()
        if let content = (backupWindow.attachedSheet ?? backupWindow).contentView, let bitmap = content.bitmapImageRepForCachingDisplay(in: content.bounds) {
            content.cacheDisplay(in: content.bounds, to: bitmap)
            try bitmap.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: CommandLine.arguments[CommandLine.arguments.firstIndex(of: "--output")! + 1])
                .deletingLastPathComponent().appendingPathComponent("settings-ui-tests/backup-\(appearance.rawValue).png"))
        }
        let restored = press("settings.backup.confirm"); let finished = await wait { model.backupPreview == nil && model.snapshot.dictionary.count == 1 }
        check("SETUI62", restored && finished && model.snapshot.dictionary.first?.annotation == existingAppleWord.annotation, "Restoring brings the word back with its annotation")
        try Data("{}".utf8).write(to: backupURL); _ = press("settings.backup.restore")
        let refusedBackup = await wait { node("settings.backup.error-close") != nil }; let closedBackupError = await wait {
            if model.backupError.isEmpty { return true }
            _ = press("settings.backup.error-close"); return false
        }; await settle()
        check("SETUI63", refusedBackup && closedBackupError && model.backupError.isEmpty && model.snapshot.dictionary.count == 1, "A damaged backup is refused and changes nothing")
        dismiss(backupWindow)
        for entry in model.snapshot.dictionary { try await store.removeEntry(entry.id) }
        await model.reload()
        let oldTable = UserDefaults.standard.object(forKey: RomanTable.preferenceKey)
        UserDefaults.standard.removeObject(forKey: RomanTable.preferenceKey)
        func table() -> RomanTable { RomanTable.decode(UserDefaults.standard.string(forKey: RomanTable.preferenceKey)) }
        let typingWindow = present(.typing, model: model); await settle()
        let added = fill("settings.roman.input", "zs") && fill("settings.roman.output", "☆"); await settle()
        let savedRoman = press("settings.roman.save")
        let romanState = await wait { table().custom == ["zs": "☆"] && node("settings.roman.remove.zs") != nil }
        check("SETUI55", added && savedRoman && romanState && node("settings.roman.error") == nil, "A new sequence is saved and listed")
        _ = fill("settings.roman.input", "k"); _ = fill("settings.roman.output", "ぬ"); await settle(); _ = press("settings.roman.save")
        let refusal = await wait { node("settings.roman.error") != nil }
        check("SETUI56", refusal && table().custom == ["zs": "☆"], "A sequence that hides others is refused with a reason and nothing is saved")
        if let view = typingWindow.contentView, let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) {
            view.cacheDisplay(in: view.bounds, to: bitmap)
            let outputIndex = CommandLine.arguments.firstIndex(of: "--output")!
            let imageURL = URL(fileURLWithPath: CommandLine.arguments[outputIndex + 1]).deletingLastPathComponent()
                .appendingPathComponent("settings-ui-tests/roman-\(appearance.rawValue).png")
            try bitmap.representation(using: .png, properties: [:])?.write(to: imageURL)
        }
        let symbolPickers = ["punctuation", "marks", "brackets", "parentheses", "dash", "slash"].allSatisfy { node("settings.roman.\($0)") != nil }
        let resetRoman = press("settings.roman.reset"); let resetTable = await wait { table() == .standard && node("settings.roman.remove.zs") == nil }
        check("SETUI57", symbolPickers && resetRoman && resetTable, "Symbols can be chosen and everything returns to the standard")
        if let oldTable { UserDefaults.standard.set(oldTable, forKey: RomanTable.preferenceKey) } else { UserDefaults.standard.removeObject(forKey: RomanTable.preferenceKey) }
        dismiss(typingWindow)
        let oldSnippets = UserDefaults.standard.object(forKey: SnippetLibrary.preferenceKey)
        UserDefaults.standard.removeObject(forKey: SnippetLibrary.preferenceKey)
        func snippets() -> [Snippet] { SnippetLibrary.decode(UserDefaults.standard.string(forKey: SnippetLibrary.preferenceKey)).snippets }
        let snippetWindow = present(.snippets, model: model); await settle()
        let startsEmpty = node("settings.snippet.start") != nil
        let filledSnippet = fill("settings.snippet.name", "レビュー依頼") && fill("settings.snippet.command", ";review") && fill("settings.snippet.text", "以下をレビューしてください。\n\n- 安全性"); await settle()
        let savedSnippet = press("settings.snippet.save")
        let listed = await wait { snippets().count == 1 && node("settings.snippet.edit.レビュー依頼") != nil }
        check("SETUI66", startsEmpty && filledSnippet && savedSnippet && listed && snippets().first?.command == "review" && snippets().first?.text == "以下をレビューしてください。\n\n- 安全性", "A snippet is saved with its lines and command, and listed")
        _ = fill("settings.snippet.name", "別の文"); _ = fill("settings.snippet.command", "review"); _ = fill("settings.snippet.text", "別"); await settle(); _ = press("settings.snippet.save")
        let refusedSnippet = await wait { node("settings.snippet.error") != nil }
        check("SETUI67", refusedSnippet && snippets().count == 1, "A command that is taken is refused with a reason and nothing is saved")
        if let view = snippetWindow.contentView, let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) {
            view.cacheDisplay(in: view.bounds, to: bitmap)
            let outputIndex = CommandLine.arguments.firstIndex(of: "--output")!
            try bitmap.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: CommandLine.arguments[outputIndex + 1]).deletingLastPathComponent()
                .appendingPathComponent("settings-ui-tests/snippets-\(appearance.rawValue).png"))
        }
        // The copies have a page of their own, which the snippets page points to.
        let snippetsHaveNoClipboard = node("settings.clipboard.enabled") == nil
        let opensClipboard = press("settings.snippet.open-clipboard")
        let clipboardShown = await wait { node("settings.clipboard.enabled") != nil && node("settings.snippet.save") == nil }
        check("SETUI72", snippetsHaveNoClipboard && opensClipboard && clipboardShown, "Snippets point to the copies, which are set on a page of their own")
        let collectsNothing = !clipboard.collects && node("settings.clipboard.clear") == nil
        copied.readsFreely = false; let turnedOn = press("settings.clipboard.enabled"); let warned = await wait { clipboard.collects && node("settings.clipboard.blocked") != nil }
        copied.readsFreely = true; copied.copy("一つ目"); let first = await wait { clipboard.history.items.count == 1 }
        copied.copy("二つ目"); let second = await wait { clipboard.history.items.count == 2 && node("settings.clipboard.remove.1") != nil }
        _ = press("settings.clipboard.remove.0"); let removedCopy = await wait { clipboard.history.items.map(\.text) == ["一つ目"] }
        _ = press("settings.clipboard.clear"); let emptied = await wait { clipboard.history.items.isEmpty && node("settings.clipboard.clear") == nil }
        copied.copy("三つ目"); let third = await wait { clipboard.history.items.count == 1 }
        // Made-up copies, looked for in the list as after ";cp".
        copied.copy("https://example.com/docs"); _ = await wait { clipboard.history.items.count == 2 }
        copied.copy("meeting room B-2"); _ = await wait { clipboard.history.items.count == 3 }
        copied.copy("Meeting notes for Monday"); _ = await wait { clipboard.history.items.count == 4 && node("settings.clipboard.search") != nil }
        let searchedCopies = fill("settings.clipboard.search", "MEETING")
        let narrowedCopies = await wait { clipboard.shownItems.count == 2 && node("settings.clipboard.remove.1") != nil && node("settings.clipboard.remove.2") == nil }
        _ = press("settings.clipboard.hides"); let hiddenStillFound = await wait { clipboard.hidesPreview && clipboard.shownItems.count == 2 && node("settings.clipboard.remove.1") != nil }
        _ = press("settings.clipboard.hides"); _ = await wait { !clipboard.hidesPreview }
        _ = fill("settings.clipboard.search", "一致なし"); let noMatch = await wait { clipboard.shownItems.isEmpty && node("settings.clipboard.no-match") != nil }
        _ = press("settings.clipboard.clear-search"); let unfiltered = await wait { clipboard.search.isEmpty && node("settings.clipboard.remove.3") != nil }
        _ = fill("settings.clipboard.search", "meeting"); _ = await wait { clipboard.shownItems.count == 2 }
        if let view = snippetWindow.contentView, let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) {
            view.cacheDisplay(in: view.bounds, to: bitmap)
            try bitmap.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: CommandLine.arguments[CommandLine.arguments.firstIndex(of: "--output")! + 1]).deletingLastPathComponent()
                .appendingPathComponent("settings-ui-tests/clipboard-search-\(appearance.rawValue).png"))
        }
        _ = press("settings.clipboard.remove.0"); let removedFound = await wait { clipboard.history.items.map(\.text) == ["meeting room B-2", "https://example.com/docs", "三つ目"] }
        _ = press("settings.clipboard.clear"); let clearedAll = await wait { clipboard.history.items.isEmpty && clipboard.search.isEmpty }
        check("SETUI75", searchedCopies && narrowedCopies && hiddenStillFound && noMatch && unfiltered && removedFound && clearedAll, "The copies are searched like after ;cp, hidden previews included, and deleting all clears what the search does not show")
        _ = press("settings.clipboard.enabled"); let forgotten = await wait { !clipboard.collects && clipboard.history.items.isEmpty }
        check("SETUI70", collectsNothing && turnedOn && warned && first && second && removedCopy && emptied && third && forgotten, "Copies are kept only when asked for, can be deleted, and are gone when it is turned off")
        for (key, old) in zip(clipboardKeys, oldClipboard) { if let old { UserDefaults.standard.set(old, forKey: key) } else { UserDefaults.standard.removeObject(forKey: key) } }
        let oldProfiles = UserDefaults.standard.object(forKey: ApplicationProfiles.preferenceKey)
        UserDefaults.standard.removeObject(forKey: ApplicationProfiles.preferenceKey)
        func profiles() -> [ApplicationProfile] { ApplicationProfiles.decode(UserDefaults.standard.string(forKey: ApplicationProfiles.preferenceKey)).profiles }
        dismiss(snippetWindow); let applicationWindow = present(.applications, model: model); await settle()
        let addsProfile = press("settings.profile.add")
        let addedProfile = await wait { profiles() == [ApplicationProfile(application: "test.selected-app")] && node("settings.profile.live.test.selected-app") != nil }
        let everyChoice = ["suggestions", "live", "corrections", "starts", "order", "dictionary", "english", "kaomoji", "field-words"].allSatisfy { node("settings.profile.\($0).test.selected-app") != nil }
        if let view = applicationWindow.contentView, let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) {
            view.cacheDisplay(in: view.bounds, to: bitmap)
            try bitmap.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: CommandLine.arguments[CommandLine.arguments.firstIndex(of: "--output")! + 1]).deletingLastPathComponent()
                .appendingPathComponent("settings-ui-tests/applications-\(appearance.rawValue).png"))
        }
        _ = press("settings.profile.remove.test.selected-app"); let removedProfile = await wait { profiles().isEmpty && node("settings.profile.live.test.selected-app") == nil }
        check("SETUI71", addsProfile && addedProfile && everyChoice && removedProfile, "An application gets settings of its own, which follow all others until chosen, and loses them again")
        if let oldProfiles { UserDefaults.standard.set(oldProfiles, forKey: ApplicationProfiles.preferenceKey) } else { UserDefaults.standard.removeObject(forKey: ApplicationProfiles.preferenceKey) }
        dismiss(applicationWindow); let snippetsAgain = present(.snippets, model: model); await settle()
        let editsSnippet = press("settings.snippet.edit.レビュー依頼"); await settle()
        _ = fill("settings.snippet.name", "確認依頼"); await settle(); _ = press("settings.snippet.save")
        let changedSnippet = await wait { snippets().map(\.name) == ["確認依頼"] && node("settings.snippet.delete.確認依頼") != nil }
        _ = press("settings.snippet.delete.確認依頼"); let removedSnippet = await wait { snippets().isEmpty && node("settings.snippet.start") != nil }
        check("SETUI68", editsSnippet && changedSnippet && removedSnippet, "A snippet can be changed and deleted")
        if let oldSnippets { UserDefaults.standard.set(oldSnippets, forKey: SnippetLibrary.preferenceKey) } else { UserDefaults.standard.removeObject(forKey: SnippetLibrary.preferenceKey) }
        dismiss(snippetsAgain)
        let storageWindow = present(.privateInput, model: model); await settle()
        let storageLabels = elements().compactMap { $0.accessibilityLabel() }
        dismiss(storageWindow)
        let aboutWindow = present(.updates, model: model); await settle()
        let aboutLabels = elements().compactMap { $0.accessibilityLabel() }
        dismiss(aboutWindow)
        check("SETUI16", storageLabels.contains { $0.contains("保存フォルダを開く") } && aboutLabels.contains { $0.contains("第三者ライセンスを開く") }, "Storage and license links are accessible; tests do not open external apps")
        let privacy = present(.input, model: model); await settle()
        let oldSuggestions = UserDefaults.standard.object(forKey: "AutomaticSuggestionsEnabled")
        let initialSuggestions = oldSuggestions as? Bool ?? true
        let suggestionsToggled = press("settings.automatic-suggestions"); await settle()
        let suggestionsChanged = (UserDefaults.standard.object(forKey: "AutomaticSuggestionsEnabled") as? Bool) == !initialSuggestions
        let suggestionsRestored = press("settings.automatic-suggestions"); await settle()
        check("SETUI26", suggestionsToggled && suggestionsChanged && suggestionsRestored && UserDefaults.standard.bool(forKey: "AutomaticSuggestionsEnabled") == initialSuggestions, "Automatic suggestions default ON and persist independently of live conversion")
        if let oldSuggestions { UserDefaults.standard.set(oldSuggestions, forKey: "AutomaticSuggestionsEnabled") }
        else { UserDefaults.standard.removeObject(forKey: "AutomaticSuggestionsEnabled") }
        let oldCorrections = UserDefaults.standard.object(forKey: Misreading.preferenceKey), initialCorrections = oldCorrections as? Bool ?? true
        let correctionsToggled = press("settings.correction-candidates"); await settle()
        check("SETUI26B", correctionsToggled && (UserDefaults.standard.object(forKey: Misreading.preferenceKey) as? Bool) == !initialCorrections, "Correction candidates default ON and can be switched off")
        if let oldCorrections { UserDefaults.standard.set(oldCorrections, forKey: Misreading.preferenceKey) }
        else { UserDefaults.standard.removeObject(forKey: Misreading.preferenceKey) }
        let oldFieldWords = UserDefaults.standard.object(forKey: Preferences.fieldWords.key); UserDefaults.standard.removeObject(forKey: Preferences.fieldWords.key)
        let fieldWordsToggled = press("settings.field-words"); await settle()
        let fieldWordsOn = (UserDefaults.standard.object(forKey: Preferences.fieldWords.key) as? Bool) == true
        check("SETUI76", !Preferences.fieldWords.defaultValue && fieldWordsToggled && fieldWordsOn, "Completing words of the field is off until it is turned on")
        if let oldFieldWords { UserDefaults.standard.set(oldFieldWords, forKey: Preferences.fieldWords.key) } else { UserDefaults.standard.removeObject(forKey: Preferences.fieldWords.key) }
        let oldBrackets = UserDefaults.standard.object(forKey: Preferences.closingBrackets.key); UserDefaults.standard.removeObject(forKey: Preferences.closingBrackets.key)
        let bracketsToggled = press("settings.closing-brackets"); await settle()
        let bracketsOn = (UserDefaults.standard.object(forKey: Preferences.closingBrackets.key) as? Bool) == true
        check("SETUI77", !Preferences.closingBrackets.defaultValue && bracketsToggled && bracketsOn, "Preferring the matching closing bracket is off until it is turned on")
        if let oldBrackets { UserDefaults.standard.set(oldBrackets, forKey: Preferences.closingBrackets.key) } else { UserDefaults.standard.removeObject(forKey: Preferences.closingBrackets.key) }
        let liveKeys = [LiveConversionMode.key]
        let oldLive = liveKeys.map { UserDefaults.standard.object(forKey: $0) }
        liveKeys.forEach { UserDefaults.standard.removeObject(forKey: $0) }
        dismiss(privacy)
        let live = present(.input, model: model); await settle()
        func segments(in view: NSView) -> NSSegmentedControl? {
            view as? NSSegmentedControl ?? view.subviews.lazy.compactMap { segments(in: $0) }.first
        }
        let control = live.contentView.flatMap { segments(in: $0) }
        let startsLearned = control?.segmentCount == 3 && control?.selectedSegment == 1
        var stored: [String?] = []
        for index in [0, 2, 1] {
            control?.selectedSegment = index
            if let control { _ = control.sendAction(control.action, to: control.target) }
            await settle(); stored.append(UserDefaults.standard.string(forKey: LiveConversionMode.key))
        }
        check("SETUI25", startsLearned && stored == ["off", "always", "learned"], "Live conversion starts with learned words only and each choice persists")
        for (key, value) in zip(liveKeys, oldLive) {
            if let value { UserDefaults.standard.set(value, forKey: key) } else { UserDefaults.standard.removeObject(forKey: key) }
        }
        let oldShortcuts = UserDefaults.standard.object(forKey: CandidateShortcuts.preferenceKey)
        UserDefaults.standard.set(CandidateShortcuts.defaults.encoded(), forKey: CandidateShortcuts.preferenceKey); await settle()
        func shortcutValue() -> CandidateShortcuts { CandidateShortcuts.decode(UserDefaults.standard.string(forKey: CandidateShortcuts.preferenceKey)) }
        func recorder(_ id: String) -> NSButton? {
            elements().compactMap { $0.value as? NSButton }.first { $0.accessibilityIdentifier() == id }
        }
        func record(_ id: String, code: UInt16, modifiers: NSEvent.ModifierFlags) async -> Bool {
            guard let button = recorder(id), let window = button.window else { return false }
            window.makeKeyAndOrderFront(nil); NSApp.activate(ignoringOtherApps: true); _ = NSRunningApplication.current.activate(options: [.activateAllWindows]); window.makeKey(); await settle()
            button.performClick(nil)
            guard window.firstResponder === button, let event = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0, windowNumber: window.windowNumber, context: nil, characters: "", charactersIgnoringModifiers: "", isARepeat: false, keyCode: code) else { return false }
            button.keyDown(with: event); return true
        }
        check("SETUI27", recorder("settings.shortcuts.block")?.title == "⌃⌫" && recorder("settings.shortcuts.undo")?.title == "⌃Z", "Shortcut recorders expose the default two-key bindings")
        if let button = recorder("settings.shortcuts.block") { _ = button.scrollToVisible(button.bounds) }; await settle()
        func exposedRecorders() -> Set<String> {
            var pending: [(AXUIElement,Int)] = [(AXUIElementCreateApplication(getpid()),0)], seen = Set<CFHashCode>(), identifiers = Set<String>(), visited = 0
            while !pending.isEmpty, visited < 500 {
                let (element,depth) = pending.removeFirst()
                guard seen.insert(CFHash(element)).inserted else { continue }; visited += 1
                var raw: CFTypeRef?
                if AXUIElementCopyAttributeValue(element,kAXIdentifierAttribute as CFString,&raw) == .success, let id = raw as? String, id.hasPrefix("settings.shortcuts.") { identifiers.insert(id) }
                if depth < 25, AXUIElementCopyAttributeValue(element,kAXChildrenAttribute as CFString,&raw) == .success, let children = raw as? [AXUIElement] { pending += children.map { ($0,depth+1) } }
            }
            return identifiers
        }
        check("SETUI36", exposedRecorders().isSuperset(of:["settings.shortcuts.block","settings.shortcuts.undo"]), "Shortcut recorders are exposed through the actual AX tree, not just internal view inspection")
        let customBlock = await record("settings.shortcuts.block", code: 51, modifiers: .shift); await settle()
        check("SETUI28", customBlock && shortcutValue().block == CandidateShortcut(code:51,modifiers:.shift), "Actual native recorder stores a replacement key combination")
        check("SETUI37", recorder("settings.shortcuts.block")?.accessibilityValue() as? String == "⇧⌫", "The configured key is announced as the recorder accessibility value")
        let customUndo = await record("settings.shortcuts.undo", code: 6, modifiers: [.control,.shift]); await settle()
        let savedShortcuts = shortcutValue()
        check("SETUI29", customUndo && savedShortcuts.undo == CandidateShortcut(code:6,modifiers:[.control,.shift]), "Undo can be configured independently")
        _ = await record("settings.shortcuts.block", code:6, modifiers:[.control,.shift]); await settle()
        check("SETUI30", shortcutValue() == savedShortcuts && node("settings.shortcuts.error") != nil, "Duplicate actions are rejected without replacing the persisted configuration")
        _ = await record("settings.shortcuts.block", code:0, modifiers:[]); await settle()
        check("SETUI31", shortcutValue() == savedShortcuts && node("settings.shortcuts.error") != nil, "Ordinary typing cannot become an accidental destructive shortcut")
        _ = await record("settings.shortcuts.block", code:53, modifiers:[]); await settle()
        check("SETUI32", shortcutValue() == savedShortcuts && recorder("settings.shortcuts.block")?.title == "⇧⌫", "Escape cancels recording and retains the prior shortcut")
        if let button = recorder("settings.shortcuts.block") { button.performClick(nil); _ = button.window?.makeFirstResponder(nil) }
        check("SETUI33", recorder("settings.shortcuts.block")?.title == "⇧⌫" && shortcutValue() == savedShortcuts, "Leaving the recorder cancels capture")
        dismiss(live)
        let reloadedShortcuts = present(.input, model: model); await settle()
        check("SETUI34", recorder("settings.shortcuts.block")?.title == "⇧⌫" && recorder("settings.shortcuts.undo")?.title == "⌃⇧Z", "A newly opened settings window reloads persisted bindings")
        let resetShortcuts = press("settings.shortcuts.reset"); await settle()
        check("SETUI35", resetShortcuts && shortcutValue() == .defaults && recorder("settings.shortcuts.block")?.title == "⌃⌫", "Reset restores both default shortcuts")
        if let button = recorder("settings.keys.confirm") { _ = button.scrollToVisible(button.bounds) }; await settle()
        let addedKey = await record("settings.keys.confirm", code: 46, modifiers: .control); await settle()
        check("SETUI38", addedKey && shortcutValue().keys == [.confirm: CandidateShortcut(code: 46, modifiers: .control)] && recorder("settings.keys.confirm")?.title == "⌃M", "A key can be added to an input action")
        let withKey = shortcutValue()
        for (code, modifiers) in [(UInt16(46), NSEvent.ModifierFlags.control), (0, []), (12, .command), (51, .control)] {
            let recorded = await record("settings.keys.cancel", code: code, modifiers: modifiers); await settle()
            let explained = await wait { node("settings.keys.notice") != nil }
            check("SETUI39", recorded && explained && shortcutValue() == withKey, "A key that is taken, types or belongs to the application is refused with a reason (key \(code), recorded \(recorded), kept \(shortcutValue() == withKey))")
        }
        if let button = recorder("settings.keys.convert") { _ = button.scrollToVisible(button.bounds) }; await settle()
        _ = await record("settings.keys.convert", code: 38, modifiers: .control); await settle()
        if let view = recorder("settings.keys.convert")?.window?.contentView, let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) {
            view.cacheDisplay(in: view.bounds, to: bitmap)
            try bitmap.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: CommandLine.arguments[CommandLine.arguments.firstIndex(of: "--output")! + 1])
                .deletingLastPathComponent().appendingPathComponent("settings-ui-tests/keys-\(appearance.rawValue).png"))
        }
        check("SETUI40", shortcutValue().keys[.convert] == CandidateShortcut(code: 38, modifiers: .control) && node("settings.keys.notice") != nil, "Taking over a standard key is allowed and pointed out")
        _ = press("settings.shortcuts.reset"); await settle()
        check("SETUI41", shortcutValue().keys.count == 2, "Resetting the candidate shortcuts keeps the added keys")
        let removedKey = press("settings.keys.remove.confirm"); await settle()
        check("SETUI42", removedKey && Array(shortcutValue().keys.keys) == [.convert], "One added key can be removed")
        let clearedKeys = press("settings.keys.reset"); await settle()
        check("SETUI43", clearedKeys && shortcutValue() == .defaults && recorder("settings.keys.convert")?.title == "追加…", "All added keys can be removed together")
        dismiss(reloadedShortcuts)
        if let oldShortcuts { UserDefaults.standard.set(oldShortcuts, forKey:CandidateShortcuts.preferenceKey) }
        else { UserDefaults.standard.removeObject(forKey:CandidateShortcuts.preferenceKey) }
        let unavailable = SettingsModel(store: nil), missing = present(.rules, model: unavailable); await settle()
        check("SETUI17", unavailable.statusIsError && node("settings.status") != nil && node("settings.rule.save")?.isAccessibilityEnabled() == false, "Unavailable storage is reported by the actual view with save disabled")
        dismiss(missing)
        let updateDriver = SettingsUpdateDriver()
        let updates = UpdateModel(driver: updateDriver, isInputBusy: { updateDriver.busy }, quietPeriod: .zero)
        let updateWindow = present(.updates, model: model, updates: updates); await settle()
        check("SETUI21", node("settings.updates.install")?.isAccessibilityEnabled() == false && node("settings.updates.check") != nil, "Updates has status/check controls and no install action without a download")
        updateDriver.onEvent?(.ready("2")); await settle()
        let installRequested = press("settings.updates.install"); await settle()
        check("SETUI22", installRequested && updates.waitingForInput && updateDriver.installs == 0 && node("settings.updates.postpone") != nil, "Apply waits for input and exposes postpone without restarting")
        let postponed = press("settings.updates.postpone"); await settle()
        check("SETUI23", postponed && updates.isReady && !updates.waitingForInput && updateDriver.installs == 0, "Postpone retains the downloaded update")
        updateDriver.busy = false; updates.activityChanged()
        let applied = press("settings.updates.install")
        let installed = await wait { updateDriver.installs == 1 }
        check("SETUI24", applied && installed && updates.isInstalling, "Idle apply invokes the injected installer exactly once")
        check("SETUI73", SettingsSection.allCases.allSatisfy { node("settings.section.\($0.rawValue)") != nil }, "Every section is listed in the sidebar")
        dismiss(updateWindow)
        // Pictures of every section, for looking over the whole window: as large as the test window, and tall enough for the whole page.
        let idleUpdates = UpdateModel(driver: SettingsUpdateDriver(), isInputBusy: { false }, quietPeriod: .zero)
        let pictureModel = SettingsModel(store: store); await pictureModel.reload()
        for section in SettingsSection.allCases {
            for tall in [false, true] {
                let window = present(section, model: pictureModel, updates: idleUpdates)
                if tall { window.styleMask = [.borderless]; window.setFrame(NSRect(x: 0, y: 0, width: 900, height: 1800), display: true) }
                await settle(); await settle()
                if let view = window.contentView, let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) {
                    view.cacheDisplay(in: view.bounds, to: bitmap)
                    try bitmap.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: CommandLine.arguments[CommandLine.arguments.firstIndex(of: "--output")! + 1])
                        .deletingLastPathComponent().appendingPathComponent("settings-ui-tests/section-\(section.rawValue)\(tall ? "-full" : "")-\(appearance.rawValue).png"))
                }
                dismiss(window)
            }
        }
        await store.close(); try FileManager.default.removeItem(at: dir)
    }
    return checks
}
@MainActor final class SettingsTestDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        Task { @MainActor in
    do {
        let checks = try await runTests()
        let encoder = JSONEncoder(); encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        if let index = CommandLine.arguments.firstIndex(of: "--output"), CommandLine.arguments.indices.contains(index + 1) {
            try encoder.encode(checks).write(to: URL(fileURLWithPath: CommandLine.arguments[index + 1]), options: .atomic)
        }
        for check in checks where !check.passed { print("FAIL \(check.id) [\(check.appearance)]: \(check.detail)") }
        print("Settings UI: \(checks.filter(\.passed).count)/\(checks.count) checks passed")
        exit(checks.allSatisfy(\.passed) ? 0 : 1)
    } catch { print("Settings UI setup failed: \(error)"); exit(1) }
        }
    }
}
let app = NSApplication.shared
app.setActivationPolicy(.regular)
let delegate = SettingsTestDelegate()
app.delegate = delegate
withExtendedLifetime(delegate) { app.run() }
