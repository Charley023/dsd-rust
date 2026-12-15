// Run from the project root. Artwork only, independent of the player and build.
import AppKit

let output = URL(fileURLWithPath: "target/gui-build/branding-preview", isDirectory: true)
let iconset = output.appendingPathComponent("RustInPeace.iconset", isDirectory: true)
try FileManager.default.createDirectory(at: iconset, withIntermediateDirectories: true)

let graphite = "#17191C", steel = "#292C30", oxide = "#AD7250"
let rust = "#BB825F", silver = "#E1E3E5"
let name = "Rust in Peace", tagline = "Bit-perfect. World imperfect."
let tau = Double.pi * 2
func sine(_ phase: Double) -> Double { sin(tau * phase) }
func number(_ value: Double) -> String { String(format: "%.3f", value) }

// One constant-width mark per bit cell. The accumulated quantization error
// stays within half a bit, even across a run of identical bits.
func pulses(_ count: Int) -> [Bool] {
    var residual = 0.0
    let stream = (0..<count).map { i in
        let phase = (Double(i) + 0.5) / Double(count)
        residual += (1 + 0.90 * sine(phase)) / 2
        let high = residual >= 0.5
        if high { residual -= 1 }
        precondition(abs(residual) <= 0.500001)
        return high
    }
    precondition(stream.filter { $0 }.count == count / 2)
    return stream
}

func artwork(_ size: Int) -> String {
    // Coordinates are in a 1024-unit square. The smaller drawings have
    // wider breaks, strokes and clearances, with fewer samples per cycle.
    let count: Int
    let ring, wave, radius, span, gap, inset: Double
    switch size {
    case 16:  (count, ring, wave, radius, span, gap, inset) = (6, 70, 68, 338, 494, 26, 64)
    case 32:  (count, ring, wave, radius, span, gap, inset) = (10, 45, 43, 324, 490, 17, 80)
    case 64:  (count, ring, wave, radius, span, gap, inset) = (18, 32, 29, 314, 488, 13, 92)
    case 128: (count, ring, wave, radius, span, gap, inset) = (28, 23, 21, 308, 490, 10, 96)
    case 256: (count, ring, wave, radius, span, gap, inset) = (44, 19, 17, 304, 494, 8, 100)
    default:  (count, ring, wave, radius, span, gap, inset) = (60, 16, 15, 302, 496, 7, 100)
    }
    let edge = 1024 - 2 * inset, step = span / Double(count)
    let amplitude = 126.0, start = 512 - span / 2
    let bits = pulses(count)
    let bars = bits.enumerated().map { i, high in
        let x = start + (Double(i) + 0.5) * step
        let sign = high ? -1.0 : 1.0
        return "M\(number(x)) \(number(512 + sign * (size < 64 ? 18 : 13)))V\(number(512 + sign * 134))"
    }.joined(separator: " ")

    // Cubic Hermite segments match the value and slope of the same sine.
    let segments = 32
    let dx = span / Double(segments)
    func y(_ phase: Double) -> Double { 512 - amplitude * sine(phase) }
    func tangent(_ phase: Double) -> Double { -amplitude * tau * cos(tau * phase) / Double(segments) / 3 }
    var curve = "M\(number(start)) 512"
    for i in 0..<segments {
        let a = Double(i) / Double(segments), b = Double(i + 1) / Double(segments)
        let x = start + Double(i) * dx
        curve += " C\(number(x + dx/3)) \(number(y(a) + tangent(a)))"
        curve += " \(number(x + 2*dx/3)) \(number(y(b) - tangent(b))) \(number(x + dx)) \(number(y(b)))"
    }
    func point(_ degrees: Double) -> String {
        let angle = degrees * tau / 360
        return "\(number(512 + radius * cos(angle))) \(number(512 + radius * sin(angle)))"
    }
    let breaks = [-94.0, -21, 30, 122, 182, 266]
    let arcs = zip(breaks, breaks.dropFirst()).map { a, b in
        "M\(point(a + gap/2)) A\(radius) \(radius) 0 0 1 \(point(b - gap/2))"
    }.joined(separator: " ")
    let rim = max(3, 512 / Double(size))
    let weight = step * (size <= 64 ? 0.52 : 0.55)
    return """
    <svg xmlns="http://www.w3.org/2000/svg" width="\(size)" height="\(size)" viewBox="0 0 1024 1024">
      <title>Rust in Peace — The Analogue Within</title>
      <rect x="\(inset)" y="\(inset)" width="\(edge)" height="\(edge)" rx="\(number(edge * 0.226))" fill="\(graphite)" stroke="\(silver)" stroke-opacity="0.20" stroke-width="\(rim)"/>
      <g fill="none" stroke-linecap="round">
        <path id="oxide" stroke="\(oxide)" stroke-width="\(ring)" d="\(arcs)"/>
        <path id="pdm" stroke="\(rust)" stroke-opacity="\(size <= 64 ? 0.92 : 0.78)" stroke-width="\(number(weight))" d="\(bars)"/>
        <path stroke="\(graphite)" stroke-width="\(wave * 1.62)" d="\(curve)"/>
        <path id="analogue" stroke="\(silver)" stroke-width="\(wave)" d="\(curve)"/>
      </g>
    </svg>
    """
}

