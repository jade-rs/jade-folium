#![cfg(target_os = "macos")]
use folium::{
    Book,
    layout::Line,
    pdf::{self, Document},
};
use serde_json::json;
use std::process::Command;

#[test]
#[ignore = "requires NDLOCR-Lite v2"]
fn search_in_scans() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("layout.pdf");
    assert!(
        Command::new("swift")
            .arg("examples/scan-layout.swift")
            .arg(&input)
            .status()?
            .success()
    );
    let mut book = Book::open(input)?;
    assert!(
        book.document()
            .index
            .texts
            .iter()
            .all(|t| t.trim().is_empty())
    );
    book.ocr_all()?;
    let (mut expected, mut actual) = (vec![], vec![]);
    for step in tenkei::read_trace(include_str!("../specs/scan_layout.itf.json")).unwrap() {
        let page = step.command["page"].as_u64().unwrap() as usize;
        let hits: Vec<_> = book
            .find(step.command["query"].as_str().unwrap())
            .into_iter()
            .filter(|h| h.page + 1 == page)
            .collect();
        let column = hits.first().map(|h| {
            let x = h.bounds[0][0];
            let centers = match page {
                1 => &[60.0][..],
                2 => &[330., 400., 470.],
                _ => &[76., 238., 400.],
            };
            centers
                .iter()
                .position(|v| (x - v).abs() < 8.)
                .map(|i| i + 1)
        });
        let vertical = hits.first().map(|h| h.bounds[1][1] > h.bounds[1][0]);
        actual.push(json!({"hits":hits.len(), "column": column, "vertical":vertical}));
        expected.push(step.expected);
    }
    tenkei::compare("scan.layout", &expected, &actual).unwrap();
    // Verify all three values in every ruled row independently of OCR reading order.
    for i in 1..=12 {
        for value in [
            format!("AB-{}", 2000 + i),
            format!("2027年{i}月"),
            format!("{},000", 100 + i),
        ] {
            let hits: Vec<_> = book
                .find(&value)
                .into_iter()
                .filter(|h| h.page == 2)
                .collect();
            assert_eq!(hits.len(), 1, "{value}");
            assert!((hits[0].bounds[0][1] - (668 - 44 * i) as f32).abs() < 8.);
        }
    }
    let hits = book.find("株式会社青葉");
    let masked = dir.path().join("masked.pdf");
    pdf::save_masks(&book.document().source, &masked, &hits)?;
    let mut copy = Book::open(masked)?;
    copy.run(folium::Operation::Ocr, 1..2, |_| true)?;
    assert!(copy.find("青葉").is_empty());
    assert_eq!(copy.find("契約期間").len(), 1);
    Ok(())
}

#[test]
fn tall_translation_is_readable_and_selectable() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("input.pdf");
    assert!(
        Command::new("swift")
            .arg("examples/sample.swift")
            .arg(&input)
            .status()?
            .success()
    );
    let original = Document::open(input)?;
    let lines = [Line {
        text: "Service agreement".into(),
        bounds: [[470., 330.], [20., 169.]],
    }];
    let bytes = pdf::translated_pdf(&original.source, &[&lines, &[]])?;
    let doc = Document::from_bytes(dir.path().join("translated.pdf"), bytes)?;
    assert_eq!(doc.index.sizes, original.index.sizes);
    let mut lines = doc.index.lines[0].iter();
    let line = lines.find(|line| line.text == "Service agreement").unwrap();
    assert!(line.bounds[1][1] > 100., "{line:?}");
    assert!(line.bounds[1][0] <= 22., "{line:?}");
    Ok(())
}

#[test]
#[ignore = "requires NDLOCR-Lite v2 and compact Hy-MT3"]
fn translate_scanned_layouts() -> anyhow::Result<()> {
    use folium::{Language::English, TranslationModel::Compact};
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("layout.pdf");
    assert!(
        Command::new("swift")
            .arg("examples/scan-layout.swift")
            .arg(&input)
            .status()?
            .success()
    );
    let mut book = Book::open(input)?;
    book.set_translation_model(Compact);
    book.translate_all(English)?;
    let company = book
        .source_lines(1)
        .unwrap()
        .iter()
        .position(|l| l.text.contains("株式会社青葉"))
        .unwrap();
    book.correct_translation(1, English, company, "Aoba Corporation")?;
    let out = dir.path().join("translated.pdf");
    book.save_translation(&out, English)?;
    let result = Document::open(&out)?;
    assert_eq!(result.index.sizes, book.document().index.sizes);
    assert!(result.index.texts[0].contains("120,000"));
    assert!(result.index.texts[0].contains("2027"));
    assert!(result.index.texts[1].contains("Aoba Corporation"));
    for x in [330., 400., 470.] {
        assert!(result.index.lines[1].iter().any(|line| {
            (line.bounds[0][0] - x).abs() < 10.
                && line.bounds[1][1] > 60.
                && line.text.chars().any(|c| c.is_ascii_alphabetic())
        }));
    }
    for i in 1..=12 {
        assert!(result.index.texts[2].contains(&format!("AB-{}", 2000 + i)));
        assert!(result.index.texts[2].contains(&format!("{},000", 100 + i)));
    }
    Ok(())
}
