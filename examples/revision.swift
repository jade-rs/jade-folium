import AppKit

var box = CGRect(x: 0, y: 0, width: 520, height: 640)
let url = URL(fileURLWithPath: CommandLine.arguments[1])
let pdf = CGContext(url as CFURL, mediaBox: &box, nil)!
let pages = [
    ["業務委託契約書", "会社名：株式会社青葉", "契約締結日：2026年12月20日", "契約金額：150,000円", "contact@example.com"],
    ["追加条項", "作業報告書を毎月末に提出する。"],
    ["請求先", "支払期限：2027年1月31日", "billing@example.com"]
]
for lines in pages {
    pdf.beginPDFPage(nil)
    NSGraphicsContext.current = NSGraphicsContext(cgContext: pdf, flipped: false)
    for (index, line) in lines.enumerated() {
        let font = index == 0 ? NSFont.boldSystemFont(ofSize: 24) : NSFont.systemFont(ofSize: 16)
        (line as NSString).draw(at: CGPoint(x: 50, y: 540 - index * 60), withAttributes: [.font: font])
    }
    NSGraphicsContext.current = nil
    pdf.endPDFPage()
}
pdf.closePDF()
