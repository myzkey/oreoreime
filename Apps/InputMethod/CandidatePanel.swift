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

/// Long enough to follow by eye. Nothing waits for these to finish.
private enum Motion {
    static let appear: TimeInterval = 0.16
    static let slide: TimeInterval = 0.18
    static let resize: TimeInterval = 0.22
    static let turn: TimeInterval = 0.24
    static let pop: TimeInterval = 0.28
    static let flash: TimeInterval = 0.24
    static let farewell: TimeInterval = 0.3
}

private extension CATransform3D {
    /// View layers scale from their corner; this keeps `point` in place instead.
    static func scale(_ scale: CGFloat, around point: NSPoint) -> CATransform3D {
        CATransform3DTranslate(CATransform3DScale(CATransform3DMakeTranslation(point.x, point.y, 0), scale, scale, 1), -point.x, -point.y, 0)
    }
}

/// What remains on screen for a moment after a candidate is confirmed. The panel
/// itself is already closed, so nothing here can be clicked or delay a key.
@MainActor final class CandidateFarewell: NSPanel {
    private let stage = NSView()
    private let tint = CandidateTint()
    private let content = NSView()
    private var closing: Task<Void, Never>?
    init(background: NSView) {
        super.init(contentRect: NSRect(x: 0, y: 0, width: 160, height: 100), styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        identifier = NSUserInterfaceItemIdentifier("OreoreIME.Farewell")
        level = .popUpMenu; isOpaque = false; backgroundColor = .clear; hasShadow = false
        ignoresMouseEvents = true; hidesOnDeactivate = false; isReleasedWhenClosed = false
        setAccessibilityElement(false); setAccessibilityHidden(true)
        let container = NSView(); container.wantsLayer = true; contentView = container
        stage.wantsLayer = true; stage.frame = container.bounds; stage.autoresizingMask = [.width, .height]
        container.addSubview(stage)
        for view in [background, tint, content] {
            view.frame = stage.bounds; view.autoresizingMask = [.width, .height]; stage.addSubview(view)
        }
        content.wantsLayer = true
    }
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }
    func play(over panel: NSWindow, views: [NSView], selection: NSRect?, tintOpacity: CGFloat, towardTop: Bool) {
        guard let source = panel.contentView else { return }
        dismiss()
        setFrame(panel.frame, display: false)
        appearance = panel.effectiveAppearance
        tint.opacity = tintOpacity
        content.subviews.forEach { $0.removeFromSuperview() }
        var flash: CALayer?
        if let selection {
            let pill = CandidateHighlight(); content.addSubview(pill); pill.move(to: selection, animated: false)
            let light = CALayer(); light.frame = pill.bounds; light.cornerRadius = 5
            light.backgroundColor = .white; light.opacity = 0
            pill.layer?.addSublayer(light); flash = light
        }
        for view in views where !view.isHidden && !view.bounds.isEmpty {
            guard let image = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { continue }
            view.cacheDisplay(in: view.bounds, to: image)
            let picture = NSImage(size: view.bounds.size); picture.addRepresentation(image)
            let copy = NSImageView(frame: source.convert(view.bounds, from: view)); copy.image = picture; copy.imageScaling = .scaleNone
            content.addSubview(copy)
        }
        alphaValue = panel.alphaValue
        orderFrontRegardless()
        let glow = CABasicAnimation(keyPath: "opacity"); glow.fromValue = 0.55; glow.toValue = 0; glow.duration = Motion.flash
        flash?.add(glow, forKey: "flash")
        let corner = NSPoint(x: 0, y: towardTop ? stage.bounds.height : 0)
        let shrink = CABasicAnimation(keyPath: "transform")
        shrink.fromValue = NSValue(caTransform3D: CATransform3DIdentity)
        shrink.toValue = NSValue(caTransform3D: .scale(0.82, around: corner))
        shrink.duration = Motion.farewell; shrink.timingFunction = CAMediaTimingFunction(name: .easeIn)
        shrink.fillMode = .forwards; shrink.isRemovedOnCompletion = false
        stage.layer?.add(shrink, forKey: "shrink")
        NSAnimationContext.runAnimationGroup { context in
            context.duration = Motion.farewell; context.timingFunction = CAMediaTimingFunction(name: .easeIn)
            animator().alphaValue = 0
        }
        closing = Task { @MainActor [weak self] in
            do { try await Task.sleep(for: .seconds(Motion.farewell + 0.02)) } catch { return }
            self?.dismiss()
        }
    }
    func dismiss() {
        closing?.cancel(); closing = nil
        guard isVisible else { return }
        orderOut(nil); stage.layer?.removeAllAnimations()
        // The confirmed text must not stay behind in an invisible window.
        content.subviews.forEach { $0.removeFromSuperview() }
    }
}

