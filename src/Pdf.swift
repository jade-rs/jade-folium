import PDFKit

struct Failure: Error {
    let message: String
    init(_ message: String) { self.message = message }
}

struct Hit: Encodable {
    let page: Int
    let text: String
    let bounds: CGRect
}

struct Inspection: Encodable {
    let pages: Int
    let sizes: [[CGFloat]]
    let texts: [String]
    let hits: [Hit]
}

let email = try NSRegularExpression(
    pattern: #"(?<![A-Za-z0-9_!#$%&'*+/=?^`{|}~.-])[A-Za-z0-9_!#$%&'*+/=?^`{|}~-]+(?:\.[A-Za-z0-9_!#$%&'*+/=?^`{|}~-]+)*@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,63}(?![A-Za-z0-9-])"#
)
let invalid = Failure("ページ番号または選択した候補が無効です。")
let rendering = Failure("ページを画像に変換できませんでした。")
let writing = Failure("PDFの作成または検証に失敗しました。")

func inspect(_ document: PDFDocument) throws -> Inspection {
    guard (1...200).contains(document.pageCount) else {
        throw Failure("1〜200ページのPDFを選んでください。")
    }
    var hits: [Hit] = []
    var sizes: [[CGFloat]] = []
    var texts: [String] = []
    var pixels: CGFloat = 0
    for index in 0..<document.pageCount {
        guard let page = document.page(at: index) else { throw rendering }
        let box = page.bounds(for: .cropBox)
        pixels += ceil(box.width * 2) * ceil(box.height * 2)
        guard page.rotation == 0, box.origin == .zero,
              (1...4096).contains(box.width), (1...4096).contains(box.height),
              box.width * box.height <= 6_000_000, pixels <= 160_000_000 else {
            throw Failure("回転や原点のずれがあるページ、またはサイズが大きすぎるPDFには対応していません。")
        }
        sizes.append([box.width, box.height])
        let text = page.string ?? ""
        texts.append(text)
        let source = text as NSString
        guard source.length <= 500_000 else { throw Failure("ページの文字数が多すぎます。") }
        guard text.contains("@") else { continue }
        for match in email.matches(in: text, range: NSRange(location: 0, length: source.length)) {
            let address = source.substring(with: match.range)
            guard let selection = page.selection(for: match.range), selection.string == address,
                  box.contains(selection.bounds(for: page)), !selection.bounds(for: page).isEmpty else {
                throw Failure("メールアドレスの位置を確認できませんでした。")
            }
            let bounds = selection.bounds(for: page).insetBy(dx: -2, dy: -2).integral
            hits.append(Hit(page: index, text: address, bounds: bounds))
            guard hits.count <= 5000 else { throw Failure("メールアドレスの候補が多すぎます。") }
        }
    }
    return Inspection(pages: document.pageCount, sizes: sizes, texts: texts, hits: hits)
}

func raster(_ page: PDFPage, index: Int, hits: [Hit], selected: Set<Int>, scale: CGFloat = 2) throws -> CGImage {
    let box = page.bounds(for: .cropBox)
    let width = Int(ceil(box.width * scale))
    let height = Int(ceil(box.height * scale))
    guard let canvas = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
                                 bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                                 bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { throw rendering }
    canvas.scaleBy(x: CGFloat(width) / box.width, y: CGFloat(height) / box.height)
    canvas.setFillColor(gray: 1, alpha: 1)
    canvas.fill(box)
    canvas.saveGState()
    page.draw(with: .cropBox, to: canvas)
    canvas.restoreGState()
    canvas.setShouldAntialias(false)
    canvas.setFillColor(gray: 0, alpha: 1)
    for id in selected where hits[id].page == index {
        canvas.fill(hits[id].bounds)
    }
    guard let image = canvas.makeImage() else { throw rendering }
    return image
}

func export(_ document: PDFDocument, hits: [Hit], selected: Set<Int>) throws -> Data {
    let data = NSMutableData()
    guard let consumer = CGDataConsumer(data: data),
          let pdf = CGContext(consumer: consumer, mediaBox: nil, nil) else { throw writing }
    for index in 0..<document.pageCount {
        try autoreleasepool {
            guard let page = document.page(at: index) else { throw rendering }
            let image = try raster(page, index: index, hits: hits, selected: selected)
            var box = page.bounds(for: .cropBox)
            pdf.beginPage(mediaBox: &box)
            pdf.draw(image, in: box)
            pdf.endPage()
        }
    }
    pdf.closePDF()
    guard let result = PDFDocument(data: data as Data), result.pageCount == document.pageCount else {
        throw writing
    }
    for index in 0..<result.pageCount {
        guard let page = result.page(at: index), page.numberOfCharacters == 0,
              page.annotations.isEmpty else { throw writing }
    }
    return data as Data
}

func run(_ args: [String]) throws -> Data {
    let limit = 50 * 1024 * 1024
    var input = Data()
    while let chunk = try FileHandle.standardInput.read(upToCount: 1024 * 1024), !chunk.isEmpty {
        guard input.count + chunk.count <= limit else { throw Failure("50 MB以下のPDFを選んでください。") }
        input.append(chunk)
    }
    guard input.starts(with: "%PDF-".utf8),
          let document = PDFDocument(data: input), !document.isLocked else {
        throw Failure("PDFを開けません。50 MB以下のパスワード不要なPDFを選んでください。")
    }
    let info = try inspect(document)
    if args == ["inspect"] { return try JSONEncoder().encode(info) }
    if args == ["thumbnails"] {
        let pictures: [Data] = try info.sizes.enumerated().map { index, size in
            try autoreleasepool {
                guard let page = document.page(at: index) else { throw rendering }
                let image = try raster(page, index: index, hits: [], selected: [], scale: 224 / max(size[0], size[1]))
                guard let data = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) else { throw rendering }
                return data
            }
        }
        return try JSONEncoder().encode(pictures)
    }
    guard args.count == 2 else { throw invalid }
    if args[0] == "image", let index = Int(args[1]), info.sizes.indices.contains(index),
       let page = document.page(at: index) {
        let image = try raster(page, index: index, hits: [], selected: [])
        guard let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) else { throw rendering }
        return png
    }
    guard args[0] == "export" else { throw invalid }
    let ids = args[1]
    var selected = Set<Int>()
    if !ids.isEmpty {
        for value in ids.split(separator: ",", omittingEmptySubsequences: false) {
            guard let id = Int(value), info.hits.indices.contains(id) else { throw invalid }
            selected.insert(id)
        }
    }
    guard !selected.isEmpty else { throw invalid }
    return try export(document, hits: info.hits, selected: selected)
}

do {
    try FileHandle.standardOutput.write(contentsOf: run(Array(CommandLine.arguments.dropFirst())))
} catch {
    let message = (error as? Failure)?.message ?? "PDFを処理できませんでした。"
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}
