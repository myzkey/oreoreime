import AppKit
import CoreText

// Original OreoreIME mark: an open O paired with an insertion caret.
// Work in a 16-point grid, without a font dependency or opaque background.
func drawMark(in bounds: NSRect, color: NSColor) {
    NSGraphicsContext.saveGraphicsState()
    let transform = AffineTransform(translationByX: bounds.minX, byY: bounds.minY)
    (transform as NSAffineTransform).concat()
    let scale = AffineTransform(scaleByX: bounds.width / 16, byY: bounds.height / 16)
    (scale as NSAffineTransform).concat()
    color.setStroke()
    let ring = NSBezierPath()
    ring.lineWidth = 1.7; ring.lineCapStyle = .round; ring.lineJoinStyle = .round
    ring.move(to: NSPoint(x: 10, y: 3))
    ring.curve(to: NSPoint(x: 6.5, y: 2.5), controlPoint1: NSPoint(x: 9, y: 2.5), controlPoint2: NSPoint(x: 8, y: 2.5))
    ring.curve(to: NSPoint(x: 2.5, y: 7), controlPoint1: NSPoint(x: 3.8, y: 2.5), controlPoint2: NSPoint(x: 2.5, y: 4.3))
    ring.line(to: NSPoint(x: 2.5, y: 9))
    ring.curve(to: NSPoint(x: 7, y: 13.5), controlPoint1: NSPoint(x: 2.5, y: 11.7), controlPoint2: NSPoint(x: 4.1, y: 13.5))
    ring.curve(to: NSPoint(x: 11, y: 9.5), controlPoint1: NSPoint(x: 9.5, y: 13.5), controlPoint2: NSPoint(x: 11, y: 12.1))
    ring.line(to: NSPoint(x: 11, y: 8.5)); ring.stroke()
    let caret = NSBezierPath()
    caret.lineWidth = 1.5; caret.lineCapStyle = .round
    caret.move(to: NSPoint(x: 13, y: 2.5)); caret.line(to: NSPoint(x: 13, y: 7.5))
    caret.move(to: NSPoint(x: 11.5, y: 2.5)); caret.line(to: NSPoint(x: 14.5, y: 2.5))
    caret.move(to: NSPoint(x: 11.5, y: 7.5)); caret.line(to: NSPoint(x: 14.5, y: 7.5)); caret.stroke()
    NSGraphicsContext.restoreGraphicsState()
}

// Template images use the same 16-point canvas and centered ink bounds.
// The system supplies the menu bar's foreground color in light/dark modes.
func drawGlyph(_ glyph: String, in bounds: NSRect, color: NSColor) {
    guard let context = NSGraphicsContext.current?.cgContext else { return }
    context.saveGState()
    context.translateBy(x: bounds.minX, y: bounds.minY)
    context.scaleBy(x: bounds.width / 16, y: bounds.height / 16)
    let text = NSAttributedString(string: glyph, attributes: [
        .font: NSFont.systemFont(ofSize: 14, weight: .medium), .foregroundColor: color
    ])
    let line = CTLineCreateWithAttributedString(text)
    let ink = CTLineGetBoundsWithOptions(line, .useGlyphPathBounds)
    context.textMatrix = .identity
    context.textPosition = CGPoint(x: (16 - ink.width) / 2 - ink.minX,
                                   y: (16 - ink.height) / 2 - ink.minY)
    CTLineDraw(line, context)
    context.restoreGState()
}

func bitmap(width: Int, height: Int, draw: () -> Void) -> NSBitmapImageRep {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    NSColor.clear.setFill(); NSRect(x: 0, y: 0, width: width, height: height).fill(using: .copy)
    draw()
    NSGraphicsContext.restoreGraphicsState()
    return rep
}

guard CommandLine.arguments.count >= 2 else {
    fputs("Usage: swift Scripts/make-icon.swift OUTPUT.png [--preview PREVIEW.png]\n", stderr)
    exit(2)
}
let output = URL(fileURLWithPath: CommandLine.arguments[1])
let modes = [("あ", "Hiragana"), ("A", "Roman")]
for (glyph, name) in [("", "Brand")] + modes {
    var reps: [NSBitmapImageRep] = []
    for scale in [1, 2] {
        let size = 16 * scale
        let rep = bitmap(width: size, height: size) {
            let bounds = NSRect(x: 0, y: 0, width: size, height: size)
            if name == "Brand" { drawMark(in: bounds, color: .black) }
            else { drawGlyph(glyph, in: bounds, color: .black) }
        }
        rep.size = NSSize(width: 16, height: 16)
        let basename = name == "Brand" ? output.deletingPathExtension().lastPathComponent : "OreoreIME-" + name
        let png = output.deletingLastPathComponent().appendingPathComponent(basename + (scale == 2 ? "@2x" : "") + ".png")
        try rep.representation(using: .png, properties: [:])!.write(to: png)
        reps.append(rep)
    }
    let image = NSImage(size: NSSize(width: 16, height: 16))
    reps.forEach { image.addRepresentation($0) }
    let filename = name == "Brand" ? "InputSourceTemplate.tiff" : "OreoreIME-\(name).tiff"
    try image.tiffRepresentation!.write(to: output.deletingLastPathComponent().appendingPathComponent(filename))
}

if let index = CommandLine.arguments.firstIndex(of: "--preview"), CommandLine.arguments.indices.contains(index + 1) {
    let preview = bitmap(width: 620, height: 180) {
        NSColor(calibratedWhite: 0.96, alpha: 1).setFill(); NSRect(x: 0, y: 90, width: 620, height: 90).fill()
        NSColor(calibratedWhite: 0.12, alpha: 1).setFill(); NSRect(x: 0, y: 0, width: 620, height: 90).fill()
        for (y, color) in [(CGFloat(90), NSColor.black), (CGFloat(0), NSColor.white)] {
            for (i, mode) in ([("", "Brand")] + modes).enumerated() {
                let draw: (String, NSRect, NSColor) -> Void = { glyph, bounds, color in
                    if mode.1 == "Brand" { drawMark(in: bounds, color: color) }
                    else { drawGlyph(glyph, in: bounds, color: color) }
                }
                draw(mode.0, NSRect(x: 25 + i * 200, y: Int(y) + 35, width: 16, height: 16), color)
                draw(mode.0, NSRect(x: 70 + i * 200, y: Int(y) + 25, width: 32, height: 32), color)
                draw(mode.0, NSRect(x: 120 + i * 200, y: Int(y) + 10, width: 64, height: 64), color)
            }
        }
    }
    try preview.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: CommandLine.arguments[index + 1]))
}