/// Selection background behind the table. Its frame is always final; only the
/// drawing travels, so selection and confirmation never wait for the motion.
@MainActor final class CandidateHighlight: NSView {
    private static let slide = "slide"
    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true; layer?.cornerRadius = 5; isHidden = true
        setAccessibilityElement(false)
    }
    required init?(coder: NSCoder) { nil }
    override var wantsUpdateLayer: Bool { true }
    override func updateLayer() { layer?.backgroundColor = NSColor.selectedContentBackgroundColor.cgColor }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
    func move(to target: NSRect?, animated: Bool) {
        guard let target else { isHidden = true; layer?.removeAnimation(forKey: Self.slide); return }
        let slides = animated && !isHidden && frame.size == target.size
        if !isHidden, frame == target { return }
        // Continue from what is on screen when keys arrive faster than the motion.
        let start = layer?.presentation()?.position
        layer?.removeAnimation(forKey: Self.slide)
        frame = target; isHidden = false
        guard slides, let layer, let start else { return }
        let animation = CABasicAnimation(keyPath: "position")
        animation.fromValue = NSValue(point: start); animation.duration = Motion.slide
        animation.timingFunction = CAMediaTimingFunction(name: .easeOut)
        layer.add(animation, forKey: Self.slide)
    }
    /// Travels in with the row of a new page.
    func arrive(from distance: CGFloat) {
        guard !isHidden, let layer else { return }
        let travel = CABasicAnimation(keyPath: "transform.translation.y"); travel.fromValue = distance; travel.toValue = 0
        let fade = CABasicAnimation(keyPath: "opacity"); fade.fromValue = 0; fade.toValue = 1
        let group = CAAnimationGroup(); group.animations = [travel, fade]
        group.duration = Motion.turn; group.timingFunction = CAMediaTimingFunction(name: .easeOut)
        layer.add(group, forKey: "arrive")
    }
    func stopArriving() { layer?.removeAnimation(forKey: "arrive") }
}

@MainActor private final class CandidateRow: NSTableRowView {
    var drawsSelection: () -> Bool = { true }
    override func drawSelection(in dirtyRect: NSRect) {
        guard drawsSelection() else { return }
        NSColor.selectedContentBackgroundColor.setFill()
        NSBezierPath(roundedRect: bounds.insetBy(dx: 3, dy: 1), xRadius: 5, yRadius: 5).fill()
    }
}

/// Solid colour laid over the glass; the less transparent, the more it covers.
@MainActor final class CandidateTint: NSView {
    var opacity: CGFloat = 0 { didSet { if opacity != oldValue { needsDisplay = true } } }
    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true; layer?.cornerRadius = 10; setAccessibilityElement(false)
    }
    required init?(coder: NSCoder) { nil }
    override var wantsUpdateLayer: Bool { true }
    override func updateLayer() { layer?.backgroundColor = NSColor.windowBackgroundColor.withAlphaComponent(opacity).cgColor }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}

private extension NSColor {
    /// Secondary text that stays legible over a mostly transparent panel.
    static let candidateDetail = NSColor(name: nil) { appearance in
        appearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua ? NSColor(white: 1, alpha: 0.8) : NSColor(white: 0, alpha: 0.7)
    }
}

