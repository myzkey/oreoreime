import AppKit
import Domain

@MainActor final class PreviewDelegate: NSObject, NSApplicationDelegate {
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
}
let app = NSApplication.shared
app.setActivationPolicy(.regular)
app.appearance = NSAppearance(named: CommandLine.arguments.contains("--light") ? .aqua : .darkAqua)
let delegate = PreviewDelegate()
app.delegate = delegate
let menu = NSMenu()
let application = NSMenuItem(); let applicationMenu = NSMenu()
applicationMenu.addItem(withTitle: "プレビューを終了", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
application.submenu = applicationMenu; menu.addItem(application)
let file = NSMenuItem(); let fileMenu = NSMenu(title: "ファイル")
fileMenu.addItem(withTitle: "閉じる", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
file.submenu = fileMenu; menu.addItem(file); app.mainMenu = menu
let candidates = try ["組織", "祖式", "ソ式", "阻止機", "阻止期", "曹式", "素子機", "素子期", "曽式"].enumerated().map {
    Candidate(key: try CandidateKey(reading: "そしき", surface: $0.element), span: TextSpan(count: 3), engineRank: $0.offset)
}
let panel = CandidatePanel(preview: true)
var visibleCandidates = candidates
var previousCandidates: [Candidate]?
panel.setSuggestionMode(true)
panel.onChoose = { [weak panel] index in
    panel?.setSuggestionMode(false)
    panel?.show(candidates: visibleCandidates, selected: index, reading: "そしき", caret: nil, message: nil)
}
panel.onRule = { [weak panel] id, kind in
    guard kind == .block, let candidate = visibleCandidates.first(where: { $0.id == id }) else { return }
    previousCandidates = visibleCandidates
    visibleCandidates.removeAll { $0.id == id }
    panel?.setUndoAvailable(true)
    panel?.show(candidates: visibleCandidates, selected: 0, reading: "そしき", caret: nil, message: "「\(candidate.key.surface)」を除外しました（プレビュー）")
}
panel.onUndo = { [weak panel] in
    guard let previous = previousCandidates else { return }
    visibleCandidates = previous; previousCandidates = nil
    panel?.setUndoAvailable(false)
    panel?.show(candidates: visibleCandidates, selected: 0, reading: "そしき", caret: nil, message: "除外を取り消しました（プレビュー）")
}
panel.show(candidates: visibleCandidates, selected: 0, reading: "そしき", caret: nil, message: nil)
withExtendedLifetime(delegate) { app.run() }