func render(_ w: Int, _ h: Int, scale: Int = 1, draw: () -> Void) -> Data {
    let context = CGContext(data: nil, width: w * scale, height: h * scale, bitsPerComponent: 8,
                            bytesPerRow: 0, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: false)
    context.scaleBy(x: CGFloat(scale), y: CGFloat(scale))
    draw()
    NSGraphicsContext.restoreGraphicsState()
    let rep = NSBitmapImageRep(cgImage: context.makeImage()!)
    return rep.representation(using: .png, properties: [:])!
}

let master = artwork(1024)
try master.write(to: output.appendingPathComponent("The-Analogue-Within.svg"), atomically: true, encoding: .utf8)
var images: [Int: NSImage] = [:]
for size in [16, 32, 64, 128, 256, 512, 1024, 2048] {
    let vector = NSImage(data: Data(artwork(size).utf8))!
    let png = render(size, size) {
        vector.draw(in: NSRect(x: 0, y: 0, width: size, height: size))
    }
    images[size] = NSImage(data: png)!
    if size == 2048 {
        try png.write(to: output.appendingPathComponent("The-Analogue-Within.png"))
    }
    for factor in [1, 2] where [16, 32, 128, 256, 512].contains(size / factor) {
        let base = size / factor, suffix = factor == 2 ? "@2x" : ""
        try png.write(to: iconset.appendingPathComponent("icon_\(base)x\(base)\(suffix).png"))
    }
}

func color(_ hex: String, _ alpha: CGFloat = 1) -> NSColor {
    let rgb = Int(hex.dropFirst(), radix: 16)!
    func channel(_ shift: Int) -> CGFloat { CGFloat((rgb >> shift) & 255) / 255 }
    return NSColor(srgbRed: channel(16), green: channel(8), blue: channel(0), alpha: alpha)
}

func fill(_ hex: String, _ x: Double, _ y: Double, _ w: Double, _ h: Double) {
    color(hex).setFill()
    NSRect(x: x, y: y, width: w, height: h).fill()
}

func label(_ text: String, _ x: Double, _ y: Double, _ size: Double, _ ink: NSColor,
           centered: Bool = false, weight: NSFont.Weight = .regular, spacing: Double = 0, mono: Bool = false) {
    let font = mono ? NSFont.monospacedSystemFont(ofSize: size, weight: weight) : NSFont.systemFont(ofSize: size, weight: weight)
    let line = NSAttributedString(string: text, attributes: [.font: font, .foregroundColor: ink, .kern: spacing])
    let bounds = line.size()
    line.draw(at: NSPoint(x: x - (centered ? bounds.width / 2 : 0), y: y - bounds.height / 2))
}

func icon(_ x: Double, _ y: Double, _ width: Double, pixels: Int = 1024) {
    images[pixels]!.draw(in: NSRect(x: x - width/2, y: y - width/2, width: width, height: width))
}

let background = "#101214"
func about() {
    fill(background, 0, 0, 720, 864)
    icon(360, 595, 500)
    label(name, 360, 318, 67, color(silver), centered: true, weight: .regular, spacing: 0.25)
    label(tagline, 360, 239, 28, color(silver, 0.76), centered: true, spacing: 0.75)
    fill(oxide, 324, 187, 72, 3)
    label("Native DSD Player for macOS", 360, 137, 23, color(silver, 0.56), centered: true)
}

func wordmark() {
    fill(graphite, 0, 0, 600, 196)
    icon(100, 98, 168)
    label(name, 204, 120, 53, color(silver), weight: .regular, spacing: 0.2)
    label(tagline, 206, 64, 23, color(silver, 0.76), spacing: 0.55)
}

try render(720, 864, scale: 2, draw: about).write(to: output.appendingPathComponent("About.png"))
try render(600, 196, scale: 3, draw: wordmark).write(to: output.appendingPathComponent("Wordmark.png"))
let proof = render(1440, 864) {
    fill(graphite, 0, 0, 1440, 864)
    about()
    func section(_ text: String, _ y: Double, _ next: Double) {
        label(text, 782, y, 17, color(rust), weight: .medium, spacing: 2, mono: true)
        fill(steel, next, y, 1378-next, 2)
    }
    section("README", 785, 878)
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current!.cgContext.translateBy(x: 780, y: 554)
    wordmark()
    NSGraphicsContext.restoreGraphicsState()
    section("ICON SIZES", 513, 926)
    for (pixels, x) in [(256, 886.0), (128, 1094), (64, 1217), (32, 1298), (16, 1360)] {
        icon(x, 365, Double(pixels), pixels: pixels)
        label("\(pixels)", x, 222, 17, color(silver, 0.72), centered: true, mono: true)
    }
    section("PALETTE", 156, 892)
    for (i, hex) in [graphite, steel, oxide, rust, silver].enumerated() {
        let x = 782 + 121 * Double(i)
        fill(steel, x, 83, 112, 38)
        fill(hex, x+2, 85, 108, 34)
        label(hex, x+56, 57, 16, color(silver, 0.72), centered: true, mono: true)
    }
}
try proof.write(to: output.appendingPathComponent("Preview.png"))
