import AppKit
import ApplicationServices
import Carbon
import Darwin

/// Geometry for the active composing field, only where the user has allowed it.
/// Strings are consulted only when reconciling the owned preedit with a
/// text-marker selection; never persisted. See docs/access.md.
@MainActor enum AccessibleCaret {
    // Spell out the public dictionary key so SDKs predating macOS 27.3 can
    // compile this file. Its use still requires the runtime availability check.
    private static let targetBundleIdentifierOption = "AXTrustedCheckOptionTargetBundleIdentifier"
    static var isGranted: Bool { AXIsProcessTrusted() }
    static var lastClientBundleIdentifier: String?
    static func isGranted(for bundleID: String) -> Bool {
        if #available(macOS 27.3, *) {
            return AXIsProcessTrustedWithOptions(
                [targetBundleIdentifierOption: [bundleID]] as CFDictionary)
        }
        return isGranted
    }
    static func requestPermission(for bundleID: String?) {
        guard let bundleID else { return }
        var options: [String: Any] = ["AXTrustedCheckOptionPrompt": true]
        if #available(macOS 27.3, *) { options[targetBundleIdentifierOption] = [bundleID] }
        _ = AXIsProcessTrustedWithOptions(options as CFDictionary)
    }
    static func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
        var raw: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, name as CFString, &raw) == .success else { return nil }
        return raw
    }
    static func parameter(_ element: AXUIElement, _ name: String, _ value: CFTypeRef) -> CFTypeRef? {
        var raw: CFTypeRef?
        guard AXUIElementCopyParameterizedAttributeValue(element, name as CFString, value, &raw) == .success else {
            return nil
        }
        return raw
    }
    static func rect(_ value: CFTypeRef?) -> CGRect? {
        guard let value, CFGetTypeID(value) == AXValueGetTypeID() else { return nil }
        var r = CGRect.zero
        guard AXValueGetValue(value as! AXValue, .cgRect, &r), r.origin.x.isFinite, r.origin.y.isFinite,
            r.size.width.isFinite, r.size.height.isFinite, r.size.width >= 0, r.size.height > 0
        else { return nil }
        return r
    }
    static func markerEndpoint(_ range: CFTypeRef, start: Bool) -> CFTypeRef? {
        typealias CopyEndpoint = @convention(c) (CFTypeRef) -> Unmanaged<CFTypeRef>?
        typealias MarkerRangeType = @convention(c) () -> CFTypeID
        guard let typeSymbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "AXTextMarkerRangeGetTypeID"),
            CFGetTypeID(range) == unsafeBitCast(typeSymbol, to: MarkerRangeType.self)()
        else { return nil }
        guard
            let symbol = dlsym(
                UnsafeMutableRawPointer(bitPattern: -2),
                start ? "AXTextMarkerRangeCopyStartMarker" : "AXTextMarkerRangeCopyEndMarker")
        else { return nil }
        return unsafeBitCast(symbol, to: CopyEndpoint.self)(range)?.takeRetainedValue()
    }
    static func selectedRange(_ field: AXUIElement) -> CFRange? {
        guard let raw = attribute(field, kAXSelectedTextRangeAttribute), CFGetTypeID(raw) == AXValueGetTypeID() else {
            return nil
        }
        var range = CFRange()
        guard AXValueGetValue(raw as! AXValue, .cfRange, &range), range.location >= 0, range.length >= 0 else {
            return nil
        }
        return range
    }
    static func focusedField(bundleIdentifier: String?) -> AXUIElement? {
        guard !IsSecureEventInputEnabled(), let bundleIdentifier, isGranted(for: bundleIdentifier),
            let app = NSWorkspace.shared.frontmostApplication, app.bundleIdentifier == bundleIdentifier
        else { return nil }
        let root = AXUIElementCreateApplication(app.processIdentifier)
        AXUIElementSetMessagingTimeout(root, 0.05)
        _ = attribute(root, kAXRoleAttribute)
        guard let raw = attribute(root, kAXFocusedUIElementAttribute), CFGetTypeID(raw) == AXUIElementGetTypeID() else { return nil }
        let field = raw as! AXUIElement
        AXUIElementSetMessagingTimeout(field, 0.05)
        guard
            ClientCaret.allowsGeometry(
                role: attribute(field, kAXRoleAttribute) as? String ?? "",
                subrole: attribute(field, kAXSubroleAttribute) as? String,
                protected: attribute(field, "AXProtectedContent") as? Bool ?? false)
        else { return nil }
        return field
    }
    static func span(_ field: AXUIElement, _ a: CFTypeRef, _ b: CFTypeRef) -> CFTypeRef? {
        parameter(field, "AXTextMarkerRangeForUnorderedTextMarkers", [a, b] as CFArray)
    }
    static func advance(_ marker: CFTypeRef, units: Int, field: AXUIElement) -> CFTypeRef? {
        guard (-512...512).contains(units) else { return nil }
        var current = marker
        var remaining = abs(units)
        let deadline = Date().addingTimeInterval(0.02)
        while remaining > 0 {
            guard Date() < deadline else { return nil }
            guard
                let next = parameter(
                    field, units < 0 ? "AXPreviousTextMarkerForTextMarker" : "AXNextTextMarkerForTextMarker", current),
                let pair = span(field, current, next),
                let count = parameter(field, "AXLengthForTextMarkerRange", pair) as? NSNumber
            else { return nil }
            let length = count.intValue
            guard length > 0, length <= remaining else { return nil }
            remaining -= length
            current = next
        }
        return current
    }
    static func frame(_ field: AXUIElement) -> CGRect? {
        guard let p = attribute(field, kAXPositionAttribute), let s = attribute(field, kAXSizeAttribute) else {
            return nil
        }
        var point = CGPoint.zero
        var size = CGSize.zero
        guard CFGetTypeID(p) == AXValueGetTypeID(), CFGetTypeID(s) == AXValueGetTypeID(),
            AXValueGetValue(p as! AXValue, .cgPoint, &point), AXValueGetValue(s as! AXValue, .cgSize, &size),
            point.x.isFinite, point.y.isFinite, size.width.isFinite, size.height.isFinite, size.width > 0,
            size.height > 0
        else { return nil }
        return CGRect(origin: point, size: size)
    }
    @MainActor final class Anchor {
        let field: AXUIElement
        let bundleID: String
        let markerRange: CFTypeRef?
        let characterRange: CFRange?
        init(field: AXUIElement, bundleID: String, markerRange: CFTypeRef? = nil, characterRange: CFRange? = nil) {
            self.field = field
            self.bundleID = bundleID
            self.markerRange = markerRange
            self.characterRange = characterRange
        }
        func currentRect() -> CGRect? {
            guard let focused = AccessibleCaret.focusedField(bundleIdentifier: bundleID), CFEqual(field, focused) else {
                return nil
            }
            let raw: CFTypeRef?
            if let markerRange {
                raw = parameter(field, "AXBoundsForTextMarkerRange", markerRange)
            } else if var characterRange, let value = AXValueCreate(.cfRange, &characterRange) {
                raw = parameter(field, kAXBoundsForRangeParameterizedAttribute, value)
            } else {
                return nil
            }
            guard let r = rect(raw), let bounds = frame(field), r.height <= max(80, bounds.height + 2),
                r.width <= bounds.width + 2,
                r.intersection(bounds).height >= min(r.height, 2), let primary = NSScreen.screens.first
            else { return nil }
            let screenRect = CGRect(x: r.minX, y: primary.frame.maxY - r.maxY, width: r.width, height: r.height)
            guard NSScreen.screens.contains(where: { $0.frame.contains(screenRect.origin) }) else { return nil }
            return screenRect
        }
    }
    static func capture(bundleIdentifier: String?, reading: String, cursorUTF16: Int) -> Anchor? {
        let count = reading.utf16.count
        guard !reading.isEmpty, count <= 512, (0...count).contains(cursorUTF16), let bundleIdentifier,
            let field = focusedField(bundleIdentifier: bundleIdentifier)
        else { return nil }
        let firstLength = String(reading.first!).utf16.count
        if let selection = attribute(field, "AXSelectedTextMarkerRange"),
            let selectedStart = markerEndpoint(selection, start: true),
            let selectedEnd = markerEndpoint(selection, start: false)
        {
            // The selection is the caret, the phrase being corrected, or all of it.
            let atCursor = advance(selectedStart, units: -cursorUTF16, field: field)
            for start in CFEqual(selectedStart, selectedEnd) ? [atCursor] : [selectedStart, atCursor] {
                if let start, let end = advance(start, units: count, field: field), let own = span(field, start, end),
                    parameter(field, "AXStringForTextMarkerRange", own) as? String == reading,
                    let next = advance(start, units: firstLength, field: field), let glyph = span(field, start, next)
                {
                    return Anchor(field: field, bundleID: bundleIdentifier, markerRange: glyph)
                }
            }
            // Chromium can expose visual-order AX text with logical-order
            // selection indices in bidi fields. Reconcile only this line,
            // with a hard UTF-16 cap and an unambiguous owned-preedit match.
            if !IsSecureEventInputEnabled(), let line = parameter(field, "AXLineTextMarkerRangeForTextMarker", selectedStart),
                let length = parameter(field, "AXLengthForTextMarkerRange", line) as? NSNumber, length.intValue >= 0,
                length.intValue <= 512,
                let text = parameter(field, "AXStringForTextMarkerRange", line) as? String, text.utf16.count <= 512,
                let lineStart = markerEndpoint(line, start: true)
            {
                let value = text as NSString
                let match = value.range(of: reading)
                if match.location != NSNotFound {
                    let remaining = NSRange(
                        location: match.location + match.length, length: value.length - match.location - match.length)
                    if value.range(of: reading, range: remaining).location == NSNotFound,
                        let start = advance(lineStart, units: match.location, field: field),
                        let end = advance(start, units: firstLength, field: field), let glyph = span(field, start, end)
                    {
                        return Anchor(field: field, bundleID: bundleIdentifier, markerRange: glyph)
                    }
                }
            }
            return nil
        }
        if let selected = selectedRange(field),
            let range = ClientCaret.compositionRange(
                selected: selected, length: count, cursor: cursorUTF16, firstGlyphLength: firstLength)
        {
            let anchor = Anchor(field: field, bundleID: bundleIdentifier, characterRange: range)
            return anchor.currentRect() == nil ? nil : anchor
        }
        return nil
    }
}
