//! Operations used by the multi-document queue. Process a single file at a time.
use crate::{
    Book, Language,
    batch::{Outcome, Task},
};
use anyhow::{Context, Result, ensure};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

/// Output names are stable across resume and distinct even for equal basenames.
pub fn output_name(input: &Path, task: Task, index: usize) -> Option<PathBuf> {
    let suffix = match task {
        Task::Inspect => return None,
        Task::Ocr => "ocr.txt",
        Task::English => "en.pdf",
        Task::Japanese => "ja.pdf",
        Task::EnglishCompact => "en-compact.pdf",
        Task::JapaneseCompact => "ja-compact.pdf",
    };
    let mut name = std::ffi::OsString::from(format!("{:03}-", index + 1));
    name.push(input.file_stem().unwrap_or_default());
    name.push("-");
    name.push(suffix);
    Some(name.into())
}

/// Inspect native PDF content, export OCR text or save a translated copy. Never overwrite.
pub fn process_file(
    input: &Path,
    task: Task,
    index: usize,
    directory: Option<&Path>,
) -> Result<Outcome> {
    process_book(Book::open(input)?, task, index, directory)
}

/// Process an authorized document snapshot without reopening its source path.
pub fn process_book(
    book: Book,
    task: Task,
    index: usize,
    directory: Option<&Path>,
) -> Result<Outcome> {
    let source_len = book.document().source.len();
    let result = process_snapshot(book, task, index, directory);
    release_batch_memory(source_len);
    result
}

/// After dropping a large batch document, ask Darwin to return cached free
/// allocations. This is a process-wide hint and does not affect live objects.
/// Callers of process_book and process_file already get this automatically.
pub fn release_batch_memory(source_len: usize) {
    #[cfg(target_os = "macos")]
    if source_len >= 10 * 1024 * 1024 {
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        // SAFETY: Darwin defines null as all zones and zero as maximum relief.
        unsafe {
            malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = source_len;
}

fn process_snapshot(
    mut book: Book,
    task: Task,
    index: usize,
    directory: Option<&Path>,
) -> Result<Outcome> {
    let input = &book.document().path;
    let pages = book.pages().len();
    let Some(name) = output_name(input, task, index) else {
        let pdf = &book.document().index;
        return Ok(Outcome::Inspected {
            pages,
            emails: pdf.hits.len(),
            empty_pages: pdf
                .texts
                .iter()
                .filter(|text| text.trim().is_empty())
                .count(),
        });
    };
    let dir = directory.context("出力先を選択してください")?;
    let path = dir.join(name);
    ensure!(!path.try_exists()?, "同名の出力ファイルがあります");
    if task == Task::Ocr {
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        book.ocr_all()?;
        let mut lines = 0;
        for (i, page) in book.pages().iter().enumerate() {
            if i != 0 {
                file.write_all(b"\x0c\n")?;
            }
            for line in page.ocr_lines().unwrap_or_default() {
                writeln!(file, "{}", line.text)?;
                lines += 1;
            }
        }
        file.persist_noclobber(&path)
            .context("OCR 結果を保存できません")?;
        Ok(Outcome::Recognized { pages, lines })
    } else {
        book.set_translation_model(if task.is_compact() {
            crate::TranslationModel::Compact
        } else {
            crate::TranslationModel::Standard
        });
        let lang = if task.with_compact(false) == Task::English {
            Language::English
        } else {
            Language::Japanese
        };
        book.translate_all(lang)?;
        ensure!(
            book.pages()
                .iter()
                .any(|p| p.translation(lang).is_some_and(|s| !s.is_empty())),
            "翻訳できる文字がありません"
        );
        book.save_translation(path, lang)?;
        Ok(Outcome::Translated { pages })
    }
}
