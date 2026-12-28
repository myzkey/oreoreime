import AppKit
import Domain

@MainActor private final class CandidateWindow: NSPanel {
    private let preview: Bool
    init(preview: Bool) {
        self.preview = preview
        super.init(contentRect: NSRect(x: 0, y: 0, width: 160, height: 100),
                   styleMask: preview ? [.titled, .closable] : [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        title = "変換候補"
        identifier = NSUserInterfaceItemIdentifier("OreoreIME.Candidates")
        level = preview ? .normal : .popUpMenu
        isOpaque = false; backgroundColor = .clear; hasShadow = true
        isFloatingPanel = !preview; hidesOnDeactivate = false; isReleasedWhenClosed = false
        becomesKeyOnlyIfNeeded = true
        setAccessibilityLabel("OreoreIMEの変換候補")
    }
    override var canBecomeKey: Bool { preview }
    override var canBecomeMain: Bool { preview }
}

@MainActor private final class CandidateTable: NSTableView {
    var contextualMenu: ((Int) -> NSMenu?)?
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func menu(for event: NSEvent) -> NSMenu? {
        contextualMenu?(row(at: convert(event.locationInWindow, from: nil)))
    }
}
@MainActor private final class CandidateButton: NSButton {
    var contextualMenu: (() -> NSMenu?)?
    var candidateTarget: CandidateSelectionTarget?
    private var tracking = false
    private var pressedTarget: CandidateSelectionTarget?
    var actionTarget: CandidateSelectionTarget? { tracking ? pressedTarget : candidateTarget }
    override func mouseDown(with event: NSEvent) {
        tracking = true; pressedTarget = candidateTarget
        defer { tracking = false; pressedTarget = nil }
        super.mouseDown(with: event)
    }
    override func rightMouseDown(with event: NSEvent) {
        menu = contextualMenu?()
        super.rightMouseDown(with: event)
    }
}

@MainActor private final class CandidateRow: NSTableRowView {
    override func drawSelection(in dirtyRect: NSRect) {
        NSColor.selectedContentBackgroundColor.setFill()
        NSBezierPath(roundedRect: bounds.insetBy(dx: 3, dy: 1), xRadius: 5, yRadius: 5).fill()
    }
}

private struct CandidateBlockTarget {
    let candidate: Candidate.ID
    let index: Int
    let generation: UUID
}

private struct CandidateSelectionTarget {
    let candidate: Candidate.ID?
    let surface: String
    let index: Int
    let generation: UUID
}

private struct CandidatePageSnapshot {
    let rows: [String]
    let candidates: [Candidate]
    static let empty = Self(rows: [], candidates: [])
}

@MainActor private final class CandidateBlockButton: NSButton {
    var blockTarget: CandidateBlockTarget?
    private var tracking = false
    private var pressedTarget: CandidateBlockTarget?
    var actionTarget: CandidateBlockTarget? { tracking ? pressedTarget : blockTarget }
    init() {
        super.init(frame: .zero)
        image = NSImage(systemSymbolName: "minus.circle", accessibilityDescription: "候補に表示しない")
        imagePosition = .imageOnly; isBordered = false; refusesFirstResponder = true
        controlSize = .small; setButtonType(.momentaryChange)
    }
    required init?(coder: NSCoder) { nil }
    override func mouseDown(with event: NSEvent) {
        tracking = true; pressedTarget = blockTarget
        defer { tracking = false; pressedTarget = nil }
        super.mouseDown(with: event)
    }
    func configure(surface: String, reading: String, number: Int, target: CandidateBlockTarget?, shortcuts: CandidateShortcuts) {
        blockTarget = target; isHidden = target == nil; isEnabled = target != nil
        setAccessibilityIdentifier("OreoreIME.candidate.block.\(number)")
        setAccessibilityLabel("「\(surface)」を候補に表示しない")
        toolTip = "読み「\(reading)」の候補から「\(surface)」を除外します。選択後は\(shortcuts.block.display)でも除外できます。\(shortcuts.undo.display)で元に戻せます。"
    }
}

@MainActor private final class CandidateCell: NSTableCellView {
    let button = CandidateButton(title: "", target: nil, action: nil)
    let blockButton = CandidateBlockButton()
    private let number = NSTextField(labelWithString: "")
    override init(frame: NSRect) {
        super.init(frame: frame)
        button.isBordered = false; button.alignment = .left; button.refusesFirstResponder = true
        button.cell?.lineBreakMode = .byTruncatingTail
        button.setButtonType(.momentaryChange)
        number.font = .monospacedDigitSystemFont(ofSize: 11, weight: .regular)
        number.alignment = .right
        for view in [button, number, blockButton] { view.translatesAutoresizingMaskIntoConstraints = false; addSubview(view) }
        NSLayoutConstraint.activate([
            button.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 10),
            button.centerYAnchor.constraint(equalTo: centerYAnchor),
            button.heightAnchor.constraint(equalTo: heightAnchor),
            button.trailingAnchor.constraint(equalTo: number.leadingAnchor, constant: -10),
            number.widthAnchor.constraint(equalToConstant: 15),
            number.trailingAnchor.constraint(equalTo: blockButton.leadingAnchor, constant: -3),
            number.centerYAnchor.constraint(equalTo: centerYAnchor),
            blockButton.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -5),
            blockButton.centerYAnchor.constraint(equalTo: centerYAnchor),
            blockButton.widthAnchor.constraint(equalToConstant: 22),
            blockButton.heightAnchor.constraint(equalTo: heightAnchor)
        ])
    }
    required init?(coder: NSCoder) { nil }
    func configure(surface: String, number index: Int, selected: Bool, suggesting: Bool = false) {
        button.attributedTitle = NSAttributedString(string: surface, attributes: [
            .font: NSFont.systemFont(ofSize: 14),
            .foregroundColor: selected ? NSColor.selectedMenuItemTextColor : NSColor.labelColor
        ])
        button.setAccessibilityLabel(surface)
        button.setAccessibilityIdentifier("OreoreIME.candidate.\(index)")
        button.toolTip = "\(surface)（クリックで選択、Returnで確定）"
        number.setAccessibilityIdentifier("OreoreIME.candidate.shortcut.\(index)")
        number.stringValue = suggesting ? "" : "\(index)"
        number.textColor = selected ? .selectedMenuItemTextColor : .secondaryLabelColor
    }
}

