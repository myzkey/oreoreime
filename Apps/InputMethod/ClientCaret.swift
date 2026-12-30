import Foundation

/// IMKTextInput's attributes index is relative to the inline session, unlike
/// markedRange/selectedRange, whose locations are relative to the document.
enum ClientCaret {
    /// How often a place that cannot be told is asked for again while the panel
    /// stays as it is. Each time may read what was typed out of the field.
    static let retries = 4
    static func allowsGeometry(role: String, subrole: String?, protected: Bool) -> Bool {
        ["AXTextArea", "AXTextField", "AXComboBox"].contains(role) && subrole != "AXSecureTextField" && !protected
    }
    static func compositionRange(selected: CFRange, length: Int, cursor: Int, firstGlyphLength: Int) -> CFRange? {
        guard length > 0, firstGlyphLength > 0, firstGlyphLength <= length, (0...length).contains(cursor),
            selected.location >= 0, selected.length >= 0, selected.length <= length
        else { return nil }
        // A shorter selection is the caret or the phrase being corrected; both
        // begin at the cursor. Some clients select the whole composition instead.
        let start = selected.length < length ? selected.location - cursor : selected.location
        guard start >= 0, start <= Int.max - firstGlyphLength else { return nil }
        return CFRange(location: start, length: firstGlyphLength)
    }
    static func read(attributes: (Int, inout CGRect) -> Void) -> CGRect? {
        var rect = CGRect.zero
        attributes(0, &rect)
        guard rect.origin.x.isFinite, rect.origin.y.isFinite,
            rect.width.isFinite, rect.height.isFinite,
            rect.size.width >= 0, rect.size.height > 0
        else { return nil }
        // A zero-width insertion caret is valid; do not use CGRect.isEmpty.
        return rect
    }
}
