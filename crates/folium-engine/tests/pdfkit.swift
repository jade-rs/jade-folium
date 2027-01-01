// Read a PDF with PDFKit, which shares no code with folium-engine.
// Usage: pdfkit.swift FILE [PAGE LEFT BOTTOM WIDTH HEIGHT]...
// Prints page sizes, text and annotation counts, and the darkest and lightest
// gray value inside each area at 144 dpi.
import PDFKit

let args = CommandLine.arguments
let document = PDFDocument(url: URL(fileURLWithPath: args[1]))!
let pages = (0..<document.pageCount).map { document.page(at: $0)! }
let areas = stride(from: 2, to: args.count, by: 5).map { args[$0..<$0 + 5].map { Double($0)! } }

let ranges = areas.map { area -> [Int] in
    let page = pages[Int(area[0])]
    let box = page.bounds(for: .cropBox)
    let canvas = CGContext(data: nil, width: Int(box.width * 2), height: Int(box.height * 2),
                           bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceGray(),
                           bitmapInfo: CGImageAlphaInfo.none.rawValue)!
    canvas.scaleBy(x: 2, y: 2)
    canvas.setFillColor(gray: 1, alpha: 1)
    canvas.fill(box)
    page.draw(with: .cropBox, to: canvas)
    let bytes = canvas.data!.assumingMemoryBound(to: UInt8.self)
    let rect = CGRect(x: area[1], y: area[2], width: area[3], height: area[4])
    var low = 255, high = 0
    for y in Int((box.height - rect.maxY) * 2)..<Int((box.height - rect.minY) * 2) {
        for x in Int(rect.minX * 2)..<Int(rect.maxX * 2) {
            let value = Int(bytes[y * canvas.bytesPerRow + x])
            low = min(low, value)
            high = max(high, value)
        }
    }
    return [low, high]
}
let report: [String: Any] = [
    "sizes": pages.map { page -> [Double] in
        let box = page.bounds(for: .cropBox)
        return [box.width, box.height]
    },
    "texts": pages.map { $0.string ?? "" },
    "annotations": pages.map { $0.annotations.count },
    "ranges": ranges
]
FileHandle.standardOutput.write(try JSONSerialization.data(withJSONObject: report))
