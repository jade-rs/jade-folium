//! Run via scripts/scan-memory.py on macOS.
use anyhow::{Result, ensure};
use folium::{Book, Language::English, pdf::Document};
use std::path::PathBuf;

fn main() -> Result<()> {
    let inputs = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    ensure!(inputs.len() >= 2);
    let dir = tempfile::tempdir()?;
    for (i, path) in inputs.iter().enumerate() {
        let mut book = Book::open(path)?;
        ensure!(book.document().source.len() > 10 * 1024 * 1024);
        ensure!(
            book.pages().len() == 2
                && book
                    .document()
                    .index
                    .texts
                    .iter()
                    .all(|t| t.trim().is_empty())
        );
        println!("{} OCR", i + 1);
        book.ocr_all()?;
        for (p, marker) in ["120,000", "2027"].iter().enumerate() {
            let source = book.text(p).unwrap();
            println!("page {} {source}", p + 1);
            ensure!(source.contains(marker) && !source.is_ascii());
        }
        println!("{} translation", i + 1);
        book.translate_all(English)?;
        let out = dir.path().join(format!("{i}.pdf"));
        book.save_translation(&out, English)?;
        let result = Document::open(out)?;
        ensure!(result.index.sizes == book.document().index.sizes);
        for (p, marker) in ["120,000", "2027"].iter().enumerate() {
            let text = &result.index.texts[p];
            println!("page {} {text}", p + 1);
            ensure!(
                text.contains(marker)
                    && text.chars().filter(char::is_ascii_alphabetic).count() >= 4
            );
            let original = book.pages()[p].ocr_lines().unwrap();
            let translated = book.pages()[p].translated_lines(English).unwrap();
            ensure!(
                original
                    .iter()
                    .map(|l| l.bounds)
                    .eq(translated.iter().map(|l| l.bounds))
            );
        }
        println!("{} verified", i + 1);
    }
    Ok(())
}