/// The whole text above the list, divided into phrases, with the one being
/// corrected marked. How the text itself is drawn is up to each application.
@MainActor final class CandidatePhraseBar: NSView {
    static let height: CGFloat = 30
    private static let gap: CGFloat = 4, padding: CGFloat = 6
    private(set) var phrases: [String] = []
    private(set) var focus: Int?
    override init(frame: NSRect) {
        super.init(frame: frame)
        isHidden = true; clipsToBounds = true
        setAccessibilityElement(true); setAccessibilityRole(.staticText)
        setAccessibilityIdentifier("OreoreIME.candidate.phrases")
    }
    required init?(coder: NSCoder) { nil }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
    func update(_ phrases: [String], focus: Int?) {
        self.phrases = phrases; self.focus = focus; isHidden = phrases.isEmpty; needsDisplay = true
        guard let focus, phrases.indices.contains(focus) else {
            setAccessibilityLabel("文節の区切り"); setAccessibilityValue(phrases.joined(separator: "、")); return
        }
        setAccessibilityLabel("変換中の文節"); setAccessibilityValue("\(phrases[focus])（\(focus + 1) / \(phrases.count)）")
    }
    private func text(_ index: Int) -> NSAttributedString {
        NSAttributedString(string: phrases[index], attributes: [
            .font: NSFont.systemFont(ofSize: 13, weight: index == focus ? .semibold : .regular),
            .foregroundColor: index == focus || focus == nil ? NSColor.labelColor : .candidateDetail
        ])
    }
    private var widths: [CGFloat] { phrases.indices.map { ceil(text($0).size().width) + Self.padding * 2 } }
    var wantedWidth: CGFloat { widths.reduce(0) { $0 + $1 + Self.gap } + 6 }
    /// Where each phrase is drawn; a long text scrolls to keep the focus in view.
    var frames: [NSRect] {
        var x: CGFloat = 3
        var result = widths.map { width in
            defer { x += width + Self.gap }
            return NSRect(x: x, y: 5, width: width, height: bounds.height - 9)
        }
        guard let focus, result.indices.contains(focus), x > bounds.width else { return result }
        let offset = min(max(0, result[focus].midX - bounds.width / 2), max(0, x + 1 - bounds.width))
        for index in result.indices { result[index].origin.x -= offset }
        return result
    }
    override func draw(_ dirtyRect: NSRect) {
        for (index, frame) in frames.enumerated() {
            let pill = NSBezierPath(roundedRect: frame.insetBy(dx: 0.75, dy: 0.75), xRadius: 5, yRadius: 5)
            if index != focus { NSColor.labelColor.withAlphaComponent(0.12).setFill(); pill.fill() }
            else {
                NSColor.controlAccentColor.withAlphaComponent(0.25).setFill(); pill.fill()
                NSColor.controlAccentColor.setStroke(); pill.lineWidth = 1.5; pill.stroke()
            }
            let text = text(index), size = text.size()
            text.draw(at: NSPoint(x: frame.minX + Self.padding, y: frame.midY - size.height / 2))
        }
        NSColor.separatorColor.setFill()
        NSRect(x: 3, y: 0, width: bounds.width - 6, height: 1).fill()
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

/// Says of a word that it corrects the reading, so that it is not taken for one of its spellings,
/// of a snippet how it is called and begins, and of a word the user registered that it is theirs:
/// its annotation, then the book that stands for the user dictionary in Settings.
@MainActor private enum CandidateNote {
    static let font = NSFont.systemFont(ofSize: 11)
    static func text(_ candidate: Candidate?, marks: Bool) -> String {
        if let detail = candidate?.detail { return "  " + detail }
        if let snippet = candidate?.snippet { return (snippet.command.isEmpty ? "" : "  ;\(snippet.command)") + "  " + snippet.preview(14) }
        if candidate?.corrected != nil { return "  もしかして" }
        guard isMarked(candidate, marks: marks), let annotation = candidate?.registration else { return "" }
        let shown = brief(annotation)
        return shown.isEmpty ? "" : "  " + shown
    }
    static func isMarked(_ candidate: Candidate?, marks: Bool) -> Bool {
        guard let candidate, marks, candidate.isRegistered else { return false }
        return candidate.detail == nil && candidate.snippet == nil && candidate.corrected == nil
    }
    /// The note in the colour of the rest of the row, with the mark after it.
    static func attributed(_ candidate: Candidate?, marks: Bool, color: NSColor) -> NSAttributedString {
        let result = NSMutableAttributedString(string: text(candidate, marks: marks), attributes: [.font: font, .foregroundColor: color])
        guard isMarked(candidate, marks: marks) else { return result }
        result.append(NSAttributedString(string: "  ", attributes: [.font: font]))
        guard let symbol = NSImage(systemSymbolName: "book.closed", accessibilityDescription: "ユーザ辞書")?
            .withSymbolConfiguration(NSImage.SymbolConfiguration(pointSize: 11, weight: .regular).applying(.init(paletteColors: [color]))) else { return result }
        let attachment = NSTextAttachment(); attachment.image = symbol
        attachment.bounds = NSRect(x: 0, y: (font.capHeight - symbol.size.height) / 2, width: symbol.size.width, height: symbol.size.height)
        result.append(NSAttributedString(attachment: attachment))
        return result
    }
    private static let markWidth = attributed(Candidate(key: try! CandidateKey(reading: "あ", surface: "あ"), span: TextSpan(count: 1), engineRank: 0, registration: ""), marks: true, color: .labelColor).size().width
    static func width(_ candidate: Candidate?, marks: Bool) -> CGFloat {
        ceil((text(candidate, marks: marks) as NSString).size(withAttributes: [.font: font]).width + (isMarked(candidate, marks: marks) ? markWidth : 0))
    }
    static func spoken(_ surface: String, _ candidate: Candidate?, marks: Bool) -> String {
        let note = text(candidate, marks: marks).trimmingCharacters(in: .whitespaces)
        let parts = [surface] + (note.isEmpty ? [] : [note]) + (isMarked(candidate, marks: marks) ? ["ユーザ辞書"] : [])
        return parts.joined(separator: "、")
    }
    /// An annotation may be long or span lines; the list shows how it begins.
    private static func brief(_ annotation: String) -> String {
        let line = annotation.prefix(200).split(whereSeparator: \.isWhitespace).joined(separator: " ")
        return line.count > 14 || annotation.count > 200 ? line.prefix(14) + "…" : line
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
    static let selectedEmojiSize: CGFloat = 21
    func pop() {
        button.wantsLayer = true; layoutSubtreeIfNeeded()
        let middle = NSPoint(x: Self.selectedEmojiSize / 2, y: button.bounds.midY)
        let animation = CAKeyframeAnimation(keyPath: "transform")
        animation.values = [14 / Self.selectedEmojiSize, 1.14, 1].map { NSValue(caTransform3D: .scale($0, around: middle)) }
        animation.keyTimes = [0, 0.6, 1]; animation.duration = Motion.pop
        animation.timingFunctions = [CAMediaTimingFunction(name: .easeOut), CAMediaTimingFunction(name: .easeInEaseOut)]
        button.layer?.add(animation, forKey: "pop")
    }
    func stopPop() { button.layer?.removeAnimation(forKey: "pop") }
    func configure(surface: String, candidate: Candidate? = nil, marks: Bool = true, number index: Int, selected: Bool, suggesting: Bool = false) {
        let note = CandidateNote.attributed(candidate, marks: marks, color: selected ? NSColor.selectedMenuItemTextColor : .candidateDetail)
        if button.title != surface + note.string { stopPop() }
        let title = NSMutableAttributedString(string: surface, attributes: [
            .font: NSFont.systemFont(ofSize: selected && surface.isEmoji ? Self.selectedEmojiSize : 14),
            .foregroundColor: selected ? NSColor.selectedMenuItemTextColor : NSColor.labelColor
        ])
        title.append(note)
        button.attributedTitle = title
        button.setAccessibilityLabel(CandidateNote.spoken(surface, candidate, marks: marks))
        button.setAccessibilityIdentifier("OreoreIME.candidate.\(index)")
        button.toolTip = "\(surface)（クリックで選択、Returnで確定）"
        number.setAccessibilityIdentifier("OreoreIME.candidate.shortcut.\(index)")
        number.stringValue = suggesting ? "" : "\(index)"
        number.textColor = selected ? .selectedMenuItemTextColor : .candidateDetail
        blockButton.contentTintColor = selected ? .selectedMenuItemTextColor : .candidateDetail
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
    private let highlight = CandidateHighlight()
    private var highlightedPage: [Candidate.ID] = []
    private var shownList: (candidates: [Candidate.ID], start: Int) = ([], 0)
    private var poppedEmoji: Candidate.ID?
    private lazy var farewell = CandidateFarewell(background: Self.makeBackground())
    private let tint = CandidateTint()
    private let appearance: @MainActor () -> CandidateAppearance
    private let systemReducesMotion: @MainActor () -> Bool
    private func reduceMotion() -> Bool { systemReducesMotion() || !appearance().animates }
    private let horizontalScroll = NSScrollView()
    private let horizontalStack = NSStackView()
    private var horizontal = false
    private var marksRegistered = true
    private var allCandidates: [Candidate] = []
    private var lastReading = ""
    private var lastCaret: NSRect?
    private var lastMessage: String?
    private var browsingPage = false
    private let phraseBar = CandidatePhraseBar()
    private var headerHeight: CGFloat { phraseBar.phrases.isEmpty ? 0 : CandidatePhraseBar.height }
    private let status = NSTextField(labelWithString: "")
    private let previous = NSButton(image: NSImage(systemSymbolName: "chevron.up", accessibilityDescription: "前の候補")!, target: nil, action: nil)
    private let next = NSButton(image: NSImage(systemSymbolName: "chevron.down", accessibilityDescription: "次の候補")!, target: nil, action: nil)
    private let actionsButton = NSButton(image: NSImage(systemSymbolName: "ellipsis", accessibilityDescription: "候補の操作")!, target: nil, action: nil)
    private let undoButton = NSButton(image: NSImage(systemSymbolName: "arrow.uturn.backward", accessibilityDescription: "元に戻す")!, target: nil, action: nil)
    private var suggesting = false
    func setSuggestionMode(_ value: Bool) {
        suggesting = value; table.allowsEmptySelection = value; refreshCells()
    }
    func setPhrases(_ phrases: [String], focus: Int?) { phraseBar.update(phrases, focus: focus) }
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
    private func candidate(at row: Int) -> Candidate? { visibleCandidates.indices.contains(row) ? visibleCandidates[row] : nil }
    private func noteWidth(_ row: Int) -> CGFloat { CandidateNote.width(candidate(at: row), marks: marksRegistered) }
    private func spoken(_ surface: String, _ row: Int) -> String { CandidateNote.spoken(surface, candidate(at: row), marks: marksRegistered) }
    private var pageStart = 0
    private var selectedIndex = 0
    private var contentWidth: CGFloat = 160
    private var widthOwner: (reading: String, horizontal: Bool)?
    private var placement: Placement?
    private var footerHeight: CGFloat = 28
    private var naturalWidth: CGFloat = 176
    /// A vertical list always has room for a whole page, so that typing on
    /// never makes the panel taller or shorter.
    private var shownRows: Int { horizontal ? 1 : 8 }
    private var holdRelease: Task<Void, Never>?
    private var contentLayout = ContentLayout()
    private var resize: Resize?
    private var resizeLink: CADisplayLink?
    private var resizeDeadline: Task<Void, Never>?
    private var messageVisible = false
    private var paged = false
    private let rowHeight: CGFloat = 26
    private let preview: Bool

    init(preview: Bool = false, reduceMotion: @escaping @MainActor () -> Bool = { NSWorkspace.shared.accessibilityDisplayShouldReduceMotion },
         appearance: @escaping @MainActor () -> CandidateAppearance = { CandidateAppearance(preferences: .standard) }) {
        self.preview = preview; systemReducesMotion = reduceMotion; self.appearance = appearance
        panel = CandidateWindow(preview: preview)
        super.init()
        let container = NSView(), background = Self.makeBackground()
        panel.contentView = container
        background.frame = container.bounds; background.autoresizingMask = [.width, .height]
        container.addSubview(background)
        tint.frame = container.bounds; tint.autoresizingMask = [.width, .height]
        container.addSubview(tint)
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
        status.font = .systemFont(ofSize: 11); status.textColor = .candidateDetail
        status.lineBreakMode = .byWordWrapping; status.maximumNumberOfLines = 3
        table.contextualMenu = { [weak self] row in self?.menuForRow(row) }
        for button in [previous, next, actionsButton, undoButton] { button.isBordered = false; button.refusesFirstResponder = true; button.controlSize = .small; button.contentTintColor = .candidateDetail; button.target = self }
        previous.action = #selector(previousPage); next.action = #selector(nextPage)
        actionsButton.action = #selector(openActions); undoButton.action = #selector(undoAction)
        actionsButton.toolTip = "候補を除外・先頭に固定・操作方法"
        actionsButton.setAccessibilityIdentifier("OreoreIME.candidate.actions")
        previous.setAccessibilityIdentifier("OreoreIME.candidate.previous-page")
        next.setAccessibilityIdentifier("OreoreIME.candidate.next-page")
        undoButton.setAccessibilityIdentifier("OreoreIME.candidate.undo")
        undoButton.setAccessibilityLabel("直前のルール変更を元に戻す")
        undoButton.toolTip = "直前のルール変更を元に戻す（⌃Z）"
        for view in [phraseBar, highlight, scroll, horizontalScroll, status, previous, next, actionsButton, undoButton] { container.addSubview(view) }
    }
    /// The system replaces either material when Reduce Transparency is on.
    private static func makeBackground() -> NSView {
        #if compiler(>=6.2)
        if #available(macOS 26.0, *) {
            let glass = NSGlassEffectView()
            glass.style = .clear; glass.cornerRadius = 10
            return glass
        }
        #endif
        let effect = NSVisualEffectView()
        effect.material = .hudWindow; effect.blendingMode = .behindWindow; effect.state = .active
        effect.wantsLayer = true; effect.layer?.cornerRadius = 10; effect.layer?.masksToBounds = true
        return effect
    }
    func setUndoAvailable(_ available: Bool) { canUndo = available }
    /// A lock in the footer, next to the count, while nothing of this is kept.
    private var isPrivate = false
    func setPrivate(_ value: Bool) { isPrivate = value }
    private func markPrivate() {
        guard isPrivate, lastMessage == nil, let lock = NSImage(systemSymbolName: "lock.fill", accessibilityDescription: "プライベート入力中") else { return }
        let mark = NSTextAttachment(); mark.image = lock.withSymbolConfiguration(.init(pointSize: 9, weight: .regular))
        let text = NSMutableAttributedString(attachment: mark)
        text.append(NSAttributedString(string: paged ? " " + status.stringValue : " プライベート"))
        text.addAttributes([.font: NSFont.systemFont(ofSize: 11), .foregroundColor: NSColor.candidateDetail], range: NSRange(location: 0, length: text.length))
        status.attributedStringValue = text; status.toolTip = "プライベート入力中です。履歴を使わず、学習もしません。"
    }
    func show(candidates: [Candidate], selected: Int, reading: String, caret: NSRect?, message: String?) {
        let selection = candidates.isEmpty ? 0 : min(max(0, selected), candidates.count - 1)
        allCandidates = candidates; lastReading = reading; lastCaret = caret; lastMessage = message
        pageStart = selection / 8 * 8; browsingPage = false
        displayPage(selection: selection)
    }
    private func displayPage(selection: Int) {
        farewell.dismiss()
        let candidates = allCandidates, reading = lastReading, caret = lastCaret, message = lastMessage
        let visible = Array(candidates.dropFirst(pageStart).prefix(8))
        let nextPageData = CandidatePageSnapshot(rows: candidates.isEmpty ? [reading] : visible.map(\.key.surface), candidates: visible)
        guard !nextPageData.rows.isEmpty, !reading.isEmpty else { hide(); return }
        table.allowsEmptySelection = suggesting || !nextPageData.rows.indices.contains(selection - pageStart)
        generation = UUID()
        let look = appearance()
        tint.opacity = 1 - look.transparency; horizontal = look.horizontal; marksRegistered = look.marksRegistered
        page = nextPageData
        // Publish one coherent page, then synchronize the table before any
        // frame/column changes can ask AppKit to draw its previous row range.
        table.reloadData()
        selectedIndex = selection
        let font = NSFont.systemFont(ofSize: 14)
        let previousWidth = contentWidth
        contentWidth = min(360, max(message == nil ? 176 : 280, (rows.enumerated().map { ($1 as NSString).size(withAttributes: [.font: font]).width + noteWidth($0) }.max() ?? 70) + 86))
        paged = candidates.count > 8
        if horizontal {
            contentWidth = min(720, max(176, rows.enumerated().reduce(CGFloat(0)) { $0 + ($1.element as NSString).size(withAttributes: [.font: font]).width + noteWidth($1.offset) + 66 } + 10))
        }
        if headerHeight > 0 { contentWidth = max(contentWidth, min(horizontal ? 720 : 480, phraseBar.wantedWidth + 10)) }
        // Paging, excluding and undoing must not move the buttons under the
        // pointer, so one reading's list never gets narrower while it is open.
        naturalWidth = contentWidth
        if panel.isVisible, let owner = widthOwner, owner.reading == reading, owner.horizontal == horizontal {
            contentWidth = max(contentWidth, previousWidth)
        }
        widthOwner = (reading, horizontal)
        holdWidthWhileLoading(previousWidth)
        messageVisible = message != nil
        footerHeight = messageVisible ? 62 : 28
        guard positionAndLayout(caret, animated: true) else { hide(); return }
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
        status.setAccessibilityLabel(isPrivate && message == nil ? "プライベート入力中 " + status.stringValue : nil)
        markPrivate()
        updateHighlight()
        turnPage()
        let appearing = !panel.isVisible
        if appearing { panel.alphaValue = reduceMotion() ? 1 : 0 }
        panel.orderFrontRegardless()
        if appearing, panel.alphaValue < 1 {
            NSAnimationContext.runAnimationGroup { context in
                context.duration = Motion.appear; context.timingFunction = CAMediaTimingFunction(name: .easeOut)
                panel.animator().alphaValue = 1
            }
        }
        if preview { panel.makeKeyAndOrderFront(nil); NSApp.activate() }
    }
    /// Slides the list the way the reader is going, so the place is not lost.
    private func turnPage() {
        let list = allCandidates.map(\.id), previous = shownList
        shownList = (list, pageStart)
        guard panel.isVisible, !horizontal, previous.start != pageStart, previous.candidates == list, !reduceMotion() else {
            if previous.candidates != list { stopTurning() }
            return
        }
        scroll.wantsLayer = true; scroll.layer?.masksToBounds = true
        let turn = CATransition(); turn.type = .push
        turn.subtype = pageStart > previous.start ? .fromTop : .fromBottom  // The clip view is flipped.
        turn.duration = Motion.turn; turn.timingFunction = CAMediaTimingFunction(name: .easeOut)
        // The transition ignores its own layer's mask, so the scroll view clips it.
        scroll.contentView.wantsLayer = true; scroll.contentView.layer?.add(turn, forKey: kCATransition)
        highlight.arrive(from: pageStart > previous.start ? -scroll.frame.height : scroll.frame.height)
    }
    private func stopTurning() {
        scroll.contentView.layer?.removeAnimation(forKey: kCATransition); highlight.stopArriving()
    }
    /// Emoji differ in small details, so the selected one is drawn larger.
    private func popSelectedEmoji(_ row: Int) {
        let selected = visibleCandidates.indices.contains(row) && !horizontal && rows[row].isEmoji ? visibleCandidates[row].id : nil
        guard selected != poppedEmoji else { return }
        table.enumerateAvailableRowViews { view, _ in (view.view(atColumn: 0) as? CandidateCell)?.stopPop() }
        poppedEmoji = selected
        guard selected != nil, panel.isVisible, !reduceMotion() else { return }
        (table.view(atColumn: 0, row: row, makeIfNecessary: true) as? CandidateCell)?.pop()
    }
    /// A clipped list scrolls under a fixed highlight, so its rows draw their own.
    private var usesHighlight: Bool { !horizontal && !scroll.hasVerticalScroller }
    private func updateHighlight() {
        let row = table.selectedRow
        popSelectedEmoji(row)
        guard usesHighlight, rows.indices.contains(row), let container = highlight.superview else {
            highlight.move(to: nil, animated: false); highlightedPage = []; return
        }
        let shown = visibleCandidates.map(\.id)
        highlight.move(to: container.convert(table.rect(ofRow: row), from: table).insetBy(dx: 3, dy: 1),
                       animated: panel.isVisible && shown == highlightedPage && !reduceMotion())
        highlightedPage = shown
    }
    // Reserve the largest ordinary page before choosing a side. The side is
    // retained across loading, result, page and footer changes; resize/move is
    // applied as one frame per step so the edge beside the caret stays put.
    private func positionAndLayout(_ caret: NSRect?, animated: Bool = false) -> Bool {
        let screens = NSScreen.screens.map { ($0.frame, $0.visibleFrame) }
        let fullListHeight = CGFloat(shownRows) * rowHeight
        let wanted = panel.frameRect(forContentRect: NSRect(x: 0, y: 0, width: contentWidth, height: headerHeight + fullListHeight + footerHeight + 10)).size
        let chrome = wanted.height - fullListHeight - footerHeight - 10
        let proposed = Self.stablePlacement(size: wanted, caret: caret, screens: screens,
            pointer: NSEvent.mouseLocation, previous: placement, reserveHeight: 334 + chrome, minimumSpace: 126 + chrome)
        let content = panel.contentRect(forFrameRect: proposed.frame)
        let footer = min(footerHeight, max(28, content.height - headerHeight - rowHeight - 10))
        let listHeight = min(fullListHeight, floor(max(0, content.height - headerHeight - footer - 10) / rowHeight) * rowHeight)
        guard listHeight >= rowHeight else { stopResizing(); panel.orderOut(nil); return false }
        let rounded = panel.frameRect(forContentRect: NSRect(x: 0, y: 0, width: content.width, height: headerHeight + listHeight + footer + 10)).size
        let resolved = Self.stablePlacement(size: rounded, caret: caret, screens: screens,
            pointer: NSEvent.mouseLocation, previous: proposed, reserveHeight: 334 + chrome, minimumSpace: 126 + chrome)
        placement = resolved
        let clipped = !horizontal && listHeight < CGFloat(rows.count) * rowHeight
        if scroll.hasVerticalScroller != clipped { scroll.hasVerticalScroller = clipped }
        contentLayout = ContentLayout(width: panel.contentRect(forFrameRect: resolved.frame).width, listHeight: listHeight, footer: footer, header: headerHeight)
        applyFrame(resolved, animated: animated)
        return true
    }
    /// Views for the settled size; the current size may still be on its way there.
    private struct ContentLayout { var width: CGFloat = 160; var listHeight: CGFloat = 26; var footer: CGFloat = 28; var header: CGFloat = 0 }
    private struct Resize { let from: NSSize; var target: Placement; let start: TimeInterval }
    private func applyFrame(_ target: Placement, animated: Bool) {
        if resize?.target.frame.size == target.frame.size {
            resize?.target = target; stepResize(); return
        }
        stopResizing()
        guard animated, panel.isVisible, !reduceMotion(), panel.frame.size != target.frame.size else {
            if panel.frame != target.frame { panel.setFrame(target.frame, display: false, animate: false) }
            layoutContent(); return
        }
        let start = ProcessInfo.processInfo.systemUptime
        resize = Resize(from: panel.frame.size, target: target, start: start)
        stepResize()
        let link = panel.contentView?.displayLink(target: self, selector: #selector(stepResize))
        link?.add(to: .main, forMode: .common); resizeLink = link
        // A display that stops refreshing must not leave a half-sized panel.
        resizeDeadline = Task { @MainActor [weak self] in
            do { try await Task.sleep(for: .seconds(Motion.resize + 0.05)) } catch { return }
            self?.stepResize()
        }
    }
    private func stopResizing() {
        resize = nil; resizeLink?.invalidate(); resizeLink = nil; resizeDeadline?.cancel(); resizeDeadline = nil
    }
    /// The edge next to the caret never moves; only the far edge travels.
    @objc private func stepResize() {
        guard let resize else { return }
        let target = resize.target.frame
        let progress = min(1, max(0, (ProcessInfo.processInfo.systemUptime - resize.start) / Motion.resize))
        let eased = 1 - pow(1 - progress, 3)
        let width = (resize.from.width + (target.width - resize.from.width) * eased).rounded()
        let height = (resize.from.height + (target.height - resize.from.height) * eased).rounded()
        let finished = progress >= 1
        if finished { stopResizing() }
        let frame = finished ? target : NSRect(x: target.minX, y: resize.target.side == .below ? target.maxY - height : target.minY, width: width, height: height)
        if panel.frame != frame { panel.setFrame(frame, display: false, animate: false) }
        layoutContent(); updateHighlight()
    }
    private func layoutContent() {
        guard let bounds = panel.contentView?.bounds else { return }
        let width = bounds.width, footer = contentLayout.footer
        let listHeight = min(contentLayout.listHeight, max(0, bounds.height - contentLayout.header - footer - 10))
        phraseBar.frame = NSRect(x: 5, y: bounds.height - 5 - contentLayout.header, width: max(1, width - 10), height: contentLayout.header)
        let scrollFrame = NSRect(x: 5, y: bounds.height - 5 - contentLayout.header - listHeight, width: max(1, width - 10), height: listHeight)
        if scroll.frame != scrollFrame { scroll.frame = scrollFrame }
        scroll.isHidden = horizontal; horizontalScroll.isHidden = !horizontal
        horizontalScroll.frame = scrollFrame
        let tableWidth = max(1, scroll.contentSize.width + contentLayout.width - width)
        let tableFrame = NSRect(x: 0, y: 0, width: tableWidth, height: CGFloat(rows.count) * rowHeight)
        if table.frame != tableFrame { table.frame = tableFrame }
        if table.tableColumns[0].width != tableWidth { table.tableColumns[0].width = tableWidth }
        previous.frame = NSRect(x: width - 52, y: 2, width: 26, height: 26)
        next.frame = NSRect(x: width - 26, y: 2, width: 26, height: 26)
        actionsButton.frame = NSRect(x: width - (paged ? 80 : 28), y: 2, width: 26, height: 26)
        undoButton.frame = NSRect(x: actionsButton.frame.minX - 26, y: 2, width: 26, height: 26)
        status.isHidden = (!messageVisible && !paged && !isPrivate) || (messageVisible && footer < 48)
        status.frame = messageVisible
            ? NSRect(x: 11, y: 28, width: max(1, width - 22), height: max(0, footer - 30))
            : NSRect(x: 11, y: 8, width: max(1, width - (paged ? 94 : 42) - (canUndo ? 26 : 0)), height: 15)
    }
    /// Each key empties the list until its candidates arrive. Keep the width over
    /// that gap, and let go only if nothing comes.
    private func holdWidthWhileLoading(_ previousWidth: CGFloat) {
        holdRelease?.cancel(); holdRelease = nil
        let waiting = allCandidates.isEmpty && lastMessage == nil && panel.isVisible && !horizontal
        guard waiting, previousWidth > naturalWidth else { return }
        contentWidth = max(contentWidth, previousWidth); widthOwner = nil
        holdRelease = Task { @MainActor [weak self] in
            do { try await Task.sleep(for: .milliseconds(500)) } catch { return }
            guard let self, self.panel.isVisible, self.allCandidates.isEmpty else { return }
            self.contentWidth = self.naturalWidth
            _ = self.positionAndLayout(self.lastCaret, animated: true)
        }
    }
    func updateCaret(_ caret: NSRect?) {
        guard !rows.isEmpty else { return }
        guard let caret else { panel.orderOut(nil); return }
        lastCaret = caret
        let previousHeight = contentLayout.listHeight
        guard positionAndLayout(caret) else { return }
        if contentLayout.listHeight != previousHeight {
            if table.selectedRow >= 0 { table.scrollRowToVisible(table.selectedRow) }
            table.enumerateAvailableRowViews { row, _ in row.needsDisplay = true }
            updateHighlight()
        }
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
    /// Closes at once like `hide`, leaving a short glow on the confirmed word.
    func finish() {
        if panel.isVisible, !preview, !suggesting, !reduceMotion(), rows.indices.contains(selectedIndex - pageStart), !allCandidates.isEmpty {
            farewell.play(over: panel, views: [phraseBar, horizontal ? horizontalScroll : scroll, status, previous, next, actionsButton, undoButton],
                          selection: confirmedRect(), tintOpacity: tint.opacity, towardTop: placement?.side != .above)
        }
        hide()
    }
    private func confirmedRect() -> NSRect? {
        guard let container = highlight.superview else { return nil }
        if horizontal {
            guard let group = horizontalStack.arrangedSubviews.first(where: { $0.identifier?.rawValue == "candidateGroup.\(selectedIndex - pageStart)" }) as? NSStackView,
                  let button = group.arrangedSubviews.first else { return nil }
            let shown = container.convert(button.bounds, from: button).intersection(horizontalScroll.frame)
            return shown.isEmpty ? nil : shown
        }
        let shown = container.convert(table.rect(ofRow: selectedIndex - pageStart), from: table).intersection(scroll.frame)
        return shown.height < rowHeight / 2 ? nil : shown.insetBy(dx: 3, dy: 1)
    }
    func hide() {
        stopResizing(); holdRelease?.cancel(); holdRelease = nil; widthOwner = nil
        placement = nil; generation = UUID(); page = .empty
        table.reloadData(); table.deselectAll(nil)
        highlight.move(to: nil, animated: false); highlightedPage = []; poppedEmoji = nil
        shownList = ([], 0); stopTurning()
        panel.orderOut(nil)
        allCandidates = []; lastReading = ""; browsingPage = false
    }
    func selectionMatches(_ index: Int) -> Bool {
        panel.isVisible && selectedIndex == index && (browsingPage || table.selectedRow == index - pageStart)
    }
    func scrollPage(_ delta: Int) {
        guard panel.isVisible, !allCandidates.isEmpty else { return }
        let next = min(max(0, pageStart / 8 + delta), (allCandidates.count - 1) / 8) * 8
        guard next != pageStart else { return }
        pageStart = next; browsingPage = true; redisplay()
    }
    func redisplay() { if panel.isVisible { displayPage(selection: selectedIndex) } }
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
            button.setAccessibilityLabel(spoken(surface, row))
            button.toolTip = "\(surface)（クリックで選択、Returnで確定）"
            configureChoice(button, row: row)
            let selected = !suggesting && pageStart + row == selectedIndex
            let title = NSMutableAttributedString(string: button.title, attributes: [.font: font,
                .foregroundColor: selected ? NSColor.selectedMenuItemTextColor : NSColor.labelColor])
            let size = min(334, title.size().width + noteWidth(row) + 24)
            title.append(CandidateNote.attributed(candidate(at: row), marks: marksRegistered, color: selected ? NSColor.selectedMenuItemTextColor : .candidateDetail))
            button.attributedTitle = title
            if selected {
                button.wantsLayer = true; button.layer?.cornerRadius = 5
                button.layer?.backgroundColor = NSColor.selectedContentBackgroundColor.cgColor
                button.contentTintColor = .selectedMenuItemTextColor
            }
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
        updateHighlight()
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
    func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? {
        let view = CandidateRow()
        view.drawsSelection = { [weak self] in self?.usesHighlight != true }
        return view
    }
    /// Sent only while the mouse changes the selection directly.
    func tableViewSelectionIsChanging(_ notification: Notification) { updateHighlight() }
    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        guard rows.indices.contains(row) else { return nil }
        let surface = rows[row], token = generation
        let cell = tableView.makeView(withIdentifier: NSUserInterfaceItemIdentifier("candidateCell"), owner: self) as? CandidateCell ?? CandidateCell()
        guard generation == token else { return nil }
        cell.identifier = NSUserInterfaceItemIdentifier("candidateCell")
        cell.configure(surface: surface, candidate: candidate(at: row), marks: marksRegistered, number: row + 1, selected: row == table.selectedRow, suggesting: suggesting)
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
                cell.configure(surface: snapshot.rows[row], candidate: candidate(at: row), marks: marksRegistered, number: row + 1, selected: row == table.selectedRow, suggesting: suggesting)
                configureChoice(cell.button, row: row)
                configureBlock(cell.blockButton, row: row)
            }
        }
    }
    private func configureBlock(_ button: CandidateBlockButton, row: Int) {
        guard rows.indices.contains(row) else { button.blockTarget = nil; button.isEnabled = false; return }
        let candidate = visibleCandidates.indices.contains(row) ? visibleCandidates[row] : nil
        let target = candidate.flatMap { $0.snippet == nil ? $0 : nil }.map { CandidateBlockTarget(candidate: $0.id, index: pageStart + row, generation: generation) }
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
        if visibleCandidates.indices.contains(row), visibleCandidates[row].snippet == nil {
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
        let help = NSMenuItem(title: "入力の設定…", action: #selector(helpAction), keyEquivalent: "")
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
