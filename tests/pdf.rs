#![cfg(target_os = "macos")]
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
    assert_eq!(result.index.hits, doc.index.hits[1..]);
    assert!(result.index.texts[0].contains("120,000"));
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

#[test]
#[ignore = "requires extraction/setup.sh and ocr/setup.sh"]
fn inspect_ruri_and_ocr_redactions() -> Result<()> {
    use folium::{
        Book, Redactions,
        pdf::{inspect_masks, save_masks},
    };
    let dir = tempfile::tempdir()?;
    let doc = sample(dir.path())?;
    let book = Book::open(&doc.path)?;
    let mut review = Redactions::new(&book);
    review.select(book.mark_words("@example.com")?);
    assert_eq!(review.selected_count(), 2);
    let suggestions = book.suggest_redactions()?;
    review.add(suggestions.clone());
    assert_eq!(review.add(suggestions), 0);
    assert_eq!(review.selected_count(), 2);
    review.select(book.mark_words("株式会社青葉")?);
    let selected = review.export().unwrap();
    let copy = dir.path().join("private.pdf");
    let report = save_masks(&doc.source, &copy, &selected)?;
    assert_eq!(report.pages, 2);
    assert_eq!(report.masks, selected.len());
    let mut scan = Book::open(copy)?;
    assert_eq!(inspect_masks(&scan.document().source, &selected)?, report);
    assert!(scan.find("契約").is_empty());
    scan.ocr_all()?;
    assert!(scan.find("青葉").is_empty());
    assert!(scan.find("billing").is_empty());
    assert_eq!(scan.find("120,000").len(), 1);
    let mut review = Redactions::new(&scan);
    review.select(scan.suggest_redactions()?);
    assert!(review.marks().iter().any(|m| m.text.contains("120,000")));
    let suggestions = review.export().unwrap();
    let copy = dir.path().join("second.pdf");
    save_masks(&scan.document().source, &copy, &suggestions)?;
    assert_eq!(
        inspect_masks(&std::fs::read(copy)?, &suggestions)?.masks,
        suggestions.len()
    );
    Ok(())
}

#[test]
fn choose_marks_by_kind_word_and_area() -> Result<()> {
    use folium::{Book, Group, Redactions, pdf::Kind};
    let dir = tempfile::tempdir()?;
    let book = Book::open(sample(dir.path())?.path)?;
    let mut review = Redactions::new(&book);
    assert!(review.export().is_none());

    let email = Group::Kind(Kind::Email);
    let count = |review: &Redactions, group| {
        let groups = review.groups();
        groups
            .iter()
            .find(|g| g.0 == group)
            .map_or(0, |g| g.1.len())
    };
    assert_eq!(count(&review, email), 2);
    review.toggle_group(email);
    assert_eq!(review.selected_count(), 2);

    // A searched word that is already a candidate is selected and not listed again.
    let address = review
        .marks()
        .iter()
        .find(|m| m.group == email)
        .unwrap()
        .text
        .clone();
    review.toggle_group(email);
    review.select(book.mark_words(&address)?);
    assert_eq!(
        (review.selected_count(), count(&review, Group::Words)),
        (1, 0)
    );

    // Half a word drawn over still removes all of its characters.
    let [[left, bottom], [width, height]] = review.export().unwrap()[0].bounds;
    let page = review.export().unwrap()[0].page;
    let drawn = book.mark_area(
        page,
        [
            [left + 1., bottom + height * 0.4],
            [width - 2., height * 0.2],
        ],
    )?;
    assert!(drawn.areas[0][1][1] >= height * 0.7);

    let copy = dir.path().join("copy.pdf");
    folium::pdf::save_masks(&book.document().source, &copy, &review.export().unwrap())?;
    let copy = Book::open(copy)?;
    assert!(copy.mark_words(&address)?.is_empty());
    assert!(!copy.mark_words("120,000")?.is_empty());
    Ok(())
}
