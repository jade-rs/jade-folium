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

struct Line: Codable {
    let text: String
    let bounds: CGRect
}

struct Inspection: Encodable {
    let pages: Int
    let sizes: [[CGFloat]]
    let texts: [String]
    let lines: [[Line]]
    let hits: [Hit]
}

let email = try NSRegularExpression(
    pattern: #"(?<![A-Za-z0-9_!#$%&'*+/=?^`{|}~.-])[A-Za-z0-9_!#$%&'*+/=?^`{|}~-]+(?:\.[A-Za-z0-9_!#$%&'*+/=?^`{|}~-]+)*@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,63}(?![A-Za-z0-9-])"#
)
let invalid = Failure("ページ番号または選択した候補が無効です。")
let rendering = Failure("ページを画像に変換できませんでした。")
let writing = Failure("PDFの作成または検証に失敗しました。")

func textLines(_ page: PDFPage, source: NSString, box: CGRect) -> [Line] {
    var lines: [Line] = []
    func append(_ selection: PDFSelection?) {
        guard let selection, let text = selection.string?.trimmingCharacters(in: .whitespacesAndNewlines),
              !text.isEmpty else { return }
        let bounds = selection.bounds(for: page).intersection(box)
        if !bounds.isEmpty { lines.append(Line(text: text, bounds: bounds)) }
    }

    for selection in page.selection(for: box)?.selectionsByLine() ?? [] {
        // PDFKit can join columns with a single space spanning the gutter.
        for i in 0..<selection.numberOfTextRanges(on: page) {
            let range = selection.range(at: i, on: page)
            guard range.location != NSNotFound, NSMaxRange(range) <= source.length else { continue }
            var start = range.location
            for index in range.location..<NSMaxRange(range) where source.character(at: index) == 32 {
                guard let space = page.selection(for: NSRange(location: index, length: 1)),
                      space.bounds(for: page).width > selection.bounds(for: page).height else { continue }
                if index > start { append(page.selection(for: NSRange(location: start, length: index - start))) }
                start = index + 1
            }
            if start < NSMaxRange(range) {
                append(page.selection(for: NSRange(location: start, length: NSMaxRange(range) - start)))
            }
        }
    }
    return lines
}

func inspect(_ document: PDFDocument, includeLines: Bool, includeHits: Bool) throws -> Inspection {
    guard (1...200).contains(document.pageCount) else {
        throw Failure("1〜200ページのPDFを選んでください。")
    }
    var lines: [[Line]] = []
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
        if !includeLines && !includeHits { continue }
        let text = page.string ?? ""
        texts.append(text)
        let source = text as NSString
        guard source.length <= 500_000 else { throw Failure("ページの文字数が多すぎます。") }
        if includeLines { lines.append(textLines(page, source: source, box: box)) }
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
    return Inspection(pages: document.pageCount, sizes: sizes, texts: texts, lines: lines, hits: hits)
}

func raster(_ page: PDFPage, index: Int, hits: [Hit], selected: Set<Int>, scale: CGFloat = 2,
            edit: (CGContext) throws -> Void = { _ in }) throws -> CGImage {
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
    try edit(canvas)
    guard let image = canvas.makeImage() else { throw rendering }
    return image
}

enum Output {
    case redacted([Hit], Set<Int>)
    case translated([[Line]])
}

func clearLines(_ lines: [Line], in page: CGRect, on canvas: CGContext) throws -> [CGFloat] {
    guard !lines.isEmpty else { return [] }
    guard let pixels = canvas.data?.assumingMemoryBound(to: UInt8.self) else { throw rendering }
    return try lines.map { line -> CGFloat in
        let box = line.bounds
        guard box.size.width > 0, box.size.height > 0,
              page.insetBy(dx: -0.01, dy: -0.01).contains(box) else { throw invalid }

        // The median of samples across the line ignores isolated strokes of ink.
        var samples: [[UInt8]] = [[], [], []]
        for row in [0.03, 0.97] {
            let y = box.minY + box.height * CGFloat(row)
            let py = min(canvas.height - 1, max(0, Int((1 - y / page.height) * CGFloat(canvas.height))))
            for column in 0..<15 {
                let x = box.minX + box.width * (CGFloat(column) + 0.5) / 15
                let px = min(canvas.width - 1, max(0, Int(x / page.width * CGFloat(canvas.width))))
                let offset = py * canvas.bytesPerRow + px * 4
                for channel in 0..<3 { samples[channel].append(pixels[offset + channel]) }
            }
        }
        let rgb = samples.map { CGFloat($0.sorted()[$0.count / 2]) / 255 }
        canvas.setFillColor(red: rgb[0], green: rgb[1], blue: rgb[2], alpha: 1)
        canvas.fill(box)
        return 0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2] < 0.5 ? 1 : 0
    }
}

