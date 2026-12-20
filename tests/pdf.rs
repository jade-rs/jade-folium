use anyhow::Result;
use folium::pdf::{Document, Review, page_image, save, thumbnails};
use std::{path::Path, process::Command};

fn sample(dir: &Path) -> Result<Document> {
    let path = dir.join("sample.pdf");
    assert!(
        Command::new("swift")
            .arg("examples/sample.swift")
            .arg(&path)
            .status()?
            .success()
    );
    Document::open(path)
}

#[test]
#[ignore = "requires ocr/setup.sh"]
fn ocr_sample() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let doc = sample(dir.path())?;
    let scan = dir.path().join("scan.pdf");
    save(&doc.source, &scan, &[0])?;
    let scan = Document::open(scan)?;
    assert!(scan.index.texts[0].is_empty());
    let text = folium::layout::plain_text(
        &folium::ocr::Ocr::default()
            .recognize(&page_image(&scan.source, 0)?, scan.index.sizes[0])?,
    );
    assert!(text.contains("業務委託契約書") && text.contains("120,000"));
    assert!(!text.contains("contact"));
    Ok(())
}

#[test]
#[ignore = "requires extraction/setup.sh"]
fn extract_japanese_fields_from_pdf() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let doc = sample(dir.path())?;
    let fields = folium::extract::Extractor::default().extract(&doc.index.texts)?;
    let names: Vec<_> = fields.iter().map(|f| (f.page, f.field.as_str())).collect();
    assert_eq!(
        names,
        [
            (0, "会社名"),
            (0, "契約締結日"),
            (0, "契約金額"),
            (1, "支払期限")
        ]
    );
    assert_eq!(fields[0].value, "株式会社青葉");
    assert_eq!(fields[2].value.replace(' ', ""), "120,000円");
    Ok(())
}

#[test]
fn redact_one_address_and_preserve_the_original() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let doc = sample(dir.path())?;
    let path = doc.path.clone();
    assert_eq!(doc.index.pages, 2);
    let thumbs = thumbnails(&doc.source)?;
    assert_eq!(thumbs.len(), 2);
    assert!(thumbs.iter().all(|png| png.starts_with(b"\x89PNG")));
    assert_ne!(thumbs[0], thumbs[1]);
    assert_eq!(doc.index.hits[0].text, "contact@example.com");
    assert_eq!(doc.index.hits[1].page, 1);
    let mut review = Review::new(doc.index.hits.len());
    review.toggle(0);
    let ids = review.export().unwrap();
    assert!(save(&doc.source, &path, &ids).is_err());
    assert_eq!(std::fs::read(&path)?, *doc.source);
    let copy = dir.path().join("copy.pdf");
    assert!(save(&doc.source, &copy, &[]).is_err());
    assert!(!copy.exists());
    save(&doc.source, &copy, &ids)?;
    let result = Document::open(copy)?;
    assert_eq!(result.index.pages, 2);
    assert!(result.index.texts.iter().all(String::is_empty));
    for (page, y) in [330, 210].into_iter().enumerate() {
        let number = (page + 1).to_string();
        let crop = Command::new("pdftoppm")
            .args([
                "-f",
                &number,
                "-l",
                &number,
                "-r",
                "72",
                "-x",
                "52",
                "-y",
                &y.to_string(),
                "-W",
                "125",
                "-H",
                "8",
                "-gray",
            ])
            .arg(&result.path)
            .output()?;
        assert!(crop.status.success());
        let pixels = crop.stdout.last_chunk::<1000>().unwrap();
        let dark = pixels.iter().filter(|&&v| v < 100).count();
        if page == 0 {
            assert_eq!(dark, 1000)
        } else {
            assert!((1..500).contains(&dark))
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires translation/setup.sh and ocr/setup.sh"]
fn resume_translation_and_export_scans() -> Result<()> {
    use folium::{Book, Language::English, Operation};
    let dir = tempfile::tempdir()?;
    let original = sample(dir.path())?;
    let output = dir.path().join("translated.pdf");
    let mut book = Book::open(&original.path)?;
    assert!(
        book.run(Operation::Translate(English), 0..2, |i| i == 0)
            .is_err()
    );
    assert_eq!(book.translated_count(English), 1);
    assert!(book.save_translation(&output, English).is_err());
    assert!(!output.exists());
    book.translate_all(English)?;
    assert!(book.pages().iter().all(|p| !p.has_ocr()));
    book.save_translation(&output, English)?;
    let result = Document::open(&output)?;
    assert_eq!(original.index.sizes, result.index.sizes);
    assert!(result.index.texts[0].contains("120,000"));
    assert!(result.index.texts[1].contains("billing@example.com"));
    assert!(!result.index.texts[0].contains("契約"));
    assert!(book.save_translation(&original.path, English).is_err());
    assert_eq!(std::fs::read(&original.path)?, *original.source);
    book.ocr_all()?;
    assert_eq!(book.translated_count(English), 0);
    assert!(book.pages().iter().all(|p| p.uses_ocr()));
    let scan = dir.path().join("scan.pdf");
    save(&original.source, &scan, &[0])?;
    let mut scanned = Book::open(scan)?;
    scanned.translate_all(English)?;
    assert!(scanned.pages().iter().all(|p| p.uses_ocr()));
    let exported = dir.path().join("scan-translated.pdf");
    scanned.save_translation(&exported, English)?;
    let result = Document::open(exported)?;
    assert_eq!(result.index.sizes, original.index.sizes);
    assert!(result.index.texts[0].contains("120,000"));
    assert!(!result.index.texts[0].contains("contact"));
    assert!(result.index.texts[1].contains("2027"));
    Ok(())
}
