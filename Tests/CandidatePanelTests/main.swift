import AppKit
import Domain

struct Check: Codable {
    let id: String
    let appearance: String
    let passed: Bool
    let detail: String
}

@MainActor func descendants(_ root: NSView) -> [NSView] {
    [root] + root.subviews.flatMap(descendants)
}

@MainActor func runPanelTests() throws -> [Check] {
    var checks: [Check] = []
    let candidates = try (0..<20).map {
        Candidate(key: try CandidateKey(reading: "そしき", surface: "検証候補\($0 + 1)"),
                  span: TextSpan(count: 3), engineRank: $0)
    }
    for appearance in [NSAppearance.Name.aqua, .darkAqua] {
        NSApp.appearance = NSAppearance(named: appearance)
        var transparency = 1.0
        var marksRegistered = true
        // Geometry checks read the settled frame; motion has its own checks below.
        let panel = CandidatePanel(reduceMotion: { true }, appearance: { CandidateAppearance(transparency: transparency, horizontal: panelIsHorizontal, marksRegistered: marksRegistered) })
        var choices: [Int] = [], pages: [Int] = []
        panel.onChoose = { choices.append($0) }; panel.onPage = { pages.append($0) }
        func check(_ id: String, _ condition: Bool, _ detail: String) {
            checks.append(Check(id: id, appearance: appearance.rawValue, passed: condition, detail: detail))
        }
        func show(_ selected: Int, _ pool: [Candidate]? = nil, reading: String = "そしき", caret: NSRect? = nil, message: String? = nil) {
            panel.show(candidates: pool ?? candidates, selected: selected, reading: reading, caret: caret, message: message)
            NSApp.windows.filter(\.isVisible).forEach { $0.contentView?.layoutSubtreeIfNeeded(); $0.displayIfNeeded() }
        }
        var ruleActions: [(Candidate.ID, RuleKind)] = []
        panel.onRule = { ruleActions.append(($0, $1)) }
        show(0)
        let context = panel.menuForRow(3)
        context?.performActionForItem(at: 0)
        check("UI21", ruleActions.count == 1 && ruleActions.first?.0 == candidates[3].id && ruleActions.first?.1 == .block && panel.selectionMatches(3), "Context action selects and addresses the exact clicked candidate")
        show(1)
        context?.performActionForItem(at: 1)
        check("UI22", ruleActions.count == 1 && panel.selectionMatches(1), "A menu from an earlier rendering cannot mutate another selection")
        show(0)
        guard let window = NSApp.windows.first(where: { $0.identifier?.rawValue == "OreoreIME.Candidates" && $0.isVisible }),
              let content = window.contentView,
              let table = descendants(content).compactMap({ $0 as? NSTableView }).first else {
            check("UI01", false, "Candidate window/table was not created"); panel.close(); continue
        }
        check("UI01", !window.canBecomeKey && !window.canBecomeMain && !window.isKeyWindow,
              "Nonactivating production panel must preserve the client focus")
        check("UI02", table.numberOfRows == 8 && table.selectedRow == 0 && panel.selectionMatches(0),
              "First page contains eight rows, with the first selected")
        let allRowsVisible = (0..<8).allSatisfy { row in
            table.rect(ofRow: row).intersection(table.visibleRect).height >= table.rowHeight - 0.5
        }
        let numberAndLabelVisible = (0..<8).allSatisfy { row in
            guard let cell = table.view(atColumn: 0, row: row, makeIfNecessary: true) else { return false }
            cell.layoutSubtreeIfNeeded()
            let children = descendants(cell)
            let number = children.compactMap { $0 as? NSTextField }.first { $0.stringValue == "\(row + 1)" }
            let button = children.compactMap { $0 as? NSButton }.first
            guard let number, let button else { return false }
            return number.visibleRect.width >= number.bounds.width - 0.5 &&
                number.intrinsicContentSize.width <= number.bounds.width + 0.5 &&
                button.visibleRect.width >= button.bounds.width - 0.5 &&
                button.attributedTitle.size().width <= button.bounds.width + 0.5
        }
        check("UI03", allRowsVisible && numberAndLabelVisible && (116...360).contains(window.frame.width),
              "All eight candidate labels and numbers fit without clipping")
        let firstCell = table.view(atColumn: 0, row: 0, makeIfNecessary: true)!
        let firstButton = descendants(firstCell).compactMap { $0 as? NSButton }.first!
        let selectedColor = firstButton.attributedTitle.attribute(.foregroundColor, at: 0, effectiveRange: nil) as? NSColor
        check("UI04", selectedColor == NSColor.selectedMenuItemTextColor && firstButton.accessibilityIdentifier() == "OreoreIME.candidate.1" && firstButton.accessibilityLabel() == "検証候補1",
              "Selected label uses system selection text color and exposes candidate identity")
        check("UI05", panel.select(7) && panel.selectionMatches(7) && table.selectedRow == 7 && !panel.select(8) && panel.selectionMatches(7),
              "Selection stays synchronized; an index on another page cannot select an invisible row")
        show(8)
        check("UI06", table.numberOfRows == 8 && table.selectedRow == 0 && panel.selectLine(0) == "検証候補9" && panel.selectionMatches(8) && panel.selectLine(7) == "検証候補16" && panel.selectionMatches(15),
              "Digits map to the current page, including rows ten and eighteen")
        check("UI07", panel.selectLine(-1) == nil && panel.selectLine(8) == nil && panel.selectionMatches(15),
              "Invalid digit indices leave the current selection intact")
        if let cell = table.view(atColumn: 0, row: 2, makeIfNecessary: true),
           let button = descendants(cell).compactMap({ $0 as? NSButton }).first {
            button.performClick(nil)
        }
        check("UI08", choices == [10] && panel.selectionMatches(10), "Click emits exactly one global candidate index")
        let pageButtons = descendants(content).compactMap { $0 as? NSButton }.filter {
            ["OreoreIME.candidate.previous-page", "OreoreIME.candidate.next-page"].contains($0.accessibilityIdentifier())
        }
            .sorted { $0.frame.minX < $1.frame.minX }
        if pageButtons.count == 2 { pageButtons[0].performClick(nil); pageButtons[1].performClick(nil) }
        check("UI09", pageButtons.count == 2 && pages == [-1, 1], "Middle page arrows emit one previous/next action each")
        show(0)
        let firstPageBoundary = pageButtons.count == 2 && !pageButtons[0].isEnabled && pageButtons[1].isEnabled
        show(18)
        check("UI10", firstPageBoundary && table.numberOfRows == 4 && pageButtons.count == 2 && pageButtons[0].isEnabled && !pageButtons[1].isEnabled && panel.selectLine(3) == "検証候補20" && panel.selectLine(4) == nil,
              "First/last page arrows and the partial last page respect list boundaries")
        show(0, [])
        check("UI11", table.numberOfRows == 1 && panel.selectLine(0) == "そしき" && pageButtons.allSatisfy(\.isHidden),
              "Zero candidates shows a selectable literal reading with no pager")
        show(0, Array(candidates.prefix(1)), message: "保存できませんでした")
        check("UI12", descendants(content).compactMap { $0 as? NSTextField }.contains { !$0.isHidden && $0.stringValue == "保存できませんでした" },
              "Persistence/conversion status message is visible")
        panel.close(); show(0); let plain = window.frame
        panel.setPhrases(["今日は", "会社に", "行きます"], focus: 1); show(0)
        let bar = descendants(content).compactMap { $0 as? CandidatePhraseBar }.first
        let list = table.enclosingScrollView!
        check("UI60", bar.map { !$0.isHidden && $0.frame.minY >= list.frame.maxY && $0.frame.maxY <= content.bounds.maxY
                && $0.accessibilityValue() as? String == "会社に（2 / 3）" && $0.frames.allSatisfy($0.bounds.contains) } == true
                && window.frame.height == plain.height + CandidatePhraseBar.height && panel.selectionMatches(0),
              "The phrase being corrected is named above an unchanged list")
        panel.setPhrases(["今日は", "会社に", "行きます"], focus: nil); show(0)
        check("UI63", bar?.isHidden == false && bar?.accessibilityValue() as? String == "今日は、会社に、行きます", "Boundaries show while the whole text is being chosen")
        panel.setPhrases((1...30).map { "とても長い文節\($0)" }, focus: 28); show(0)
        check("UI61", bar.map { $0.bounds.contains($0.frames[28]) } == true && window.frame.width <= 490, "A long text keeps the focused phrase in view")
        panel.setPhrases([], focus: 0); panel.close(); show(0)
        check("UI62", bar?.isHidden == true && window.frame.size == plain.size, "The bar leaves no space behind")
        var undos = 0; panel.onUndo = { undos += 1 }
        panel.setUndoAvailable(true); show(0)
        let undoButton = descendants(content).compactMap { $0 as? NSButton }.first { $0.accessibilityIdentifier() == "OreoreIME.candidate.undo" }
        undoButton?.performClick(nil)
        let visibleUndo = undoButton?.isHidden == false && undoButton?.isEnabled == true && undos == 1
        panel.setUndoAvailable(false); show(0)
        check("UI23", visibleUndo && undoButton?.isHidden == true && undoButton?.isEnabled == false, "Inline undo is actionable only when a rule change is available")
        if let screen = NSScreen.main {
            let bounds = screen.visibleFrame
            show(0, caret: NSRect(x: bounds.maxX - 1, y: bounds.minY + 1, width: 1, height: 20))
            check("UI13", bounds.insetBy(dx: -1, dy: -1).contains(window.frame), "Panel stays on-screen near the lower-right caret")
        } else { check("UI13", false, "An interactive display is required for positioning checks") }
        let longSurface = String(repeating: "長い候補😀結合か\u{3099}", count: 15)
        let long = Candidate(key: try CandidateKey(reading: "そしき", surface: longSurface), span: TextSpan(count: 3), engineRank: 0)
        show(0, [long])
        let longCell = table.view(atColumn: 0, row: 0, makeIfNecessary: true)!
        longCell.layoutSubtreeIfNeeded()
        let longButton = descendants(longCell).compactMap { $0 as? NSButton }.first!
        check("UI16", window.frame.width == 360 && longButton.cell?.lineBreakMode == .byTruncatingTail && longButton.accessibilityLabel() == long.key.surface && longButton.toolTip?.contains(long.key.surface) == true,
              "Long/emoji/combined text truncates deliberately and retains its full accessible label and tooltip")
        show(-1)
        let negativeClamped = table.selectedRow == 0 && panel.selectionMatches(0)
        show(100)
        check("UI17", negativeClamped && table.numberOfRows == 4 && panel.selectionMatches(19), "Out-of-range selected indices clamp safely")
        for count in [0, 1, 8, 9, 10, 18, 19, 20, 100] {
            let pool = try (0..<count).map { Candidate(key: try CandidateKey(reading: "そしき", surface: "境界候補\($0)"), span: TextSpan(count: 3), engineRank: $0) }
            let selected = max(0, count - 1), expectedRows = count == 0 ? 1 : (count - 1) % 8 + 1
            show(selected, pool)
            check("UI18-\(count)", table.numberOfRows == expectedRows && panel.selectionMatches(selected) && pageButtons.allSatisfy { $0.isHidden == (count <= 8) },
                  "Candidate count \(count) respects page and footer boundaries")
        }
        show(0)
        let selectedBeforePaging = panel.selectionMatches(0)
        panel.scrollPage(1)
        check("APPLE01", selectedBeforePaging && panel.selectionMatches(0) && table.selectedRow == -1 && table.numberOfRows == 8,
              "Browsing the next page preserves the body selection without highlighting another candidate")
        check("APPLE02", panel.selectLine(0) == "検証候補9" && panel.selectionMatches(8), "Digits address the browsed page")
        panel.toggleLayout()
        let horizontalButtons = descendants(content).compactMap { $0 as? NSButton }.filter { $0.accessibilityIdentifier().hasPrefix("OreoreIME.candidate.horizontal.") == true }
        check("APPLE03", horizontalButtons.count == 8 && horizontalButtons[0].accessibilityLabel() == "検証候補9" && !window.canBecomeKey,
              "The horizontal row does not take input focus")
        horizontalButtons.last?.performClick(nil)
        check("APPLE04", choices.last == 15 && panel.selectionMatches(15), "Horizontal clicks select the correct global candidate")
        content.layoutSubtreeIfNeeded()
        let selectedHorizontal = descendants(content).compactMap { $0 as? NSButton }.first { $0.accessibilityIdentifier() == "OreoreIME.candidate.horizontal.8" }
        check("APPLE06", selectedHorizontal.map { $0.visibleRect.width >= $0.bounds.width - 0.5 } == true,
              "Horizontal keyboard/click selection scrolls the whole selected label into view")
        if let screen = NSScreen.screens.first {
            for (name, x) in [("left", screen.visibleFrame.minX + 1), ("right", screen.visibleFrame.maxX - 1)] {
                show(15, caret: NSRect(x: x, y: screen.visibleFrame.midY, width: 1, height: 20))
                check("APPLE07-\(name)", screen.visibleFrame.contains(window.frame) && panel.selectionMatches(15),
                      "Horizontal layout stays on screen and keeps selection at both edges")
            }
        }
        panel.toggleLayout(); show(0)
        check("APPLE05", table.numberOfRows == 8 && panel.selectionMatches(0), "The setting returns to the vertical list")
        let screens: [(frame: NSRect, visible: NSRect)] = [
            (NSRect(x: 0, y: 0, width: 1440, height: 900), NSRect(x: 0, y: 30, width: 1440, height: 845)),
            (NSRect(x: -1280, y: -100, width: 1280, height: 1024), NSRect(x: -1280, y: -70, width: 1280, height: 965))
        ]
        for (index, screen) in screens.enumerated() {
            for (edge, point) in [NSPoint(x: screen.visible.minX + 1, y: screen.visible.minY + 1),
                                  NSPoint(x: screen.visible.maxX - 1, y: screen.visible.minY + 1),
                                  NSPoint(x: screen.visible.minX + 1, y: screen.visible.maxY - 1),
                                  NSPoint(x: screen.visible.maxX - 1, y: screen.visible.maxY - 1)].enumerated() {
                let frame = CandidatePanel.positionedFrame(size: NSSize(width: 360, height: 268), caret: NSRect(origin: point, size: NSSize(width: 1, height: 18)), screens: screens, pointer: .zero)
                check("UI19-\(index)-\(edge)", screen.visible.contains(frame), "Caret at every screen corner, including negative secondary-screen coordinates")
            }
        }
        let fallbackFrame = CandidatePanel.positionedFrame(size: NSSize(width: 116, height: 36), caret: nil, screens: [], pointer: .zero)
        check("UI20", NSRect(x: 0, y: 0, width: 1024, height: 768).contains(fallbackFrame) && table.acceptsFirstMouse(for: nil), "Missing caret/display has a safe fallback; first click is accepted")
        let expectedCaret = CGRect(x: 343, y: 55, width: 0, height: 22)
        var requestedIndices: [Int] = []
        let inlineCaret = ClientCaret.read { index, rect in
            requestedIndices.append(index)
            // A client cannot return inline geometry for document offsets.
            rect = index == 0 ? expectedCaret : .zero
        }
        check("UI24", requestedIndices == [0] && inlineCaret == expectedCaret,
              "Candidate anchor queries inline offset zero and accepts a zero-width caret")
        for (index, invalid) in [CGRect.zero, CGRect(x: 100, y: 20, width: 1, height: 0),
                                 CGRect(x: CGFloat.nan, y: 20, width: 1, height: 20),
                                 CGRect(x: 100, y: CGFloat.infinity, width: 1, height: 20),
                                 CGRect(x: 100, y: 20, width: CGFloat.infinity, height: 20),
                                 CGRect(x: 100, y: 20, width: -1, height: 20)].enumerated() {
            let caret = ClientCaret.read { _, rect in rect = invalid }
            check("UI25-\(index)", caret == nil, "Unavailable or malformed client geometry is rejected")
        }
        let bottomCaret = NSRect(x: 343, y: 55, width: 0, height: 22)
        let above = CandidatePanel.positionedFrame(size: NSSize(width: 150, height: 272), caret: bottomCaret, screens: screens, pointer: NSPoint(x: 1000, y: 800))
        check("UI26", above.minX == bottomCaret.minX && above.minY == bottomCaret.maxY + 5,
              "Bottom composer anchors the panel immediately above marked text, independent of pointer")
        show(0,caret:bottomCaret)
        let movedCaret=CGRect(x:350,y:420,width:22,height:26)
        panel.updateCaret(movedCaret)
        check("UI27",window.frame.minY == movedCaret.maxY + 5 && panel.selectionMatches(0),"Moving candidates preserves the selected row and the established side")
        panel.updateCaret(nil);let temporarilyHidden = !window.isVisible
        panel.updateCaret(movedCaret)
        check("UI28",temporarilyHidden && window.isVisible && panel.selectionMatches(0),"Unavailable geometry hides candidates and valid geometry restores the same selection")
        panel.close();panel.updateCaret(movedCaret)
        check("UI29",!window.isVisible,"A deactivated composition cannot be reopened by a late geometry result")
        let positions:[(CFRange,Int,Int,Int,CFRange?)]=[
            (CFRange(location:10,length:0),3,3,1,CFRange(location:7,length:1)),
            (CFRange(location:7,length:3),3,3,1,CFRange(location:7,length:1)),
            (CFRange(location:8,length:0),3,1,1,CFRange(location:7,length:1)),
            (CFRange(location:10,length:0),3,3,2,CFRange(location:7,length:2)),
            (CFRange(location:10,length:3),10,3,1,CFRange(location:7,length:1)),
            (CFRange(location:7,length:3),10,0,1,CFRange(location:7,length:1)),
            (CFRange(location:1,length:0),3,3,1,nil),
            (CFRange(location:7,length:4),3,3,1,nil),
            (CFRange(location:7,length:0),3,4,1,nil),
            (CFRange(location:Int.max,length:0),3,0,1,nil),
            (CFRange(location:7,length:0),0,0,1,nil)]
        for (i,test) in positions.enumerated(){
            let actual=ClientCaret.compositionRange(selected:test.0,length:test.1,cursor:test.2,firstGlyphLength:test.3)
            let matches=actual.map { value in test.4.map { $0.location==value.location && $0.length==value.length } ?? false } ?? (test.4==nil)
            check("UI30-\(i)",matches,"UTF-16 anchor range handles mid-composition cursors, surrogate pairs and invalid selections")
        }
        for (i,test) in [("AXTextField",nil as String?,false,true),("AXTextArea",nil,false,true),
                         ("AXComboBox","AXSearchField",false,true),("AXTextField","AXSecureTextField",false,false),
                         ("AXTextField",nil,true,false),("AXButton",nil,false,false),("AXWebArea",nil,false,false)].enumerated(){
            check("UI31-\(i)",ClientCaret.allowsGeometry(role:test.0,subrole:test.1,protected:test.2)==test.3,"Position tracking excludes secure, protected and non-editable elements")
        }
        panel.setSuggestionMode(true); show(0)
        check("UI32", window.isVisible && table.selectedRow == -1 && !panel.selectionMatches(0), "Passive suggestions do not imply an Enter-key selection")
        let passiveNumbersHidden = (0..<table.numberOfRows).allSatisfy { row in
            guard let cell = table.view(atColumn: 0, row: row, makeIfNecessary: true) else { return false }
            let shortcuts = descendants(cell).compactMap { $0 as? NSTextField }.filter { $0.accessibilityIdentifier().hasPrefix("OreoreIME.candidate.shortcut.") }
            return shortcuts.count == 1 && shortcuts[0].stringValue.isEmpty
        }
        check("UI33", passiveNumbersHidden, "Passive suggestions hide inactive numeric shortcuts")
        let suggestionButton = table.view(atColumn: 0, row: 2, makeIfNecessary: true).flatMap { descendants($0).compactMap { $0 as? NSButton }.first }
        suggestionButton?.performClick(nil)
        check("UI34", choices.last == 2 && panel.selectionMatches(2), "A passive suggestion can still be explicitly clicked")
        panel.setSuggestionMode(false); show(0)
        check("UI35", table.selectedRow == 0 && panel.selectionMatches(0), "Explicit selection restores the first highlighted candidate")
        // Small loading rows and full/error/undo pages must share an edge.
        for (label, offset, isAbove) in [("above", CGFloat(200), true), ("below", CGFloat(600), false)] {
            guard let screen = NSScreen.screens.first else { continue }
            let caret = NSRect(x: screen.visibleFrame.minX + 140, y: screen.visibleFrame.minY + offset, width: 1, height: 20)
            panel.close(); panel.setSuggestionMode(true)
            for count in [0, 1, 9, 20, 2, 0, 20] {
                show(0, Array(candidates.prefix(count)), caret: caret)
                let correctEdge = isAbove ? window.frame.minY == caret.maxY + 5 : window.frame.maxY == caret.minY - 5
                check("UI36-\(label)-\(count)-\(checks.count)", correctEdge && screen.visibleFrame.contains(window.frame), "Loading and candidate-count changes retain the same input-facing edge")
            }
            panel.setUndoAvailable(true); show(0, caret: caret, message: "ルールを保存しました")
            check("UI37-\(label)", isAbove ? window.frame.minY == caret.maxY + 5 : window.frame.maxY == caret.minY - 5, "The largest footer cannot flip the candidate side")
            show(18, caret: caret)
            check("UI38-\(label)", isAbove ? window.frame.minY == caret.maxY + 5 : window.frame.maxY == caret.minY - 5, "A short final page preserves the same side")
            panel.setUndoAvailable(false)
        }
        let syntheticCaret = NSRect(x: 200, y: 330, width: 1, height: 20)
        var stable = CandidatePanel.stablePlacement(size: NSSize(width: 150, height: 64), caret: syntheticCaret, screens: screens, pointer: .zero)
        for (i, y) in [335, 345, 365, 380, 370, 340].enumerated() {
            let caret = NSRect(x: 200, y: y, width: 1, height: 20)
            stable = CandidatePanel.stablePlacement(size: NSSize(width: 150, height: i.isMultiple(of: 2) ? 334 : 64), caret: caret, screens: screens, pointer: .zero, previous: stable)
            check("UI39-\(i)", stable.side == .above && stable.frame.minY == caret.maxY + 5, "Caret jitter around the initial threshold cannot oscillate the established side")
        }
        let absentCaret = CandidatePanel.stablePlacement(size: NSSize(width: 150, height: 272), caret: nil, screens: screens, pointer: NSPoint(x: -1000, y: 800), previous: stable)
        check("UI40", absentCaret.side == stable.side && absentCaret.anchor == stable.anchor && absentCaret.screen == stable.screen, "Missing transient caret geometry cannot reanchor the panel to the mouse")
        let otherCaret = NSRect(x: -600, y: 650, width: 1, height: 20)
        let other = CandidatePanel.stablePlacement(size: NSSize(width: 150, height: 272), caret: otherCaret, screens: screens, pointer: .zero, previous: stable)
        check("UI41", other.side == .below && screens[1].visible.contains(other.frame), "Moving to a different display selects a fitting side on that display")
        if let screen = NSScreen.screens.first {
            let spacious = NSRect(x: screen.visibleFrame.minX + 140, y: screen.visibleFrame.minY + 500, width: 1, height: 20)
            let limited = NSRect(x: spacious.minX, y: screen.visibleFrame.minY + 185, width: 1, height: 20)
            panel.close(); panel.setSuggestionMode(false); show(0, caret: spacious)
            _ = panel.select(7); panel.updateCaret(limited)
            check("UI42", window.frame.maxY == limited.minY - 5 && screen.visibleFrame.contains(window.frame) && window.frame.height < 246 && panel.selectionMatches(7) && table.rect(ofRow: 7).intersection(table.visibleRect).height >= table.rowHeight - 0.5, "Limited space scrolls whole rows on the same side and keeps keyboard selection visible")
            panel.updateCaret(spacious)
            check("UI43", window.frame.height == 246 && window.frame.maxY == spacious.minY - 5 && panel.selectionMatches(7), "Additional space restores the full page without losing selection")
            let edge = NSRect(x: spacious.minX, y: screen.visibleFrame.minY + 10, width: 1, height: 20)
            panel.updateCaret(edge)
            check("UI44", window.frame.minY == edge.maxY + 5 && panel.selectionMatches(7), "A caret moved to the physical screen edge can change sides when the original side has no room")
            panel.close(); show(0, caret: spacious)
            check("UI45", window.frame.maxY == spacious.minY - 5, "A new composition releases the previous side lock")
            panel.setSuggestionMode(true); show(0, caret: spacious); panel.updateCaret(limited)
            table.scrollRowToVisible(7)
            let manualOffset = table.visibleRect.minY
            panel.updateCaret(limited)
            check("UI46", manualOffset > 0 && table.visibleRect.minY == manualOffset && table.selectedRow == -1, "Position polling preserves manual scrolling in a clipped passive suggestion list")
            panel.setSuggestionMode(false)
        }
        panel.close(); panel.setSuggestionMode(true); show(0)
        func blockButtons(_ root: NSView) -> [NSButton] {
            descendants(root).compactMap { $0 as? NSButton }.filter { $0.accessibilityIdentifier().hasPrefix("OreoreIME.candidate.block.") }
        }
        let directBlocks = blockButtons(table).filter { !$0.isHidden }
        check("BLOCK01", directBlocks.count == 8 && directBlocks.allSatisfy { $0.isEnabled && $0.image != nil && $0.refusesFirstResponder },
              "Every actual suggestion exposes a non-focusing direct exclusion button")
        let fourth = directBlocks.first { $0.accessibilityIdentifier() == "OreoreIME.candidate.block.4" }
        check("BLOCK02", fourth?.accessibilityLabel() == "「検証候補4」を候補に表示しない" && fourth?.toolTip?.contains("読み「そしき」") == true && fourth?.toolTip?.contains("⌃⌫") == true && fourth?.toolTip?.contains("⌃Z") == true,
              "Exclusion explains the candidate and exact reading scope")
        let choicesBeforeBlock = choices.count, rulesBeforeBlock = ruleActions.count
        fourth?.performClick(nil)
        check("BLOCK03", ruleActions.count == rulesBeforeBlock + 1 && ruleActions.last?.0 == candidates[3].id && ruleActions.last?.1 == .block && choices.count == choicesBeforeBlock && panel.selectionMatches(3),
              "Blocking a passive suggestion emits only its exact rule identity, never a choose/commit action")
        show(8)
        blockButtons(table).first { $0.accessibilityIdentifier() == "OreoreIME.candidate.block.1" }?.performClick(nil)
        check("BLOCK04", ruleActions.last?.0 == candidates[8].id && panel.selectionMatches(8), "Direct exclusion addresses the global candidate on later pages")
        show(0, [])
        let rulesBeforeLiteral = ruleActions.count
        for button in blockButtons(table) { button.performClick(nil) }
        check("BLOCK05", blockButtons(table).allSatisfy { $0.isHidden && !$0.isEnabled } && ruleActions.count == rulesBeforeLiteral,
              "Literal-only fallback offers no exclusion action")
        show(0); panel.setSuggestionMode(false); panel.toggleLayout()
        let horizontalStack = descendants(content).compactMap { $0 as? NSStackView }.first { $0.arrangedSubviews.count == 8 }
        let horizontalBlocks = horizontalStack.map(blockButtons) ?? []
        check("BLOCK06", horizontalBlocks.count == 8 && horizontalBlocks.allSatisfy { !$0.isHidden && $0.isEnabled }, "Horizontal candidates expose the same direct exclusion action")
        horizontalBlocks.last?.performClick(nil)
        check("BLOCK07", ruleActions.last?.0 == candidates[7].id && choices.count == choicesBeforeBlock && panel.selectionMatches(7), "Horizontal exclusion keeps the intended candidate and never confirms it")
        let staleHorizontalBlock = horizontalBlocks.first
        show(8)
        let rulesBeforeStale = ruleActions.count
        staleHorizontalBlock?.performClick(nil)
        check("BLOCK08", ruleActions.count == rulesBeforeStale, "Detached buttons from an old rendering cannot exclude a new candidate")
        let hiddenButton = blockButtons(content).first { !$0.isHidden }
        panel.close(); hiddenButton?.performClick(nil)
        check("BLOCK09", ruleActions.count == rulesBeforeStale && !window.canBecomeKey, "Hidden suggestions reject stale exclusion and preserve input focus")
        let customShortcuts = CandidateShortcuts(block:.init(code:51,modifiers:.shift),undo:.init(code:6,modifiers:[.control,.shift]))
        panel.setShortcuts(customShortcuts); show(0)
        let customMenu = panel.menuForRow(0)
        let customUndoItem = customMenu?.items.first { $0.title == "直前のルール変更を元に戻す" }
        check("SHORTCUT01", customMenu?.items.first?.keyEquivalentModifierMask == [.shift] && customUndoItem?.keyEquivalentModifierMask == [.control,.shift], "Context menu keys follow the configured bindings")
        check("SHORTCUT02", blockButtons(table).filter { !$0.isHidden }.allSatisfy { $0.toolTip?.contains("⇧⌫") == true && $0.toolTip?.contains("⌃⇧Z") == true }, "Candidate tooltips show the configured shortcuts")
        panel.toggleLayout()
        check("SHORTCUT03", blockButtons(content).filter { !$0.isHidden }.allSatisfy { $0.toolTip?.contains("⇧⌫") == true }, "Horizontal candidates use the same shortcut settings")
        let rulesBeforeKeyChange = ruleActions.count
        panel.setShortcuts(.defaults); customMenu?.performActionForItem(at:0)
        check("SHORTCUT04", ruleActions.count == rulesBeforeKeyChange, "Changing shortcuts invalidates actions from an old menu")
        panel.close()
        check("UI14", !window.isVisible && !panel.selectionMatches(0) && !panel.select(0), "Hidden panel rejects stale selection")
        show(0, reading: "")
        check("UI15", !window.isVisible, "Empty composition never opens a candidate window")
        panel.close()
        let tint = descendants(content).compactMap { $0 as? CandidateTint }.first
        show(0); let clear = tint?.opacity
        transparency = 0.25; show(0); let partial = tint?.opacity
        transparency = 0; show(0); let solid = tint?.opacity
        transparency = 1; show(0)
        check("LOOK01", clear == 0 && partial == 0.75 && solid == 1 && tint?.opacity == 0 && tint?.frame == content.bounds, "Transparency applies on the next display and covers the panel")
        let still = CandidatePanel(reduceMotion: { false }, appearance: { CandidateAppearance(animates: false) })
        still.show(candidates: [candidates[0]], selected: 0, reading: "そ", caret: nil, message: nil)
        let stillWindow = NSApp.windows.first { $0.isVisible && $0 !== window && $0.identifier == window.identifier }
        let opaque = stillWindow?.alphaValue == 1, small = stillWindow?.frame.height ?? 0
        still.show(candidates: candidates, selected: 0, reading: "そ", caret: nil, message: "保存できませんでした")
        check("LOOK02", opaque && stillWindow?.frame.height == small + 34, "Turning animation off applies every change at once")
        still.hide()
        // Excluding a candidate and undoing it, with the widest row removed.
        let wide = Candidate(key: try CandidateKey(reading: "そしき", surface: "とても長い検証用の候補"), span: TextSpan(count: 3), engineRank: 0)
        for sideways in [false, true] {
            if panelIsHorizontal != sideways { panelIsHorizontal = sideways; panel.redisplay() }
            let meant = try CandidateKey(reading: "うろおぼえ", surface: "うろ覚え")
            let list = try [Candidate(key: CandidateKey(reading: "うるおぼえ", surface: "うるおぼえ"), span: TextSpan(count: 5), engineRank: 0),
                            Candidate(key: CandidateKey(reading: "うるおぼえ", surface: "うろ覚え"), span: TextSpan(count: 5), engineRank: 1, corrected: meant)]
            panel.show(candidates: list, selected: 1, reading: "うるおぼえ", caret: NSRect(x: 300, y: 400, width: 1, height: 18), message: nil)
            content.layoutSubtreeIfNeeded()
            let shown = descendants(content).compactMap { $0 as? NSButton }.filter { !$0.isHiddenOrHasHiddenAncestor && $0.title.contains("うろ覚え") }
            check("NOTE\(sideways ? 2 : 1)", shown.count == 1 && shown[0].title.hasSuffix("うろ覚え  もしかして") && shown[0].accessibilityLabel() == "うろ覚え、もしかして"
                  && shown[0].attributedTitle.size().width <= shown[0].bounds.width && !descendants(content).contains { ($0 as? NSButton)?.title.hasSuffix("うるおぼえ  もしかして") == true },
                  "Only a correction is labelled, and the label fits")
            let snippet = Snippet(name: "レビュー依頼", command: "review", text: "以下のコードを\nレビューしてください。" + String(repeating: "長い", count: 500))
            panel.show(candidates: [Candidate(key: try CandidateKey(reading: snippet.id.uuidString, surface: snippet.name), span: TextSpan(count: 1), engineRank: 0, snippet: snippet)],
                       selected: 0, reading: ";review", caret: NSRect(x: 300, y: 400, width: 1, height: 18), message: nil)
            content.layoutSubtreeIfNeeded()
            let buttons = descendants(content).compactMap { $0 as? NSButton }.filter { !$0.isHiddenOrHasHiddenAncestor }
            let row = buttons.filter { $0.title.contains("レビュー依頼") }
            check("NOTE\(sideways ? 4 : 3)", row.count == 1 && row[0].title.contains(";review") && row[0].title.contains("以下のコードを レビュー") && row[0].title.count < 60
                  && row[0].attributedTitle.size().width <= row[0].bounds.width + 0.5 && !buttons.contains { $0.accessibilityIdentifier().hasPrefix("OreoreIME.candidate.block") }
                  && panel.menuForRow(0)?.items.contains { $0.title == "この候補を除外" } == false,
                  "A snippet shows its command and beginning, and offers no rules")
            // Words from the user dictionary say so, with their annotation, unless that is turned off.
            let own = try [Candidate(key: CandidateKey(reading: "そしき", surface: "組織"), span: TextSpan(count: 3), engineRank: 0),
                           Candidate(key: CandidateKey(reading: "そしき", surface: "祖式"), span: TextSpan(count: 3), engineRank: 1, registration: "社内の用語"),
                           Candidate(key: CandidateKey(reading: "そしき", surface: "素式"), span: TextSpan(count: 3), engineRank: 2, registration: "")]
            func hasMark(_ button: NSButton) -> Bool {
                var found = false
                button.attributedTitle.enumerateAttribute(.attachment, in: NSRange(location: 0, length: button.attributedTitle.length)) { value, _, _ in if value != nil { found = true } }
                return found
            }
            func ownRows() -> [String: NSButton] {
                content.layoutSubtreeIfNeeded()
                let buttons = descendants(content).compactMap { $0 as? NSButton }.filter { !$0.isHiddenOrHasHiddenAncestor && $0.accessibilityIdentifier().hasPrefix("OreoreIME.candidate.") && !$0.accessibilityIdentifier().contains("block") }
                return Dictionary(buttons.compactMap { button in ["組織", "祖式", "素式"].first { button.title.contains($0) }.map { ($0, button) } }, uniquingKeysWith: { a, _ in a })
            }
            transparency = 0
            panel.show(candidates: own, selected: 1, reading: "そしき", caret: NSRect(x: 300, y: 400, width: 1, height: 18), message: nil)
            let marked = ownRows()
            let fits = marked.values.allSatisfy { $0.attributedTitle.size().width <= $0.bounds.width + 0.5 }
            check("NOTE\(sideways ? 6 : 5)", marked.count == 3 && fits
                  && marked["祖式"]?.title.hasSuffix("祖式  社内の用語  \u{FFFC}") == true && marked["祖式"].map(hasMark) == true && marked["祖式"]?.accessibilityLabel() == "祖式、社内の用語、ユーザ辞書"
                  && marked["素式"]?.title.hasSuffix("素式  \u{FFFC}") == true && marked["素式"]?.accessibilityLabel() == "素式、ユーザ辞書"
                  && marked["組織"].map(hasMark) == false && marked["組織"]?.accessibilityLabel() == "組織",
                  "Only words from the user dictionary carry the book mark, with their annotation, and it fits")
            if let bitmap = content.bitmapImageRepForCachingDisplay(in: content.bounds), let index = CommandLine.arguments.firstIndex(of: "--output"), CommandLine.arguments.indices.contains(index + 1) {
                content.cacheDisplay(in: content.bounds, to: bitmap)
                let folder = URL(fileURLWithPath: CommandLine.arguments[index + 1]).deletingLastPathComponent().appendingPathComponent("candidate-panel-tests")
                let name = "user-dictionary-\(appearance == .darkAqua ? "dark" : "light")-\(sideways ? "horizontal" : "vertical").png"
                try? bitmap.representation(using: .png, properties: [:])?.write(to: folder.appendingPathComponent(name))
            }
            marksRegistered = false; panel.show(candidates: own, selected: 1, reading: "そしき", caret: NSRect(x: 300, y: 400, width: 1, height: 18), message: nil)
            let plain = ownRows()
            check("NOTE\(sideways ? 8 : 7)", plain.count == 3 && plain.values.allSatisfy { !hasMark($0) && !$0.title.contains("社内の用語") && !($0.accessibilityLabel() ?? "").contains("ユーザ辞書") },
                  "Turning the mark off leaves the words as they are")
            marksRegistered = true; transparency = 1
        }
        for (number, pool) in [(1, Array(candidates.prefix(2))), (2, candidates)] {
            func footer() -> NSTextField? { descendants(content).compactMap { $0 as? NSTextField }.first { !$0.isHiddenOrHasHiddenAncestor && ($0.accessibilityLabel() ?? "").hasPrefix("プライベート入力中") } }
            panel.setPrivate(true); show(0, pool); content.layoutSubtreeIfNeeded(); let mark = footer()
            let fits = mark.map { $0.attributedStringValue.size().width <= $0.frame.width + 0.5 } == true
            panel.setPrivate(false); show(0, pool); content.layoutSubtreeIfNeeded()
            check("PRIVATE\(number)", fits && footer() == nil, "Private input is marked in the footer, whether there are pages or not")
        }
        for horizontal in [false, true] {
            let pool = [wide] + candidates, visible = NSScreen.screens[0].visibleFrame
            let caret = NSRect(x: visible.minX + 40, y: visible.maxY - 60, width: 1, height: 18)
            panel.setUndoAvailable(false); show(0, pool, caret: caret)
            if horizontal { panel.toggleLayout() }
            let before = window.frame
            panel.setUndoAvailable(true); show(0, Array(pool.dropFirst()), caret: caret); let excluded = window.frame
            let status = descendants(content).compactMap { $0 as? NSTextField }.first { $0.stringValue == "1–8 / 20" }
            let undo = descendants(content).compactMap { $0 as? NSButton }.first { $0.accessibilityIdentifier() == "OreoreIME.candidate.undo" }
            let actions = descendants(content).compactMap { $0 as? NSButton }.first { $0.accessibilityIdentifier() == "OreoreIME.candidate.actions" }
            let fits = status.map { !$0.isHidden && $0.intrinsicContentSize.width <= $0.frame.width + 0.5 && $0.frame.maxX <= (undo?.frame.minX ?? 0) } == true
            panel.setUndoAvailable(false); show(0, pool, caret: caret)
            check(horizontal ? "SIZE02" : "SIZE01", excluded == before && window.frame == before, "Excluding and undoing keep the panel's exact frame")
            check(horizontal ? "SIZE04" : "SIZE03", fits && undo != nil && actions != nil && !undo!.frame.intersects(actions!.frame), "Undo shares the footer without covering the count or the menu")
            panel.close()
        }
        let short = [Candidate(key: try CandidateKey(reading: "あ", surface: "亜"), span: TextSpan(count: 1), engineRank: 0)]
        show(0, short, reading: "あ")
        check("SIZE05", window.frame.width == 176, "A new reading starts from the compact width")
        panel.close()
        for reduced in [false, true] {
            let id = reduced ? "REDUCED" : "MOTION", panel = CandidatePanel(reduceMotion: { reduced }, appearance: { CandidateAppearance(horizontal: panelIsHorizontal) })
            func present(_ selected: Int, _ pool: [Candidate]) {
                panel.show(candidates: pool, selected: selected, reading: "そしき", caret: nil, message: nil)
            }
            present(0, candidates)
            guard let window = NSApp.windows.first(where: { $0.identifier?.rawValue == "OreoreIME.Candidates" && $0.isVisible && $0 !== content.window }),
                  let root = window.contentView, let highlight = descendants(root).compactMap({ $0 as? CandidateHighlight }).first,
                  let table = descendants(root).compactMap({ $0 as? NSTableView }).first else {
                check("\(id)01", false, "Animated panel was not created"); panel.close(); continue
            }
            func aligned(_ row: Int) -> Bool {
                !highlight.isHidden && highlight.frame == root.convert(table.rect(ofRow: row), from: table).insetBy(dx: 3, dy: 1)
            }
            func moving() -> Bool { highlight.layer?.animationKeys()?.contains("slide") == true }
            // Wait for the state, not a fixed time: a busy machine renders late.
            func settle(until done: () -> Bool) {
                let deadline = Date().addingTimeInterval(3)
                repeat { RunLoop.current.run(until: Date().addingTimeInterval(0.02)) } while !done() && Date() < deadline
            }
            check("\(id)01", panel.selectionMatches(0) && aligned(0) && !moving() && (reduced ? window.alphaValue == 1 : true),
                  "A new panel accepts keys at once and its highlight does not slide in")
            settle { window.alphaValue == 1 }
            check("\(id)02", window.alphaValue == 1, "The panel ends fully opaque")
            present(1, candidates)
            check("\(id)03", panel.selectionMatches(1) && aligned(1) && moving() == !reduced,
                  "Selection is final immediately; only the drawing slides, unless motion is reduced")
            present(2, candidates); present(3, candidates)
            check("\(id)04", panel.selectionMatches(3) && aligned(3), "Repeated keys retarget the highlight")
            settle { !moving() }
            check("\(id)05", !moving() && aligned(3), "The motion finishes on the selected row")
            // Typing on: the list empties, then a list of another size arrives.
            let visible = NSScreen.screens[0].visibleFrame, full = window.frame.height
            func type(_ pool: [Candidate], _ reading: String, above: Bool = false) {
                panel.show(candidates: pool, selected: 0, reading: reading, caret: NSRect(x: visible.minX + 40, y: above ? visible.minY + 30 : visible.maxY - 60, width: 1, height: 18), message: nil)
            }
            for above in [false, true] {
                panel.close(); panel.setSuggestionMode(true)
                type([], "そ", above: above); let single = window.frame
                type(candidates, "そ", above: above)
                var heights = [window.frame.height], edges = [above ? window.frame.minY : window.frame.maxY]
                settle { heights.append(window.frame.height); edges.append(above ? window.frame.minY : window.frame.maxY); return window.frame.height == full }
                check("\(id)10\(above ? "A" : "B")", single.height == full && heights.allSatisfy { $0 == full } && Set(edges) == [above ? single.minY : single.maxY],
                      "The panel has its full height from the first key and the edge beside the caret never moves")
                func explain(_ message: String?) {
                    panel.show(candidates: candidates, selected: 0, reading: "そ", caret: NSRect(x: visible.minX + 40, y: above ? visible.minY + 30 : visible.maxY - 60, width: 1, height: 18), message: message)
                }
                explain("保存できませんでした"); heights = [window.frame.height]; edges = [above ? window.frame.minY : window.frame.maxY]
                settle { heights.append(window.frame.height); edges.append(above ? window.frame.minY : window.frame.maxY); return window.frame.height == full + 34 }
                let grew = reduced ? heights.allSatisfy { $0 == full + 34 } : heights.first! < full + 34
                check("\(id)20\(above ? "A" : "B")", grew && heights == heights.sorted() && heights.last == full + 34 && Set(edges) == [above ? single.minY : single.maxY],
                      "A message makes room for itself smoothly")
                explain(nil); settle { window.frame.height == full }
                let settled = window.frame
                type([], "そし", above: above); let waiting = window.frame
                check("\(id)11\(above ? "A" : "B")", waiting.size == settled.size && table.numberOfRows == 1, "Waiting for the next candidates keeps the size and drops the old ones")
                type(candidates, "そしき", above: above); settle { window.frame.height == full }
                check("\(id)12\(above ? "A" : "B")", window.frame.height == full && table.rect(ofRow: 7).intersection(table.visibleRect).height >= table.rowHeight - 0.5, "The settled list shows every row")
                type([], "そしきか", above: above); settle { window.frame.width == single.width }
                check("\(id)13\(above ? "A" : "B")", window.frame.size == single.size, "Without candidates the panel lets go of the held width only")
                type(candidates, "そしき", above: above); panel.close(); type(Array(candidates.prefix(3)), "そ", above: above)
                check("\(id)14\(above ? "A" : "B")", window.frame.height == full, "Closing mid-motion leaves no stale size")
            }
            panel.setSuggestionMode(false); panel.close(); present(3, candidates)
            present(8, candidates)
            check("\(id)06", aligned(0) && !moving(), "Turning a page does not slide across unrelated candidates")
            panel.toggleLayout(); let hiddenHorizontally = highlight.isHidden
            panel.toggleLayout(); panel.setSuggestionMode(true); present(0, candidates)
            check("\(id)07", hiddenHorizontally && highlight.isHidden, "Horizontal and passive lists show no row highlight")
            panel.setSuggestionMode(false); panel.close()
            check("\(id)08", !window.isVisible && highlight.isHidden, "Hiding is immediate")
            present(0, candidates); panel.close(); present(0, candidates); settle { window.alphaValue == 1 }
            check("\(id)09", window.isVisible && window.alphaValue == 1, "Reopening during the fade still ends opaque")
            func farewell() -> NSWindow? { NSApp.windows.first { $0.identifier?.rawValue == "OreoreIME.Farewell" && $0.isVisible } }
            func turning() -> Bool { descendants(root).contains { $0.layer?.animation(forKey: kCATransition) != nil } }
            present(7, candidates); present(8, candidates)
            check("\(id)15", turning() == !reduced && panel.selectionMatches(8), "Turning a page slides the list; selection is final at once")
            settle { !turning() }
            present(8, Array(candidates.dropLast())); present(0, Array(candidates.reversed()))
            check("\(id)16", !turning(), "Another list replaces the page without sliding")
            present(2, candidates); let frame = window.frame; panel.finish()
            let ghost = farewell()
            check("\(id)17", !window.isVisible && !panel.selectionMatches(2) && (ghost != nil) == !reduced
                  && (reduced || ghost!.ignoresMouseEvents && !ghost!.canBecomeKey && ghost!.frame == frame),
                  "Confirming closes the panel at once; only an untouchable afterglow stays")
            present(0, candidates)
            check("\(id)18", window.isVisible && farewell() == nil, "The next list ends the afterglow")
            panel.finish(); settle { farewell() == nil }
            check("\(id)19", farewell() == nil && (ghost.map { descendants($0.contentView!).allSatisfy { !($0 is NSImageView) } } ?? true),
                  "The afterglow leaves by itself and keeps no confirmed text")
            present(0, candidates); panel.close()
            check("\(id)20", farewell() == nil, "Cancelling shows no afterglow")
            let faces = try ["絵文字", "😀", "❤️", "1"].enumerated().map {
                Candidate(key: try CandidateKey(reading: "えもじ", surface: $0.element), span: TextSpan(count: 3), engineRank: $0.offset) }
            func size(_ row: Int) -> CGFloat {
                let cell = table.view(atColumn: 0, row: row, makeIfNecessary: true)!
                let button = descendants(cell).compactMap { $0 as? NSButton }.first { $0.title == faces[row].key.surface }!
                return (button.attributedTitle.attribute(.font, at: 0, effectiveRange: nil) as! NSFont).pointSize
            }
            func popping() -> Bool { descendants(table).contains { $0.layer?.animation(forKey: "pop") != nil } }
            present(0, faces); let plain = (0...3).map(size)
            present(1, faces); let popped = popping(), larger = [size(1), size(2)]
            present(2, faces); let moved = [size(1), size(2)]
            present(3, faces)
            check("\(id)21", Set(plain) == [14] && larger[0] > 14 && larger[1] == 14 && moved[0] == 14 && moved[1] > 14 && size(3) == 14 && popped == !reduced,
                  "Only the selected emoji is enlarged, and it pops unless motion is reduced")
            settle { !popping() }
            // A key waits for this, so preparing the afterglow must be brief.
            var costs: [Double] = []
            for _ in 0..<20 {
                present(1, candidates); RunLoop.current.run(until: Date().addingTimeInterval(0.01))
                let start = ProcessInfo.processInfo.systemUptime; panel.finish()
                costs.append((ProcessInfo.processInfo.systemUptime - start) * 1000)
            }
            print("\(id) finish ms: median \(costs.sorted()[10]), max \(costs.max()!)")
            check("\(id)22", costs.sorted()[10] < 8, "Closing with the afterglow stays within half a frame")
            panel.close()
        }
    }
    return checks
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
if let index = CommandLine.arguments.firstIndex(of: "--stability-case") {
    do { try runCandidateStabilityCase(CommandLine.arguments[index + 1]); exit(0) }
    catch { fputs("FAIL stability case: \(error)\n", stderr); exit(1) }
}
do {
    let results = CommandLine.arguments.contains("--stability") ? try runCandidateStabilityTests() : try runPanelTests() + runCandidateStabilityTests()
    let data = try JSONEncoder().encode(results)
    if let index = CommandLine.arguments.firstIndex(of: "--output"), CommandLine.arguments.indices.contains(index + 1) {
        try data.write(to: URL(fileURLWithPath: CommandLine.arguments[index + 1]), options: .atomic)
    }
    for failure in results where !failure.passed { print("FAIL \(failure.id) [\(failure.appearance)]: \(failure.detail)") }
    print("Candidate panel: \(results.filter(\.passed).count)/\(results.count) checks passed")
    exit(results.allSatisfy(\.passed) ? 0 : 1)
} catch {
    print("Candidate panel test setup failed: \(error)")
    exit(1)
}