func drawTranslations(_ lines: [Line], foregrounds: [CGFloat], to pdf: CGContext) throws {
    for (line, gray) in zip(lines, foregrounds) {
        let text = NSAttributedString(string: line.text, attributes: [
            .font: NSFont.systemFont(ofSize: 16),
            .foregroundColor: NSColor(white: gray, alpha: 1)
        ])
        let glyphs = CTLineCreateWithAttributedString(text)
        let bounds = CTLineGetBoundsWithOptions(glyphs, []).union(CTLineGetBoundsWithOptions(glyphs, .useGlyphPathBounds))
        guard !bounds.isEmpty else { throw invalid }
        let box = line.bounds
        let scale = 0.99 * min(box.width / bounds.width, box.height / bounds.height)
        pdf.saveGState()
        pdf.translateBy(x: box.minX - bounds.minX * scale, y: box.midY - bounds.midY * scale)
        pdf.scaleBy(x: scale, y: scale)
        pdf.textMatrix = .identity
        pdf.textPosition = .zero
        CTLineDraw(glyphs, pdf)
        pdf.restoreGState()
    }
}

func export(_ document: PDFDocument, output: Output) throws -> Data {
    let data = NSMutableData()
    guard let consumer = CGDataConsumer(data: data),
          let pdf = CGContext(consumer: consumer, mediaBox: nil, nil) else { throw writing }
    for index in 0..<document.pageCount {
        try autoreleasepool {
            guard let page = document.page(at: index) else { throw rendering }
            var box = page.bounds(for: .cropBox)
            pdf.beginPage(mediaBox: &box)
            switch output {
            case let .redacted(hits, selected):
                pdf.draw(try raster(page, index: index, hits: hits, selected: selected), in: box)
            case let .translated(pages):
                var foregrounds: [CGFloat] = []
                let image = try raster(page, index: index, hits: [], selected: []) { canvas in
                    foregrounds = try clearLines(pages[index], in: box, on: canvas)
                }
                pdf.draw(image, in: box)
                try drawTranslations(pages[index], foregrounds: foregrounds, to: pdf)
            }
            pdf.endPage()
        }
    }
    pdf.closePDF()
    guard let result = PDFDocument(data: data as Data), result.pageCount == document.pageCount else {
        throw writing
    }
    for index in 0..<result.pageCount {
        guard let page = result.page(at: index), page.annotations.isEmpty else { throw writing }
        switch output {
        case .redacted:
            guard page.numberOfCharacters == 0 else { throw writing }
        case let .translated(pages):
            guard pages[index].isEmpty || page.numberOfCharacters > 0 else { throw writing }
        }
    }
    return data as Data
}

func run(_ args: [String]) throws -> Data {
    let limit = 50 * 1024 * 1024
    let translating = args == ["translate"]
    let inputLimit = translating ? 2 * limit + 8 : limit
    var input = Data()
    while let chunk = try FileHandle.standardInput.read(upToCount: 1024 * 1024), !chunk.isEmpty {
        guard input.count + chunk.count <= inputLimit else { throw Failure("50 MB以下のPDFを選んでください。") }
        input.append(chunk)
    }
    var translations: [[Line]]?
    if translating {
        guard input.count >= 8 else { throw invalid }
        let length = input.prefix(8).reduce(UInt64(0)) { ($0 << 8) | UInt64($1) }
        guard length <= limit, 8 + Int(length) < input.count else { throw invalid }
        let end = 8 + Int(length)
        translations = try JSONDecoder().decode([[Line]].self, from: input[8..<end])
        input.removeFirst(end)
    }
    guard input.count <= limit, input.starts(with: "%PDF-".utf8),
          let document = PDFDocument(data: input), !document.isLocked else {
        throw Failure("PDFを開けません。50 MB以下のパスワード不要なPDFを選んでください。")
    }
    let info = try inspect(document, includeLines: args == ["inspect"], includeHits: args.first == "export")
    if let translations {
        guard translations.count == info.pages else { throw invalid }
        return try export(document, output: .translated(translations))
    }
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
    return try export(document, output: .redacted(info.hits, selected))
}

do {
    try FileHandle.standardOutput.write(contentsOf: run(Array(CommandLine.arguments.dropFirst())))
} catch {
    let message = (error as? Failure)?.message ?? "PDFを処理できませんでした。"
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}
