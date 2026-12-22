// Synthetic scans with no text layer. All drawing coordinates are PDF points.
import AppKit

var box = CGRect(x: 0, y: 0, width: 612, height: 792)
let url = URL(fileURLWithPath: CommandLine.arguments[1])
let pdf = CGContext(url as CFURL, mediaBox: &box, nil)!

func scan(scale: Int, _ draw: (CGContext) -> Void) {
    let canvas = CGContext(data: nil, width: 612 * scale, height: 792 * scale, bitsPerComponent: 8,
        bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
        bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
    canvas.scaleBy(x: CGFloat(scale), y: CGFloat(scale))
    canvas.setFillColor(gray: 1, alpha: 1)
    canvas.fill(box)
    NSGraphicsContext.current = NSGraphicsContext(cgContext: canvas, flipped: false)
    draw(canvas)
    NSGraphicsContext.current = nil
    pdf.beginPDFPage(nil)
    pdf.draw(canvas.makeImage()!, in: box)
    pdf.endPDFPage()
}

func label(_ text: String, _ x: Int, _ y: Int, _ size: CGFloat) {
    (text as NSString).draw(at: CGPoint(x: x, y: y), withAttributes: [
        .font: NSFont.systemFont(ofSize: size), .foregroundColor: NSColor.black
    ])
}

scan(scale: 1) { _ in
    label("業務委託契約書", 60, 690, 18)
    label("契約金額：120,000円", 60, 634, 14)
    label("支払期限：2027年1月31日", 60, 596, 14)
}
scan(scale: 3) { _ in
    for (column, text) in ["業務委託契約書", "契約期間は一年間とする", "株式会社青葉"].enumerated() {
        for (i, glyph) in text.enumerated() {
            label(String(glyph), 470 - column * 70, 684 - i * 25, 22)
        }
    }
}
scan(scale: 3) { canvas in
    label("取引明細書", 60, 714, 20)
    canvas.setStrokeColor(gray: 0.3, alpha: 1)
    canvas.setLineWidth(0.7)
    for i in 0...12 {
        let y = 656 - 44 * i
        for x in [60, 222, 384] {
            canvas.stroke(CGRect(x: x, y: y, width: 162, height: 44))
        }
        label(i == 0 ? "伝票番号" : "AB-\(2000 + i)", 76, y + 12, 16)
        label(i == 0 ? "納品月" : "2027年\(i)月", 238, y + 12, 16)
        label(i == 0 ? "請求金額" : "\(100 + i),000円", 400, y + 12, 16)
    }
}
pdf.closePDF()
