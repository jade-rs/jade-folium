#![cfg(target_os = "macos")]
use folium::{
    compare::{compare, compare_with_ocr},
    ocr::Ocr,
    pdf::{Document, save},
};
use serde_json::json;
use std::{fs, path::Path, process::Command};

fn scan(dir: &Path, name: &str) -> anyhow::Result<Document> {
    let input = dir.join(format!("{name}.pdf"));
    assert!(
        Command::new("swift")
            .arg(format!("examples/{name}.swift"))
            .arg(&input)
            .status()?
            .success()
    );
    let output = dir.join(format!("{name}-scan.pdf"));
    save(&fs::read(input)?, &output, &[0])?;
    let doc = Document::open(output)?;
    assert!(doc.index.texts.iter().all(|text| text.trim().is_empty()));
    Ok(doc)
}

#[test]
#[ignore = "requires NDLOCR-Lite v2 runtime and models"]
fn compare_scanned_revision() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let before = scan(dir.path(), "sample")?;
    let after = scan(dir.path(), "revision")?;
    assert!(compare_with_ocr(&before, &after, &Ocr::new(dir.path())).is_err());
    let mut actual = vec![];
    let mut expected = vec![];
    for step in tenkei::read_trace(include_str!("../specs/compare_scan.itf.json")).unwrap() {
        let changes = if step.command["ocr"].as_bool().unwrap() {
            compare_with_ocr(&before, &after, &Ocr::default())?
        } else {
            compare(&before, &after)?
        };
        assert_eq!(changes.len(), 2);
        actual.push(json!({
            "oldPages":changes.iter().map(|c|c.before.map_or(0,|i|i+1)).collect::<Vec<_>>(),
            "newPages":changes.iter().map(|c|c.after.map_or(0,|i|i+1)).collect::<Vec<_>>(),
            "oldPrice":changes[0].removed.join("").contains("120,000"),
            "newPrice":changes[0].added.join("").contains("150,000"),
            "newClause":changes[1].added.join("").contains("追加条項"),
        }));
        expected.push(step.expected);
    }
    tenkei::compare("compare.scans", &expected, &actual).unwrap();
    Ok(())
}