/// Compact macOS candidate popover. The standard AppKit table handles drawing
/// and pointer interaction; keyboard navigation remains with the IMK session.
@MainActor final class CandidatePanel: NSObject, NSTableViewDataSource, NSTableViewDelegate {
    var onChoose: ((Int) -> Void)?
    var onPage: ((Int) -> Void)?
    var onRule: ((Candidate.ID, RuleKind) -> Void)?
    var onUndo: (() -> Void)?
    var onHelp: (() -> Void)?
    private let panel: CandidateWindow
    private let table = CandidateTable()
    private let scroll = NSScrollView()
    private let horizontalScroll = NSScrollView()
    private let horizontalStack = NSStackView()
    private var horizontal = false
    private var allCandidates: [Candidate] = []
    private var lastReading = ""
    private var lastCaret: NSRect?
    private var lastMessage: String?
    private var browsingPage = false
    private let status = NSTextField(labelWithString: "")
    private let previous = NSButton(image: NSImage(systemSymbolName: "chevron.up", accessibilityDescription: "前の候補")!, target: nil, action: nil)
    private let next = NSButton(image: NSImage(systemSymbolName: "chevron.down", accessibilityDescription: "次の候補")!, target: nil, action: nil)
    private let actionsButton = NSButton(image: NSImage(systemSymbolName: "ellipsis", accessibilityDescription: "候補の操作")!, target: nil, action: nil)
    private let undoButton = NSButton(title: "元に戻す", target: nil, action: nil)
    private var suggesting = false
    func setSuggestionMode(_ value: Bool) {
        suggesting = value; table.allowsEmptySelection = value; refreshCells()
    }
    private var canUndo = false
    private var shortcuts = CandidateShortcuts.defaults
    func setShortcuts(_ value: CandidateShortcuts) {
        guard shortcuts != value else { return }
        shortcuts = value; generation = UUID()
        undoButton.toolTip = "直前のルール変更を元に戻す（\(value.undo.display)）"
        refreshCells(); rebuildHorizontal()
    }
    private var page = CandidatePageSnapshot.empty
    private var visibleCandidates: [Candidate] { page.candidates }
    private var generation = UUID()
    private var rows: [String] { page.rows }
    private var pageStart = 0
    private var selectedIndex = 0
    private var contentWidth: CGFloat = 160
    private var placement: Placement?
    private var footerHeight: CGFloat = 28
    private var messageVisible = false
    private var paged = false
    private let rowHeight: CGFloat = 26
    private let preview: Bool

