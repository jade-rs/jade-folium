import AppKit

// Two 300 dpi image-only pages with reproducible, light paper noise.
let width = 2550, height = 3300
var box = CGRect(x: 0, y: 0, width: 612, height: 792)
let url = URL(fileURLWithPath: CommandLine.arguments[1])
let pdf = CGContext(url as CFURL, mediaBox: &box, nil)!
var seed: UInt64 = 42
for text in ["契約金額：120,000円", "支払期限：2027年1月31日"] {
    let canvas = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
        bytesPerRow: width * 4, space: CGColorSpaceCreateDeviceRGB(),
        bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
    let pixels = canvas.data!.assumingMemoryBound(to: UInt32.self)
    for i in 0..<(width * height) {
        seed = seed &* 6364136223846793005 &+ 1
        pixels[i] = UInt32(seed >> 32) | 0xfff0f0f0
    }
    NSGraphicsContext.current = NSGraphicsContext(cgContext: canvas, flipped: false)
    (text as NSString).draw(at: CGPoint(x: 230, y: 2700),
        withAttributes: [.font: NSFont.systemFont(ofSize: 90)])
    NSGraphicsContext.current = nil
    pdf.beginPDFPage(nil)
    pdf.draw(canvas.makeImage()!, in: box)
    pdf.endPDFPage()
}
pdf.closePDF()
