import PDFKit

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data(message.utf8))
    exit(1)
}

let args = CommandLine.arguments
guard args.count >= 3,
      let source = PDFDocument(data: FileHandle.standardInput.readDataToEndOfFile()),
      !source.isLocked, source.allowsDocumentAssembly,
      source.pageCount == Int(args[1]) else {
    fail("ページを編集できません。原本のページ数と編集権限を確認してください。")
}
let output = PDFDocument()
let indices = args.dropFirst(2).compactMap { Int($0) }
guard indices.count == args.count - 2 && (1...200).contains(indices.count) else {
    fail("ページ数が不正です。")
}
var pixels: CGFloat = 0
for index in indices {
    guard (0..<source.pageCount).contains(index),
          let page = source.page(at: index)?.copy() as? PDFPage else {
        fail("ページを複製できません。")
    }
    let box = page.bounds(for: .cropBox)
    pixels += ceil(box.width * 2) * ceil(box.height * 2)
    guard pixels <= 160_000_000 else {
        fail("編集後の PDF は総画素数の上限を超えています。")
    }
    output.insert(page, at: output.pageCount)
}

guard let bytes = output.dataRepresentation(), bytes.count <= 50 * 1024 * 1024,
      let saved = PDFDocument(data: bytes), saved.pageCount == indices.count else {
    fail("50 MiB 以下の PDF に保存できません。")
}
for (i, original) in indices.enumerated() {
    guard let a = source.page(at: original), let b = saved.page(at: i),
          a.string == b.string, a.rotation == b.rotation,
          a.bounds(for: .cropBox) == b.bounds(for: .cropBox) else {
        fail("保存後の本文またはページサイズが原本と一致しません。")
    }
}
FileHandle.standardOutput.write(bytes)
