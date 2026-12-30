// Draw three columns of vertical Japanese text. Usage: vertical.swift FILE
import AppKit
import CoreText

let url = URL(fileURLWithPath: CommandLine.arguments[1]) as CFURL
var box = CGRect(x: 0, y: 0, width: 595, height: 842)
let context = CGContext(url, mediaBox: &box, nil)!
context.beginPDFPage(nil)
let text = NSAttributedString(
    string: "業務委託契約書\n甲は乙に対し、金１２０，０００円を支払う。\n期限は「令和九年」一月三十一日とする。",
    attributes: [
        .font: CTFontCreateWithName("HiraMinProN-W3" as CFString, 14, nil),
        NSAttributedString.Key(kCTVerticalFormsAttributeName as String): true,
    ])
let frame = CTFramesetterCreateFrame(
    CTFramesetterCreateWithAttributedString(text), CFRange(),
    CGPath(rect: CGRect(x: 100, y: 100, width: 400, height: 640), transform: nil),
    [kCTFrameProgressionAttributeName: CTFrameProgression.rightToLeft.rawValue] as CFDictionary)
CTFrameDraw(frame, context)
context.endPDFPage()
context.closePDF()
