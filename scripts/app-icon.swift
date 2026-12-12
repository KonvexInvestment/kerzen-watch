// Im Projektordner mit „swift scripts/app-icon.swift“ die App-Icons
// aktualisieren. Der normale Build verwendet die fertigen Dateien.
import CoreGraphics
import Foundation
import ImageIO

let space = CGColorSpace(name: CGColorSpace.sRGB)!

func color(_ hex: Int, _ alpha: CGFloat = 1) -> CGColor {
    let rgb = [16, 8, 0].map { CGFloat((hex >> $0) & 255) / 255 }
    return CGColor(colorSpace: space, components: rgb + [alpha])!
}

func icon(_ size: Int) -> Data {
    let scale = CGFloat(size) / 1024
    let ctx = CGContext(data: nil, width: size, height: size, bitsPerComponent: 8,
        bytesPerRow: 0, space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    ctx.translateBy(x: 0, y: CGFloat(size))
    ctx.scaleBy(x: scale, y: -scale)

    func gradient(_ colors: [CGColor]) -> CGGradient {
        CGGradient(colorsSpace: space, colors: colors as CFArray, locations: nil)!
    }

    func fill(_ shape: CGPath, _ colors: [CGColor], _ from: CGPoint, _ to: CGPoint) {
        ctx.saveGState()
        ctx.addPath(shape)
        ctx.clip()
        ctx.drawLinearGradient(gradient(colors), start: from, end: to,
            options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
        ctx.restoreGState()
    }

    func shadow(_ shape: CGPath, dy: CGFloat, blur: CGFloat, ink: CGColor) {
        ctx.saveGState()
        ctx.setShadow(offset: CGSize(width: 0, height: -dy * scale), blur: blur * scale, color: ink)
        ctx.setFillColor(ink)
        ctx.addPath(shape)
        ctx.fillPath()
        ctx.restoreGState()
    }

    // Zwei Kurven pro Ecke folgen der macOS-Form. Bei einer abweichenden
    // Kontur setzt der Finder das Motiv verkleinert in eine zweite Kachel.
    let plate = CGMutablePath()
    plate.move(to: CGPoint(x: 100, y: 400))
    for i in 0..<4 {
        let t = CGAffineTransform(translationX: 512, y: 512).rotated(by: CGFloat(i) * .pi / 2)
        plate.addCurve(to: CGPoint(x: -349.5, y: -349.5).applying(t),
            control1: CGPoint(x: -412, y: -224).applying(t),
            control2: CGPoint(x: -410, y: -289).applying(t))
        plate.addCurve(to: CGPoint(x: -112, y: -412).applying(t),
            control1: CGPoint(x: -289, y: -410).applying(t),
            control2: CGPoint(x: -224, y: -412).applying(t))
        plate.addLine(to: CGPoint(x: 112, y: -412).applying(t))
    }
    plate.closeSubpath()
    shadow(plate, dy: 14, blur: 20, ink: color(0x020819, 0.30))
    fill(plate, [color(0x263e72), color(0x101f41), color(0x060c1b)],
        CGPoint(x: 380, y: 98), CGPoint(x: 580, y: 904))
    ctx.saveGState()
    ctx.addPath(plate)
    ctx.clip()
    let light = CGPoint(x: 770, y: 880)
    ctx.drawRadialGradient(gradient([color(0x2d61de, 0.49), color(0x1a45dc, 0)]),
        startCenter: light, startRadius: 0, endCenter: light, endRadius: 565, options: [])
    ctx.addPath(plate)
    ctx.setLineWidth(10)
    ctx.replacePathWithStrokedPath()
    ctx.clip()
    ctx.drawLinearGradient(gradient([color(0xc3deff, 0.58), color(0x5d89ca, 0.14), color(0x010516, 0.8)]),
        start: .zero, end: CGPoint(x: 240, y: 930), options: [])
    ctx.restoreGState()

    // Dieselbe Staffelung wie im Kopf des Charts. Bei 16 px bleiben
    // die 1 px breiten Dochte genau auf dem Pixelraster.
    func candle(x centerX: CGFloat, y centerY: CGFloat, white: Bool = false) {
        let x = size == 16 ? (centerX - 512) * 4 / 3 + 544 : centerX
        let y = size == 16 ? floor(centerY / 64) * 64 + 32 : centerY
        let small = size <= 32
        let w: CGFloat = size == 16 ? 192 : 132
        let wick: CGFloat = small ? 64 : 44
        let h: CGFloat = size == 16 ? 320 : 264
        let r: CGFloat = size == 16 ? 48 : 34
        let length: CGFloat = size == 16 ? 464 : 428
        let stem = CGPath(roundedRect: CGRect(x: x - wick / 2, y: y - length / 2, width: wick, height: length),
            cornerWidth: wick / 2, cornerHeight: wick / 2, transform: nil)
        let body = CGPath(roundedRect: CGRect(x: x - w / 2, y: y - h / 2, width: w, height: h),
            cornerWidth: r, cornerHeight: r, transform: nil)
        let top = CGPoint(x: x - 36, y: y - h / 2)
        let bottom = CGPoint(x: x + 36, y: y + h / 2)
        let colors = white
            ? [color(0xffffff), color(0xf4f9ff), color(0xc5ddff)]
            : [color(0xaccfff), color(0x6da6ff), color(0x446afa)]
        shadow(stem, dy: 6, blur: 20, ink: color(0x000522, 0.5))
        shadow(body, dy: 15, blur: 32, ink: color(0x000524, 0.65))
        shadow(body, dy: 0, blur: 60, ink: color(0x4a92ff, 0.38))
        fill(stem, colors, top, bottom)
        fill(body, colors, top, bottom)
        if !small {
            ctx.saveGState()
            ctx.addPath(body)
            ctx.setLineWidth(5)
            ctx.replacePathWithStrokedPath()
            ctx.clip()
            ctx.drawLinearGradient(gradient([color(0xffffff, 0.84), color(0xd0eaff, 0.18), color(0x1e4fe2, 0.42)]),
                start: top, end: bottom, options: [])
            ctx.restoreGState()
        }
    }
    candle(x: 320, y: 604)
    candle(x: 512, y: 420, white: true)
    candle(x: 704, y: 512)

    let data = NSMutableData()
    let dest = CGImageDestinationCreateWithData(data, "public.png" as CFString, 1, nil)!
    CGImageDestinationAddImage(dest, ctx.makeImage()!, nil)
    precondition(CGImageDestinationFinalize(dest))
    return data as Data
}

let assets = URL(fileURLWithPath: "crates/kerzen-watch/assets", isDirectory: true)
let set = URL(fileURLWithPath: "target/kerzen-watch.iconset", isDirectory: true)
for dir in [assets, set] {
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
}
for n in [16, 32, 128, 256, 512] {
    for zoom in [1, 2] {
        let suffix = zoom == 1 ? "" : "@2x"
        try icon(n * zoom).write(to: set.appendingPathComponent("icon_\(n)x\(n)\(suffix).png"))
    }
}
// Vorschau für die Projektdokumentation.
try icon(256).write(to: assets.appendingPathComponent("kerzen-watch.png"))

let tool = Process()
tool.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
tool.arguments = ["-c", "icns", set.path, "-o", assets.appendingPathComponent("kerzen-watch.icns").path]
try tool.run()
tool.waitUntilExit()
precondition(tool.terminationStatus == 0)

// ICO enthält ein Verzeichnis und je Größe ein 32-Bit-PNG.
let sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
var directory = Data([0, 0, 1, 0, UInt8(sizes.count), 0])
var images = Data()
for size in sizes {
    let png = icon(size)
    let side = UInt8(truncatingIfNeeded: size)
    directory += [side, side, 0, 0, 1, 0, 32, 0]
    for value in [png.count, 6 + 16 * sizes.count + images.count] {
        directory.append(contentsOf: withUnsafeBytes(of: UInt32(value).littleEndian) { Array($0) })
    }
    images += png
}
try (directory + images).write(to: assets.appendingPathComponent("kerzen-watch.ico"))
