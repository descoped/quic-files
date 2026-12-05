// Draws the app icon into QuicFiles/Assets.xcassets/AppIcon.appiconset at every size macOS asks for.
// Run from macos-app: swift scripts/make-icon.swift
//
// The icon is the menu bar's paper plane, large and white, on a deep blue tile, with a small link badge:
// a file sent with a link.
import AppKit

let out = URL(fileURLWithPath: "QuicFiles/Assets.xcassets/AppIcon.appiconset")

func draw(size: CGFloat) -> Data {
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: Int(size), pixelsHigh: Int(size), bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0,
        bitsPerPixel: 0
    )!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let s = size / 1024

    // The tile: Apple's grid puts 824 of 1024 points in the shape, with room for its shadow.
    let tile = NSRect(x: 100 * s, y: 100 * s, width: 824 * s, height: 824 * s)
    let shape = NSBezierPath(roundedRect: tile, xRadius: 185 * s, yRadius: 185 * s)
    NSGraphicsContext.saveGraphicsState()
    let shadow = NSShadow()
    shadow.shadowColor = NSColor.black.withAlphaComponent(0.28)
    shadow.shadowBlurRadius = 24 * s
    shadow.shadowOffset = NSSize(width: 0, height: -10 * s)
    shadow.set()
    NSColor(srgbRed: 0.10, green: 0.25, blue: 0.75, alpha: 1).setFill()
    shape.fill()
    NSGraphicsContext.restoreGraphicsState()
    NSGradient(colors: [
        NSColor(srgbRed: 0.22, green: 0.52, blue: 1.00, alpha: 1),
        NSColor(srgbRed: 0.09, green: 0.22, blue: 0.70, alpha: 1),
    ])!.draw(in: shape, angle: -70)

    // The plane, white, slightly up and to the left of centre so the badge has its corner.
    let config = NSImage.SymbolConfiguration(pointSize: 430 * s, weight: .regular)
        .applying(.init(paletteColors: [.white]))
    if let plane = NSImage(systemSymbolName: "paperplane.fill", accessibilityDescription: nil)?
        .withSymbolConfiguration(config) {
        let ps = plane.size
        let rect = NSRect(x: 512 * s - ps.width / 2 - 30 * s, y: 512 * s - ps.height / 2 + 30 * s,
                          width: ps.width, height: ps.height)
        NSGraphicsContext.saveGraphicsState()
        let glow = NSShadow()
        glow.shadowColor = NSColor.black.withAlphaComponent(0.25)
        glow.shadowBlurRadius = 18 * s
        glow.shadowOffset = NSSize(width: 0, height: -8 * s)
        glow.set()
        plane.draw(in: rect)
        NSGraphicsContext.restoreGraphicsState()
    }

    // The link badge in the lower right corner; left out where it would be a smudge.
    if size >= 64 {
        let badge = NSRect(x: 600 * s, y: 160 * s, width: 250 * s, height: 250 * s)
        NSColor.white.setFill()
        NSBezierPath(ovalIn: badge).fill()
        let linkConfig = NSImage.SymbolConfiguration(pointSize: 130 * s, weight: .bold)
            .applying(.init(paletteColors: [NSColor(srgbRed: 0.12, green: 0.32, blue: 0.85, alpha: 1)]))
        if let link = NSImage(systemSymbolName: "link", accessibilityDescription: nil)?
            .withSymbolConfiguration(linkConfig) {
            let ls = link.size
            link.draw(in: NSRect(x: badge.midX - ls.width / 2, y: badge.midY - ls.height / 2,
                                 width: ls.width, height: ls.height))
        }
    }
    NSGraphicsContext.restoreGraphicsState()
    return rep.representation(using: .png, properties: [:])!
}

var images: [[String: String]] = []
for point in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let name = "icon_\(point)x\(point)\(scale == 2 ? "@2x" : "").png"
        try! draw(size: CGFloat(point * scale)).write(to: out.appending(path: name))
        images.append(["idiom": "mac", "size": "\(point)x\(point)", "scale": "\(scale)x", "filename": name])
    }
}
let contents: [String: Any] = ["images": images, "info": ["author": "xcode", "version": 1]]
try! JSONSerialization.data(withJSONObject: contents, options: [.prettyPrinted, .sortedKeys])
    .write(to: out.appending(path: "Contents.json"))
print("Wrote \(images.count) icon sizes to \(out.path)")