    init(preview: Bool = false) {
        self.preview = preview
        panel = CandidateWindow(preview: preview)
        super.init()
        let effect = NSVisualEffectView()
        effect.material = .popover; effect.blendingMode = .behindWindow; effect.state = .active
        effect.wantsLayer = true; effect.layer?.cornerRadius = 10; effect.layer?.masksToBounds = true
        panel.contentView = effect
        table.headerView = nil; table.backgroundColor = .clear; table.style = .plain
        table.rowHeight = rowHeight; table.intercellSpacing = .zero
        table.allowsMultipleSelection = false; table.allowsEmptySelection = false; table.allowsTypeSelect = false
        table.selectionHighlightStyle = .regular; table.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
        let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("candidate"))
        column.resizingMask = .autoresizingMask; table.addTableColumn(column)
        table.dataSource = self; table.delegate = self
        table.setAccessibilityIdentifier("OreoreIME.CandidateList")
        scroll.autohidesScrollers = true
        scroll.documentView = table; scroll.drawsBackground = false; scroll.borderType = .noBorder
        scroll.automaticallyAdjustsContentInsets = false; scroll.contentInsets = NSEdgeInsetsZero
        horizontalStack.orientation = .horizontal; horizontalStack.spacing = 2
        horizontalScroll.documentView = horizontalStack
        horizontalScroll.drawsBackground = false; horizontalScroll.borderType = .noBorder
        horizontalScroll.hasHorizontalScroller = true; horizontalScroll.autohidesScrollers = true
        status.font = .systemFont(ofSize: 11); status.textColor = .secondaryLabelColor
        status.lineBreakMode = .byWordWrapping; status.maximumNumberOfLines = 3
        table.contextualMenu = { [weak self] row in self?.menuForRow(row) }
        for button in [previous, next, actionsButton, undoButton] { button.isBordered = false; button.refusesFirstResponder = true; button.controlSize = .small; button.target = self }
        previous.action = #selector(previousPage); next.action = #selector(nextPage)
        actionsButton.action = #selector(openActions); undoButton.action = #selector(undoAction)
        actionsButton.toolTip = "候補を除外・先頭に固定・操作方法"
        actionsButton.setAccessibilityIdentifier("OreoreIME.candidate.actions")
        previous.setAccessibilityIdentifier("OreoreIME.candidate.previous-page")
        next.setAccessibilityIdentifier("OreoreIME.candidate.next-page")
        undoButton.setAccessibilityIdentifier("OreoreIME.candidate.undo")
        undoButton.setAccessibilityLabel("直前のルール変更を元に戻す")
        undoButton.toolTip = "直前のルール変更を元に戻す（⌃Z）"
        for view in [scroll, horizontalScroll, status, previous, next, actionsButton, undoButton] { effect.addSubview(view) }
    }
    func setUndoAvailable(_ available: Bool) { canUndo = available }
    func show(candidates: [Candidate], selected: Int, reading: String, caret: NSRect?, message: String?) {
        let selection = candidates.isEmpty ? 0 : min(max(0, selected), candidates.count - 1)
        allCandidates = candidates; lastReading = reading; lastCaret = caret; lastMessage = message
        pageStart = selection / 8 * 8; browsingPage = false
        displayPage(selection: selection)
    }
    private func displayPage(selection: Int) {
        let candidates = allCandidates, reading = lastReading, caret = lastCaret, message = lastMessage
        let visible = Array(candidates.dropFirst(pageStart).prefix(8))
        let nextPageData = CandidatePageSnapshot(rows: candidates.isEmpty ? [reading] : visible.map(\.key.surface), candidates: visible)
        guard !nextPageData.rows.isEmpty, !reading.isEmpty else { hide(); return }
        table.allowsEmptySelection = suggesting || !nextPageData.rows.indices.contains(selection - pageStart)
        generation = UUID()
        page = nextPageData
        // Publish one coherent page, then synchronize the table before any
        // frame/column changes can ask AppKit to draw its previous row range.
        table.reloadData()
        selectedIndex = selection
        let font = NSFont.systemFont(ofSize: 14)
        contentWidth = min(360, max(message == nil && !canUndo ? 150 : 280, (rows.map { ($0 as NSString).size(withAttributes: [.font: font]).width }.max() ?? 70) + 86))
        paged = candidates.count > 8
        if horizontal {
            contentWidth = min(720, max(150, rows.reduce(CGFloat(0)) { $0 + ($1 as NSString).size(withAttributes: [.font: font]).width + 66 } + 10))
        }
        messageVisible = message != nil
        footerHeight = messageVisible ? 90 : canUndo ? 52 : 28
        guard positionAndLayout(caret) else { hide(); return }
        if suggesting || !rows.indices.contains(selection - pageStart) { table.deselectAll(nil) }
        else { table.selectRowIndexes(IndexSet(integer: selection - pageStart), byExtendingSelection: false) }
        if rows.indices.contains(selection - pageStart) { table.scrollRowToVisible(suggesting ? 0 : selection - pageStart) }
        refreshCells()
        rebuildHorizontal()
        previous.isHidden = !paged; next.isHidden = !paged
        previous.isEnabled = pageStart > 0; next.isEnabled = pageStart + 8 < candidates.count
        undoButton.isHidden = !canUndo; undoButton.isEnabled = canUndo
        status.stringValue = message ?? "\(pageStart + 1)–\(min(pageStart + 8, candidates.count)) / \(candidates.count)"
        status.toolTip = message
        panel.orderFrontRegardless()
        if preview { panel.makeKeyAndOrderFront(nil); NSApp.activate() }
    }
    // Reserve the largest ordinary page before choosing a side. The side is
    // retained across loading, result, page and footer changes; resize/move is
    // applied atomically so AppKit cannot briefly move the opposite edge.
    private func positionAndLayout(_ caret: NSRect?) -> Bool {
        let screens = NSScreen.screens.map { ($0.frame, $0.visibleFrame) }
        let fullListHeight = CGFloat(horizontal ? 1 : rows.count) * rowHeight
        let wanted = panel.frameRect(forContentRect: NSRect(x: 0, y: 0, width: contentWidth, height: fullListHeight + footerHeight + 10)).size
        let chrome = wanted.height - fullListHeight - footerHeight - 10
        let proposed = Self.stablePlacement(size: wanted, caret: caret, screens: screens,
            pointer: NSEvent.mouseLocation, previous: placement, reserveHeight: 334 + chrome, minimumSpace: 126 + chrome)
        let content = panel.contentRect(forFrameRect: proposed.frame)
        let footer = min(footerHeight, max(28, content.height - rowHeight - 10))
        let listHeight = min(fullListHeight, floor(max(0, content.height - footer - 10) / rowHeight) * rowHeight)
        guard listHeight >= rowHeight else { panel.orderOut(nil); return false }
        let rounded = panel.frameRect(forContentRect: NSRect(x: 0, y: 0, width: content.width, height: listHeight + footer + 10)).size
        let resolved = Self.stablePlacement(size: rounded, caret: caret, screens: screens,
            pointer: NSEvent.mouseLocation, previous: proposed, reserveHeight: 334 + chrome, minimumSpace: 126 + chrome)
        placement = resolved
        if panel.frame != resolved.frame { panel.setFrame(resolved.frame, display: false, animate: false) }
        let width = panel.contentView?.bounds.width ?? content.width
        let clipped = listHeight < fullListHeight
        if scroll.hasVerticalScroller != clipped { scroll.hasVerticalScroller = clipped }
        let scrollFrame = NSRect(x: 5, y: footer + 5, width: max(1, width - 10), height: listHeight)
        if scroll.frame != scrollFrame { scroll.frame = scrollFrame }
        scroll.isHidden = horizontal; horizontalScroll.isHidden = !horizontal
        horizontalScroll.frame = scrollFrame
        let tableFrame = NSRect(x: 0, y: 0, width: scroll.contentSize.width, height: fullListHeight)
        if table.frame != tableFrame { table.frame = tableFrame }
        if table.tableColumns[0].width != scroll.contentSize.width { table.tableColumns[0].width = scroll.contentSize.width }
        previous.frame = NSRect(x: width - 52, y: 2, width: 26, height: 26)
        next.frame = NSRect(x: width - 26, y: 2, width: 26, height: 26)
        actionsButton.frame = NSRect(x: width - (paged ? 80 : 28), y: 2, width: 26, height: 26)
        undoButton.frame = NSRect(x: 8, y: messageVisible && footer >= 90 ? 27 : footer >= 52 && !messageVisible ? 25 : 2, width: 90, height: 25)
        status.isHidden = (!messageVisible && !paged) || (messageVisible && footer < 48)
        status.frame = messageVisible
            ? NSRect(x: 11, y: footer >= 90 ? 54 : 30, width: max(1, width - 22), height: footer >= 90 ? 32 : max(0, footer - 34))
            : NSRect(x: 11, y: 8, width: max(1, width - (paged ? 94 : 42)), height: 15)
        return true
    }
    func updateCaret(_ caret: NSRect?) {
        guard !rows.isEmpty else { return }
        guard let caret else { panel.orderOut(nil); return }
        lastCaret = caret
        let previousHeight = scroll.frame.height
        guard positionAndLayout(caret) else { return }
        if scroll.frame.height != previousHeight, table.selectedRow >= 0 { table.scrollRowToVisible(table.selectedRow) }
        if !panel.isVisible { panel.orderFrontRegardless() }
    }
    enum PlacementSide { case below, above }
    struct Placement {
        let frame: NSRect
        let side: PlacementSide
        let screen: NSRect
        let anchor: NSRect
    }
    static func stablePlacement(size: NSSize, caret: NSRect?, screens: [(frame: NSRect, visible: NSRect)],
                                pointer: NSPoint, previous: Placement? = nil,
                                reserveHeight: CGFloat = 334, minimumSpace: CGFloat = 126) -> Placement {
        let point = caret?.origin ?? previous?.anchor.origin ?? pointer
        let screen = screens.first { $0.frame.contains(point) } ?? screens.first
        let bounds = screen?.visible ?? NSRect(x: 0, y: 0, width: 1024, height: 768)
        let screenFrame = screen?.frame ?? bounds
        let anchor = caret ?? previous?.anchor ?? NSRect(x: bounds.midX - size.width / 2, y: bounds.midY, width: 0, height: 0)
        let below = max(0, anchor.minY - 5 - bounds.minY)
        let above = max(0, bounds.maxY - anchor.maxY - 5)
        var side: PlacementSide
        if let previous, previous.screen == screenFrame {
            side = previous.side
            // Only actual lack of room can change an established side. The
            // threshold is independent of the current number of candidates.
            if side == .below && below < minimumSpace && above >= minimumSpace { side = .above }
            else if side == .above && above < minimumSpace && below >= minimumSpace { side = .below }
        } else if below >= reserveHeight { side = .below }
        else if above >= reserveHeight { side = .above }
        else { side = below >= above ? .below : .above }
        let width = min(size.width, bounds.width)
        let height = min(size.height, side == .below ? below : above)
        let x = min(max(bounds.minX, anchor.minX), bounds.maxX - width)
        let y = side == .below ? anchor.minY - 5 - height : anchor.maxY + 5
        return Placement(frame: NSRect(x: x, y: min(max(bounds.minY, y), bounds.maxY - height), width: width, height: height),
            side: side, screen: screenFrame, anchor: anchor)
    }
    static func positionedFrame(size: NSSize, caret: NSRect?, screens: [(frame: NSRect, visible: NSRect)], pointer: NSPoint) -> NSRect {
        stablePlacement(size: size, caret: caret, screens: screens, pointer: pointer).frame
    }
    func hide() {
        placement = nil; generation = UUID(); page = .empty
        table.reloadData(); table.deselectAll(nil)
        panel.orderOut(nil)
        allCandidates = []; horizontal = false; browsingPage = false
    }
    func selectionMatches(_ index: Int) -> Bool {
        panel.isVisible && selectedIndex == index && (browsingPage || table.selectedRow == index - pageStart)
    }
    func scrollPage(_ delta: Int) {
        guard panel.isVisible, !allCandidates.isEmpty else { return }
        let next = min(max(0, pageStart / 8 + delta), (allCandidates.count - 1) / 8) * 8
        guard next != pageStart else { return }
        pageStart = next; browsingPage = true; displayPage(selection: selectedIndex)
    }
    func toggleLayout() {
        guard panel.isVisible else { return }
        horizontal.toggle(); displayPage(selection: selectedIndex)
    }
    private func rebuildHorizontal() {
        horizontalStack.arrangedSubviews.forEach { horizontalStack.removeArrangedSubview($0); $0.removeFromSuperview() }
        guard horizontal else { return }
        let font = NSFont.systemFont(ofSize: 14)
        var width: CGFloat = 0
        for (row, surface) in rows.enumerated() {
            let button = CandidateButton(title: suggesting ? surface : "\(row + 1) \(surface)", target: self, action: #selector(choose(_:)))
            button.font = font; button.isBordered = false; button.refusesFirstResponder = true; button.tag = row
            button.cell?.lineBreakMode = .byTruncatingTail
            button.setAccessibilityIdentifier("OreoreIME.candidate.horizontal.\(row + 1)")
            button.setAccessibilityLabel(surface)
            button.toolTip = "\(surface)（クリックで選択、Returnで確定）"
            configureChoice(button, row: row)
            let selected = !suggesting && pageStart + row == selectedIndex
            button.attributedTitle = NSAttributedString(string: button.title, attributes: [.font: font,
                .foregroundColor: selected ? NSColor.selectedMenuItemTextColor : NSColor.labelColor])
            if selected {
                button.wantsLayer = true; button.layer?.cornerRadius = 5
                button.layer?.backgroundColor = NSColor.selectedContentBackgroundColor.cgColor
                button.contentTintColor = .selectedMenuItemTextColor
            }
            let size = min(334, (button.title as NSString).size(withAttributes: [.font: font]).width + 24)
            button.widthAnchor.constraint(equalToConstant: size).isActive = true
            button.heightAnchor.constraint(equalToConstant: rowHeight).isActive = true
            let block = CandidateBlockButton()
            configureBlock(block, row: row)
            block.widthAnchor.constraint(equalToConstant: 22).isActive = true
            block.heightAnchor.constraint(equalToConstant: rowHeight).isActive = true
            let group = NSStackView(views: [button, block])
            group.orientation = .horizontal; group.spacing = 0
            group.identifier = NSUserInterfaceItemIdentifier("candidateGroup.\(row)")
            horizontalStack.addArrangedSubview(group); width += size + 24
        }
        horizontalStack.frame = NSRect(x: 0, y: 0, width: width, height: rowHeight)
        horizontalStack.layoutSubtreeIfNeeded()
        if let selected = horizontalStack.arrangedSubviews.first(where: { $0.identifier?.rawValue == "candidateGroup.\(selectedIndex - pageStart)" }) {
            horizontalStack.scrollToVisible(selected.frame)
        }
    }
    func select(_ index: Int) -> Bool {
        let row = index - pageStart
        guard rows.indices.contains(row) else { return false }
        selectedIndex = index
        table.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
        table.scrollRowToVisible(row)
        refreshCells()
        rebuildHorizontal()
        return selectionMatches(index)
    }
    func selectLine(_ line: Int) -> String? {
        guard rows.indices.contains(line) else { return nil }
        let surface = rows[line], token = generation
        guard selectLineIndex(line) != nil, token == generation else { return nil }
        return surface
    }
    func selectLineIndex(_ line: Int) -> Int? {
        guard rows.indices.contains(line), select(pageStart + line) else { return nil }
        return pageStart + line
    }
    func numberOfRows(in tableView: NSTableView) -> Int { rows.count }
    func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? { CandidateRow() }
    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        guard rows.indices.contains(row) else { return nil }
        let surface = rows[row], token = generation
        let cell = tableView.makeView(withIdentifier: NSUserInterfaceItemIdentifier("candidateCell"), owner: self) as? CandidateCell ?? CandidateCell()
        guard generation == token else { return nil }
        cell.identifier = NSUserInterfaceItemIdentifier("candidateCell")
        cell.configure(surface: surface, number: row + 1, selected: row == table.selectedRow, suggesting: suggesting)
        cell.button.tag = row; cell.button.target = self; cell.button.action = #selector(choose(_:))
        configureChoice(cell.button, row: row)
        configureBlock(cell.blockButton, row: row)
        return cell
    }
    private func refreshCells() {
        let snapshot = page, token = generation
        for row in snapshot.rows.indices {
            if let cell = table.view(atColumn: 0, row: row, makeIfNecessary: false) as? CandidateCell {
                guard token == generation else { return }
                cell.configure(surface: snapshot.rows[row], number: row + 1, selected: row == table.selectedRow, suggesting: suggesting)
                configureChoice(cell.button, row: row)
                configureBlock(cell.blockButton, row: row)
            }
        }
    }
    private func configureBlock(_ button: CandidateBlockButton, row: Int) {
        guard rows.indices.contains(row) else { button.blockTarget = nil; button.isEnabled = false; return }
        let candidate = visibleCandidates.indices.contains(row) ? visibleCandidates[row] : nil
        let target = candidate.map { CandidateBlockTarget(candidate: $0.id, index: pageStart + row, generation: generation) }
        button.configure(surface: rows[row], reading: candidate?.key.reading ?? lastReading, number: row + 1, target: target, shortcuts: shortcuts)
        button.target = self; button.action = #selector(blockCandidate(_:))
    }
    private func configureChoice(_ button: CandidateButton, row: Int) {
        guard rows.indices.contains(row) else { button.candidateTarget = nil; return }
        let target = CandidateSelectionTarget(candidate: visibleCandidates.indices.contains(row) ? visibleCandidates[row].id : nil,
            surface: rows[row], index: pageStart + row, generation: generation)
        button.candidateTarget = target
        button.contextualMenu = { [weak self] in
            guard let self, self.validChoice(target) else { return nil }
            return self.menuForRow(target.index - self.pageStart)
        }
    }
    private func validChoice(_ target: CandidateSelectionTarget) -> Bool {
        let row = target.index - pageStart
        guard panel.isVisible, target.generation == generation,
              rows.indices.contains(row), rows[row] == target.surface else { return false }
        if let candidate = target.candidate {
            return allCandidates.indices.contains(target.index) && allCandidates[target.index].id == candidate
        }
        return allCandidates.isEmpty && row == 0
    }
    @objc private func blockCandidate(_ sender: CandidateBlockButton) {
        guard let target = sender.actionTarget, target.generation == generation,
              allCandidates.indices.contains(target.index), allCandidates[target.index].id == target.candidate,
              select(target.index) else { return }
        onRule?(target.candidate, .block)
    }
    @objc private func choose(_ sender: NSButton) {
        guard let target = (sender as? CandidateButton)?.actionTarget,
              validChoice(target), select(target.index), validChoice(target) else { return }
        onChoose?(target.index)
    }
    @objc private func previousPage() { onPage?(-1) }
    @objc private func nextPage() { onPage?(1) }
    // Menus capture candidate identity and this rendering's generation. A delayed
    // action from an old page or a hidden session cannot act on a new candidate.
    func menuForRow(_ row: Int, selecting: Bool = true) -> NSMenu? {
        guard rows.indices.contains(row) else { return nil }
        if selecting { guard select(pageStart + row) else { return nil } }
        let menu = NSMenu(); menu.autoenablesItems = false
        if visibleCandidates.indices.contains(row) {
            let candidate = visibleCandidates[row], token = generation
            for (title, kind, key) in [("この候補を除外", RuleKind.block, "\u{8}"), ("先頭に固定", .pin, "p"), ("優先度を上げる", .boost, "\u{F700}"), ("優先度を下げる", .demote, "\u{F701}")] {
                let item = NSMenuItem(title: title, action: #selector(applyMenuRule(_:)), keyEquivalent: key)
                item.keyEquivalentModifierMask = kind == .block ? [.control] : [.control, .option]
                if kind == .block { apply(shortcuts.block, to: item) }
                item.target = self; item.representedObject = MenuRule(candidate: candidate.id, index: pageStart + row, kind: kind, generation: token)
                menu.addItem(item)
            }
            menu.addItem(.separator())
        }
        let undo = NSMenuItem(title: "直前のルール変更を元に戻す", action: #selector(undoMenuAction(_:)), keyEquivalent: "z")
        undo.keyEquivalentModifierMask = [.control]; undo.target = self; undo.isEnabled = canUndo
        apply(shortcuts.undo, to: undo)
        undo.representedObject = generation
        menu.addItem(undo); menu.addItem(.separator())
        let help = NSMenuItem(title: "入力とショートカット…", action: #selector(helpAction), keyEquivalent: "")
        help.target = self; menu.addItem(help)
        return menu
    }
    private func apply(_ shortcut: CandidateShortcut, to item: NSMenuItem) {
        item.keyEquivalent = shortcut.code == 51 ? "\u{8}" : shortcut.code == 117 ? "\u{F728}" : (CandidateShortcut.keyNames[shortcut.code] ?? "").lowercased()
        var flags: NSEvent.ModifierFlags = []
        if shortcut.modifiers.contains(.control) { flags.insert(.control) }
        if shortcut.modifiers.contains(.option) { flags.insert(.option) }
        if shortcut.modifiers.contains(.command) { flags.insert(.command) }
        if shortcut.modifiers.contains(.shift) { flags.insert(.shift) }
        item.keyEquivalentModifierMask = flags
    }
    private struct MenuRule { let candidate: Candidate.ID; let index: Int; let kind: RuleKind; let generation: UUID }
    @objc private func applyMenuRule(_ sender: NSMenuItem) {
        guard let rule = sender.representedObject as? MenuRule, rule.generation == generation,
              select(rule.index) else { return }
        onRule?(rule.candidate, rule.kind)
    }
    @objc private func openActions() {
        menuForRow(selectedIndex - pageStart)?.popUp(positioning: nil, at: NSPoint(x: actionsButton.frame.minX, y: actionsButton.frame.maxY), in: actionsButton.superview)
    }
    @objc private func undoAction() { guard panel.isVisible, canUndo else { return }; onUndo?() }
    @objc private func undoMenuAction(_ sender: NSMenuItem) {
        guard sender.representedObject as? UUID == generation else { return }
        undoAction()
    }
    @objc private func helpAction() { onHelp?() }
}
