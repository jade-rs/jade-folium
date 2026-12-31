#![cfg(target_os = "macos")]
use folium::{compare::compare, pdf::Document};
use serde_json::json;
use std::{collections::HashMap, fs, process::Command};

fn fixtures(dir: &std::path::Path, long: bool) -> anyhow::Result<()> {
    let script = dir.join("fixture.swift");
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
if CommandLine.arguments.contains("long") {
    let a = (1...100).map { "Invoice|ID-\($0)|100" }
    var b = (1...100).map { "Invoice|ID-\($0)|150" }
    b[49] = a[49]
    b.remove(at: 73)
    b.insert("Invoice|ID-999|100", at: 24)
    write("a", a)
    write("b", b)
    exit(0)
}
let forms = ["Invoice|ID-1|100", "Invoice|ID-2|100", "Invoice|ID-3|100"]
write("forms", forms)
write("revised", [forms[0], "Invoice|ID-4|100", "Invoice|ID-2|150", forms[2]])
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
            .arg(if long { "long" } else { "short" })
            .current_dir(dir)
            .status()?
            .success()
    );
    Ok(())
}

#[test]
fn compare_pdfs_with_inserted_deleted_edited_and_graphical_pages() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    fixtures(dir.path(), false)?;
    let mut files = HashMap::new();
    for name in [
        "base", "copy", "insert", "update", "mixed", "image", "stamp", "forms", "revised",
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

#[test]
#[ignore = "renders 200 pages of repeated forms"]
fn repeated_forms_keep_invoice_numbers_aligned() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    fixtures(dir.path(), true)?;
    let a = Document::open(dir.path().join("a.pdf"))?;
    let b = Document::open(dir.path().join("b.pdf"))?;
    let changes = compare(&a, &b)?;
    assert_eq!(changes.len(), 100);
    for c in changes {
        match (c.before, c.after) {
            (None, Some(24)) => assert_eq!(c.added, ["Invoice", "ID-999", "100"]),
            (Some(73), None) => assert_eq!(c.removed, ["Invoice", "ID-74", "100"]),
            (Some(i), Some(j)) => {
                assert_ne!(i, 49);
                assert_eq!(j, i + usize::from((24..73).contains(&i)));
                assert_eq!(c.removed, ["100"]);
                assert_eq!(c.added, ["150"]);
            }
            _ => panic!("unexpected alignment: {c:?}"),
        }
    }
    Ok(())
}
