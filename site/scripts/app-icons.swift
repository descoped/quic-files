// Makes the site's icons from the app's own icon (the 1024 px picture of the Mac app's AppIcon), the way dedupd's site
// does:
//
// - app/favicon.ico: 16, 32 and 48 px, for browsers that ask for /favicon.ico
// - app/icon.png: 512 px, the tab icon
// - app/apple-icon.png: 180 px with the corners filled, for the home screen of an iPhone or iPad (iOS rounds the
//   corners itself and shows black where they are clear)
// - public/icon-192.png: with app/icon.png the icons of app/manifest.ts, for the home screen of an Android phone
// - public/logo.png: 96 px, the icon in the site's header (32 px on a screen of three pixels to the point)
// - app/opengraph-image.png: 1200 × 630, the picture a chat or a social network shows with a link to the site
//
//   swift scripts/app-icons.swift ../macos-app/QuicFiles/Assets.xcassets/AppIcon.appiconset/icon_512x512@2x.png .
//
// Run it again when the app icon changes. Nothing in the pictures but the icon and the site's own words.
import AppKit
import UniformTypeIdentifiers

let args = CommandLine.arguments
let site = URL(fileURLWithPath: args[2], isDirectory: true)
let app = site.appendingPathComponent("app")
let pub = site.appendingPathComponent("public")
try FileManager.default.createDirectory(at: pub, withIntermediateDirectories: true)

guard let source = NSImage(contentsOfFile: args[1])?.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
    fatalError("cannot read \(args[1])")
}
let (w, h) = (source.width, source.height)
let space = CGColorSpace(name: CGColorSpace.sRGB)!

// Read the pixels to find the rounded square: everything not transparent. macOS icons have a clear margin round it.
var px = [UInt8](repeating: 0, count: w * h * 4)
let read = CGContext(data: &px, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: space,
                     bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
read.draw(source, in: CGRect(x: 0, y: 0, width: w, height: h))
var (minX, minY, maxX, maxY) = (w, h, 0, 0)
for y in 0..<h { for x in 0..<w where px[(y * w + x) * 4 + 3] > 200 {
    minX = min(minX, x); maxX = max(maxX, x); minY = min(minY, y); maxY = max(maxY, y)
} }
let side = max(maxX - minX, maxY - minY) + 1
// The buffer's rows run top down, as cropping(to:) counts them
let crop = source.cropping(to: CGRect(x: minX, y: minY, width: side, height: side))!

// The colour inside a corner, clear of the rim, fills the corners where they must not be clear. The icon's blue
// darkens downwards, so the top and the bottom corner each give their own half.
func colour(_ x: Int, _ y: Int) -> CGColor {
    let i = (y * w + x) * 4
    return CGColor(srgbRed: CGFloat(px[i]) / 255, green: CGFloat(px[i + 1]) / 255, blue: CGFloat(px[i + 2]) / 255,
                   alpha: 1)
}
let top = colour(minX + side * 12 / 100, minY + side * 12 / 100)
let bottom = colour(minX + side * 12 / 100, maxY - side * 12 / 100)
print("square \(side) px at \(minX),\(minY)")

func encode(_ image: CGImage) -> Data {
    let data = NSMutableData()
    let dest = CGImageDestinationCreateWithData(data, UTType.png.identifier as CFString, 1, nil)!
    CGImageDestinationAddImage(dest, image, nil)
    CGImageDestinationFinalize(dest)
    return data as Data
}

func png(_ size: Int, filled: Bool) -> Data {
    let ctx = CGContext(data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0, space: space,
                        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    ctx.interpolationQuality = .high
    let all = CGRect(x: 0, y: 0, width: size, height: size)
    if filled {
        // Core Graphics counts y upwards: the bottom colour first, at y 0
        let gradient = CGGradient(colorsSpace: space, colors: [bottom, top] as CFArray, locations: [0, 1])!
        ctx.drawLinearGradient(gradient, start: .zero, end: CGPoint(x: 0, y: size), options: [])
    }
    ctx.draw(crop, in: all)
    return encode(ctx.makeImage()!)
}

try png(512, filled: false).write(to: app.appendingPathComponent("icon.png"))
try png(180, filled: true).write(to: app.appendingPathComponent("apple-icon.png"))
try png(192, filled: false).write(to: pub.appendingPathComponent("icon-192.png"))
try png(96, filled: false).write(to: pub.appendingPathComponent("logo.png"))

// favicon.ico: 16, 32 and 48 px, each entry a PNG (allowed since Windows Vista)
let sizes = [16, 32, 48]
let images = sizes.map { png($0, filled: false) }
var ico = Data([0, 0, 1, 0, UInt8(sizes.count), 0])
var offset = 6 + 16 * sizes.count
func le16(_ v: Int) -> [UInt8] { [UInt8(v & 0xff), UInt8(v >> 8 & 0xff)] }
func le32(_ v: Int) -> [UInt8] { le16(v & 0xffff) + le16(v >> 16) }
for (size, data) in zip(sizes, images) {
    ico += Data([UInt8(size), UInt8(size), 0, 0] + le16(1) + le16(32) + le32(data.count) + le32(offset))
    offset += data.count
}
for data in images { ico += data }
try ico.write(to: app.appendingPathComponent("favicon.ico"))

// The link picture: the icon, the name and the headline on the site's light background, in its text colours
// (app/globals.css: --color-bg, --color-text, --color-text-muted)
let (ow, oh) = (1200, 630)
let og = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: ow, pixelsHigh: oh, bitsPerSample: 8, samplesPerPixel: 4,
                          hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: og)
let cg = NSGraphicsContext.current!.cgContext
cg.interpolationQuality = .high
NSColor(srgbRed: 0xfa / 255, green: 0xfb / 255, blue: 0xf9 / 255, alpha: 1).setFill()
NSRect(x: 0, y: 0, width: ow, height: oh).fill()
let iconSide = 300
cg.draw(crop, in: CGRect(x: 96, y: (oh - iconSide) / 2, width: iconSide, height: iconSide))
let text = NSColor(srgbRed: 0x1b / 255, green: 0x22 / 255, blue: 0x28 / 255, alpha: 1)
let muted = NSColor(srgbRed: 0x4d / 255, green: 0x57 / 255, blue: 0x61 / 255, alpha: 1)
func draw(_ string: String, size: CGFloat, weight: NSFont.Weight, colour: NSColor, at y: CGFloat) {
    NSAttributedString(string: string, attributes: [
        .font: NSFont.systemFont(ofSize: size, weight: weight),
        .foregroundColor: colour,
        .kern: -size * 0.02,
    ]).draw(at: NSPoint(x: 96 + CGFloat(iconSide) + 72, y: y))
}
draw("QuicFiles", size: 92, weight: .bold, colour: text, at: 330)
draw("Share files.", size: 46, weight: .medium, colour: text, at: 262)
draw("No accounts. No tracking.", size: 46, weight: .medium, colour: text, at: 206)
draw("quicfiles.descoped.io", size: 30, weight: .regular, colour: muted, at: 150)
NSGraphicsContext.restoreGraphicsState()
try encode(og.cgImage!).write(to: app.appendingPathComponent("opengraph-image.png"))
