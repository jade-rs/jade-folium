use folium::{compare::compare, pdf::Document};
use serde_json::json;
use std::{collections::HashMap, fs, process::Command};

#[test]
fn compare_pdfs_with_inserted_deleted_edited_and_graphical_pages() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let script = dir.path().join("fixture.swift");
    fs::write(
        &script,
        r#"
import AppKit

func write(_ name: String, _ pages: [String]){
    var box = CGRect(x: 0, y: 0, width: 240, height: 160)
    let pdf = CGContext(URL(fileURLWithPath: name + ".pdf") as CFURL, mediaBox: &box, nil)!
    for page in pages {
        pdf.beginPDFPage(nil)
        NSGraphicsContext.current = NSGraphicsContext(cgContext: pdf, flipped: false)
        for (i, line) in page.split(separator: "|").enumerated() where line != "*" {
            (String(line) as NSString).draw(at: CGPoint(x: 20, y: 110 - i * 32), withAttributes: [.font: NSFont.systemFont(ofSize: 16)])
        }
        if page.hasSuffix("*") {
            pdf.setFillColor(gray: 0, alpha: 1)
            pdf.fill(CGRect(x: 20, y: 10, width: 80, height: 22))
        }
        NSGraphicsContext.current = nil
        pdf.endPDFPage()
    }
    pdf.closePDF()
}
let base = ["Cover", "Price|100|USD", "*", "End"]
write("base", base)
write("copy", base)
write("insert", ["Cover", "Notice", "Price|100|USD", "*", "End"])
write("update", ["Cover", "Price|150|USD", "*", "End"])
write("mixed", ["Cover", "Notice", "Price|150|USD", "*"])
write("image", ["Cover", "Price|100|USD", "", "End"])
write("stamp", ["Cover|*", "Price|100|USD", "*", "End"])
"#,
    )?;
    assert!(
        Command::new("swift")
            .arg(script)
            .current_dir(dir.path())
            .status()?
            .success()
    );
    let mut files = HashMap::new();
    for name in [
        "base", "copy", "insert", "update", "mixed", "image", "stamp",
    ] {
        files.insert(
            name,
            Document::open(dir.path().join(format!("{name}.pdf")))?,
        );
    }
    let mut expected = vec![];
    let mut actual = vec![];
    for step in tenkei::read_trace(include_str!("../specs/compare.itf.json")).unwrap() {
        let before = &files[step.command["before"].as_str().unwrap()];
        let after = &files[step.command["after"].as_str().unwrap()];
        let changes = compare(before, after)?;
        expected.push(step.expected);
        actual.push(json!({
            "oldPages":changes.iter().map(|c|c.before.map_or(0,|i|i+1)).collect::<Vec<_>>(),
            "newPages":changes.iter().map(|c|c.after.map_or(0,|i|i+1)).collect::<Vec<_>>(),
            "removed":changes.iter().flat_map(|c|&c.removed).collect::<Vec<_>>(),
            "added":changes.iter().flat_map(|c|&c.added).collect::<Vec<_>>(),
        }));
    }
    tenkei::compare("compare.documents", &expected, &actual).unwrap();
    Ok(())
}
