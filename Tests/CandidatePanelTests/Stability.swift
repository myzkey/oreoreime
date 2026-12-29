import AppKit
import Domain

/// The layout setting, changed while the panel is open; closing restores it.
@MainActor var panelIsHorizontal = false
@MainActor extension CandidatePanel {
    func toggleLayout() { panelIsHorizontal.toggle(); redisplay() }
    func close() { hide(); panelIsHorizontal = false }
}

/// Runs the production panel inside disposable AppKit processes. No keyboard
/// events or input-source changes are sent to the user's applications.
@MainActor private final class RowRequestAudit: NSObject, NSTableViewDelegate {
    let original: any NSTableViewDelegate
    var invalidRequests = 0
    init(_ original: any NSTableViewDelegate) { self.original = original }
    func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? {
        original.tableView?(tableView, rowViewForRow: row) ?? nil
    }
    func tableView(_ tableView: NSTableView, viewFor column: NSTableColumn?, row: Int) -> NSView? {
        let actual = tableView.dataSource?.numberOfRows?(in: tableView) ?? 0
        if !(0..<actual).contains(row) {
            invalidRequests += 1
            fputs("STALE_ROW requested=\(row) datasource=\(actual) cached=\(tableView.numberOfRows)\n", stderr)
            fflush(stderr)
        }
        return original.tableView?(tableView, viewFor: column, row: row) ?? nil
    }
}

@MainActor private func settlePanel(_ window: NSWindow) {
    window.contentView?.layoutSubtreeIfNeeded()
    window.displayIfNeeded()
    RunLoop.current.run(until: Date().addingTimeInterval(0.002))
}

