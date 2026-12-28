import AppKit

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
var reps: [NSBitmapImageRep] = []
for scale in [1, 2] {
    let size = 16 * scale
    let rep = bitmap(width: size, height: size) {
        drawMark(in: NSRect(x: 0, y: 0, width: size, height: size), color: .black)
    }
    rep.size = NSSize(width: 16, height: 16)
    let destination = scale == 1 ? output : output.deletingLastPathComponent()
        .appendingPathComponent(output.deletingPathExtension().lastPathComponent + "@2x.png")
    try rep.representation(using: .png, properties: [:])!.write(to: destination)
    reps.append(rep)
}
let tiff = output.deletingLastPathComponent().appendingPathComponent("InputSourceTemplate.tiff")
let image = NSImage(size: NSSize(width: 16, height: 16))
reps.forEach { image.addRepresentation($0) }
try image.tiffRepresentation!.write(to: tiff)

if let index = CommandLine.arguments.firstIndex(of: "--preview"), CommandLine.arguments.indices.contains(index + 1) {
    let preview = bitmap(width: 560, height: 220) {
        NSColor(calibratedWhite: 0.96, alpha: 1).setFill(); NSRect(x: 0, y: 110, width: 560, height: 110).fill()
        NSColor(calibratedWhite: 0.12, alpha: 1).setFill(); NSRect(x: 0, y: 0, width: 560, height: 110).fill()
        for (y, color) in [(CGFloat(110), NSColor.black), (CGFloat(0), NSColor.white)] {
            drawMark(in: NSRect(x: 28, y: y + 48, width: 16, height: 16), color: color)
            ("OreoreIME" as NSString).draw(at: NSPoint(x: 58, y: y + 46), withAttributes: [.font: NSFont.systemFont(ofSize: 14, weight: .medium), .foregroundColor: color])
            drawMark(in: NSRect(x: 235, y: y + 38, width: 32, height: 32), color: color)
            drawMark(in: NSRect(x: 392, y: y + 13, width: 80, height: 80), color: color)
        }
    }
    try preview.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: CommandLine.arguments[index + 1]))
}