@MainActor func runCandidateStabilityCase(_ name: String) throws {
    NSApp.finishLaunching()
    let candidates = try (0..<20).map {
        Candidate(key: try CandidateKey(reading: "そしき", surface: "再現候補\($0 + 1)"),
                  span: TextSpan(count: 3), engineRank: $0)
    }
    let panel = CandidatePanel(appearance: { CandidateAppearance(horizontal: panelIsHorizontal) })
    panel.show(candidates: candidates, selected: 0, reading: "そしき", caret: nil, message: nil)
    guard let window = NSApp.windows.first(where: { $0.identifier?.rawValue == "OreoreIME.Candidates" && $0.isVisible }),
          let content = window.contentView,
          let table = descendants(content).compactMap({ $0 as? NSTableView }).first,
          let delegate = table.delegate else { throw StabilityFailure("Panel/table unavailable") }
    let audit = RowRequestAudit(delegate)
    table.delegate = audit
    settlePanel(window)
    let previousLastRow = table.numberOfRows - 1
    var choices: [Int] = []
    panel.onChoose = { choices.append($0) }
    defer { panel.close(); table.delegate = delegate }
    switch name {
    case "hidden-table":
        panel.close()
        settlePanel(window)
        guard table.numberOfRows == 0, panel.numberOfRows(in: table) == 0 else {
            throw StabilityFailure("Hidden panel retained \(table.numberOfRows) cached rows after its data source became empty")
        }
    case "stale-row":
        // The row was valid in the last layout. Deliver that delayed delegate
        // request after hiding, as an outstanding AppKit draw may do.
        guard previousLastRow >= 0 else { throw StabilityFailure("No initial rows") }
        panel.close()
        let view = audit.tableView(table, viewFor: table.tableColumns[0], row: previousLastRow)
        guard view == nil, table.numberOfRows == 0 else {
            throw StabilityFailure("A stale draw returned a cell or the table still retained old rows")
        }
    case "invalid-row":
        for row in [-1, table.numberOfRows, Int.max] {
            guard audit.tableView(table, viewFor: table.tableColumns[0], row: row) == nil,
                  panel.selectLineIndex(row) == nil, panel.selectLine(row) == nil,
                  panel.menuForRow(row) == nil else {
                throw StabilityFailure("Out-of-range row produced a cell, selection or action")
            }
        }
        guard panel.selectionMatches(0), choices.isEmpty else { throw StabilityFailure("Invalid rows changed selection") }
    case "shrink-visible":
        panel.show(candidates: Array(candidates.prefix(2)), selected: 1, reading: "そしき", caret: nil, message: nil)
        settlePanel(window)
        guard window.isVisible, table.numberOfRows == 2, audit.invalidRequests == 0,
              audit.tableView(table, viewFor: table.tableColumns[0], row: previousLastRow) == nil,
              panel.selectionMatches(1) else {
            throw StabilityFailure("Shrinking a visible table retained an old row or invalidated selection")
        }
    case "stale-replacement", "stale-after-reshow":
        panel.toggleLayout(); settlePanel(window)
        func firstButton() -> NSButton? {
            descendants(content).compactMap { $0 as? NSButton }.first {
                $0.accessibilityIdentifier() == "OreoreIME.candidate.horizontal.1"
            }
        }
        guard let stale = firstButton() else { throw StabilityFailure("Horizontal candidate unavailable") }
        if name == "stale-after-reshow" { panel.close() }
        let replacement = name == "stale-replacement" ? Array(candidates.reversed()) : candidates
        panel.show(candidates: replacement, selected: 0, reading: "そしき", caret: nil, message: nil)
        if name == "stale-after-reshow" { panel.toggleLayout() }
        settlePanel(window)
        stale.performClick(nil)
        guard choices.isEmpty else { throw StabilityFailure("Old button selected a replacement or a new session") }
        guard let current = firstButton() else { throw StabilityFailure("Replacement button unavailable") }
        current.performClick(nil)
        guard choices == [0], panel.selectionMatches(0) else { throw StabilityFailure("Current candidate was incorrectly rejected") }
    case "empty-reading":
        panel.show(candidates: candidates, selected: 0, reading: "", caret: nil, message: nil)
        panel.toggleLayout(); panel.scrollPage(1); settlePanel(window)
        guard !window.isVisible, table.numberOfRows == 0, !panel.select(0), choices.isEmpty else {
            throw StabilityFailure("Empty composition retained a visible or actionable candidate")
        }
    case "repeated-hide":
        for _ in 0..<10 { panel.close(); settlePanel(window) }
        guard table.numberOfRows == 0, !window.isVisible, !panel.select(0), panel.selectLineIndex(0) == nil else {
            throw StabilityFailure("Repeated hide resurrected cached rows or selection")
        }
    case "invalid-selection":
        for (selection, expected) in [(Int.min, 0), (Int.max, candidates.count - 1)] {
            panel.show(candidates: candidates, selected: selection, reading: "そしき", caret: nil, message: nil)
            settlePanel(window)
            guard panel.selectionMatches(expected), table.selectedRow >= 0,
                  table.selectedRow < table.numberOfRows else { throw StabilityFailure("Invalid selection was not clamped safely") }
        }
    case "stale-horizontal":
        panel.toggleLayout()
        settlePanel(window)
        guard let button = descendants(content).compactMap({ $0 as? NSButton }).first(where: {
            $0.accessibilityIdentifier() == "OreoreIME.candidate.horizontal.1"
        }) else { throw StabilityFailure("Horizontal candidate unavailable") }
        panel.show(candidates: candidates, selected: 8, reading: "そしき", caret: nil, message: nil)
        settlePanel(window)
        button.performClick(nil)
        guard choices.isEmpty, panel.selectionMatches(8) else {
            throw StabilityFailure("Detached old button selected a different candidate: \(choices)")
        }
    case "shrink-stress":
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            NSApp.appearance = NSAppearance(named: appearance)
            for _ in 0..<100 {
                for count in [20, 2, 1, 0, 17, 1] {
                    let pool = Array(candidates.prefix(count))
                    let selected = max(0, count - 1)
                    panel.show(candidates: pool, selected: selected, reading: "そしき", caret: nil,
                               message: count == 2 ? "検証用メッセージ" : nil)
                    settlePanel(window)
                    let expected = count == 0 ? 1 : (selected % 8) + 1
                    guard table.numberOfRows == expected, panel.numberOfRows(in: table) == expected,
                          panel.selectionMatches(selected) else {
                        throw StabilityFailure("Row/selection mismatch for candidate count \(count)")
                    }
                    if count == 17 { panel.toggleLayout(); settlePanel(window); panel.toggleLayout() }
                    panel.close()
                    settlePanel(window)
                    guard table.numberOfRows == 0 else { throw StabilityFailure("Hide left cached rows during stress") }
                }
            }
        }
        guard audit.invalidRequests == 0 else {
            throw StabilityFailure("AppKit issued \(audit.invalidRequests) invalid rows; guards must not conceal inconsistent table state")
        }
    default: throw StabilityFailure("Unknown stability case")
    }
    print("PASS \(name)")
}

private struct StabilityFailure: Error, CustomStringConvertible {
    let description: String
    init(_ description: String) { self.description = description }
}

@MainActor func runCandidateStabilityTests() throws -> [Check] {
    let directory = URL(fileURLWithPath: "build/qa/candidate-panel-stability", isDirectory: true)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    var results: [Check] = []
    for name in ["hidden-table", "stale-row", "invalid-row", "shrink-visible", "stale-horizontal",
                 "stale-replacement", "stale-after-reshow", "empty-reading", "repeated-hide", "invalid-selection", "shrink-stress"] {
        let log = directory.appendingPathComponent(name + ".log")
        FileManager.default.createFile(atPath: log.path, contents: nil)
        let handle = try FileHandle(forWritingTo: log)
        let process = Process()
        process.executableURL = Bundle.main.executableURL
        process.arguments = ["--stability-case", name]
        process.standardOutput = handle; process.standardError = handle
        try process.run(); process.waitUntilExit(); try handle.close()
        let output = try String(contentsOf: log, encoding: .utf8)
        let passed = process.terminationReason == .exit && process.terminationStatus == 0 && output.contains("PASS " + name)
        results.append(Check(id: "STABILITY-" + name, appearance: "AppKit", passed: passed,
                             detail: "Isolated production panel; status \(process.terminationStatus); log \(log.lastPathComponent)"))
    }
    return results
}
