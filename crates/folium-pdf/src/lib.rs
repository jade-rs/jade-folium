//! PDF inspection, rendering, redaction and export for files on disk.
use anyhow::{Context, Result, anyhow, ensure};
mod review;
use folium_engine::Pdf;
pub use folium_engine::{
    Audit, Bounds, Candidate, Fill, Finding, Hit, Index, Kind, Leak, Look, Method, fold, kinds_in,
    same_sizes,
};
use folium_layout::Line;
pub use review::Review;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::Arc,
};

pub struct Document {
    pub path: PathBuf,
    pub index: Index,
    /// Words in the text that a redaction usually has to cover.
    pub candidates: Vec<Candidate>,
    pub source: Arc<Vec<u8>>,
}

/// Hostile files can trip an internal check of the PDF engine, which must cost the user this
/// operation and not the application.
pub fn guarded<T>(operation: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(operation))
        .unwrap_or_else(|_| Err(anyhow!("PDF を処理できませんでした")))
}

fn run<T>(bytes: &[u8], operation: impl FnOnce(&Pdf) -> Result<T>) -> Result<T> {
    guarded(|| operation(&Pdf::open(bytes.to_vec())?))
}
impl Document {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = std::path::absolute(path)?;
        let bytes = Self::read_source(File::open(&path)?)?;
        Self::from_bytes(path, bytes)
    }

    const LIMIT: u64 = 50 * 1024 * 1024;

    /// Read one bounded snapshot from an already authorized file handle.
    pub fn read_source(file: File) -> Result<Vec<u8>> {
        let meta = file.metadata()?;
        ensure!(meta.is_file(), "PDF ファイルを選択してください");
        ensure!(
            meta.len() <= Self::LIMIT,
            "50 MiB 以下の PDF を選択してください"
        );
        // Keep the read cap and the post-read check in case the file grows.
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        file.take(Self::LIMIT + 1).read_to_end(&mut bytes)?;
        Self::check_size(&bytes)?;
        Ok(bytes)
    }

    fn check_size(bytes: &[u8]) -> Result<()> {
        ensure!(
            bytes.len() as u64 <= Self::LIMIT,
            "50 MiB 以下の PDF を選択してください"
        );
        Ok(())
    }

    /// The path labels the document. All PDF operations use this snapshot.
    pub fn from_bytes(path: PathBuf, bytes: Vec<u8>) -> Result<Self> {
        Self::check_size(&bytes)?;
        let (index, candidates) = run(&bytes, |pdf| Ok((pdf.index()?, pdf.candidates()?)))?;
        Ok(Self {
            path,
            index,
            candidates,
            source: Arc::new(bytes),
        })
    }
}
pub fn page_count(bytes: &[u8]) -> Result<usize> {
    run(bytes, |pdf| Ok(pdf.sizes().len()))
}
pub fn page_image(bytes: &[u8], page: usize) -> Result<Vec<u8>> {
    run(bytes, |pdf| pdf.page_image(page))
}
/// Compare page `a.1` of the file `a.0` with page `b.1` of the file `b.0`.
pub fn looks_same(a: (&[u8], usize), b: (&[u8], usize)) -> Result<bool> {
    run(a.0, |left| {
        left.looks_like(a.1, &Pdf::open(b.0.to_vec())?, b.1)
    })
}
pub fn thumbnails(bytes: &[u8]) -> Result<Vec<Vec<u8>>> {
    run(bytes, |pdf| {
        (0..pdf.sizes().len())
            .map(|page| pdf.thumbnail(page, 224.))
            .collect()
    })
}

/// Remove the selected email addresses, by their position in `Index::hits`.
pub fn save(bytes: &[u8], path: &Path, ids: &[usize]) -> Result<()> {
    let output = run(bytes, |pdf| {
        let hits = pdf.index()?.hits;
        let selected = ids
            .iter()
            .map(|&id| hits.get(id).cloned().context("選択した候補が無効です"))
            .collect::<Result<Vec<_>>>()?;
        pdf.redact(&selected)
    })?;
    write_new(path, &output.bytes)
}

pub fn translated_pdf(bytes: &[u8], pages: &[&[Line]]) -> Result<Vec<u8>> {
    run(bytes, |pdf| pdf.translate(pages))
}

/// Keep the listed original pages, in the listed order. A page may repeat.
pub fn arranged_pdf(bytes: &[u8], pages: &[usize]) -> Result<Vec<u8>> {
    run(bytes, |pdf| pdf.arrange(pages))
}

/// Add recognized lines as selectable text without changing how the pages look.
pub fn searchable_pdf(bytes: &[u8], pages: &[Option<&[Line]>]) -> Result<Vec<u8>> {
    run(bytes, |pdf| pdf.searchable(pages))
}

pub fn audit(bytes: &[u8]) -> Result<Audit> {
    run(bytes, Pdf::audit)
}

/// For each of the words, the places where it appears.
pub fn find_words(bytes: &[u8], words: &[String]) -> Result<Vec<Vec<Candidate>>> {
    run(bytes, |pdf| pdf.find_each(words))
}

/// The areas as a redaction paints them: grown to hold the characters they cut through.
pub fn cover(bytes: &[u8], hits: &[Hit]) -> Result<Vec<Hit>> {
    run(bytes, |pdf| pdf.cover(hits))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inspection {
    pub pages: usize,
    pub masks: usize,
}

/// Remove what is in the selected rectangles, and inspect the result before writing a new file.
pub fn save_masks(bytes: &[u8], path: &Path, hits: &[Hit]) -> Result<Inspection> {
    Ok(save_with_report(bytes, path, hits, false, &Look::default())?.inspection)
}

/// Receipt for a successfully inspected export. It holds the output's digest, counts and page
/// numbers, and none of the document's text.
#[derive(Clone, Debug)]
pub struct RemovalReport {
    inspection: Inspection,
    sha256: String,
    masks_by_page: Vec<usize>,
    method: Method,
    reason: Option<String>,
    elsewhere: Vec<usize>,
    unseen: Vec<usize>,
    fill: Fill,
    /// How many boxes hold the label, if one was asked for.
    labels: Option<usize>,
}

impl RemovalReport {
    pub fn inspection(&self) -> &Inspection {
        &self.inspection
    }

    /// Whether the text around the areas can still be searched and copied.
    pub fn keeps_text(&self) -> bool {
        self.method == Method::Removed
    }

    /// How many boxes are too small for the label.
    pub fn unlabeled(&self) -> usize {
        let masks = self.inspection.masks;
        self.labels.map_or(0, |labels| masks.saturating_sub(labels))
    }

    /// Why the pages became images although that was not asked for.
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }

    /// Zero-based pages where a removed word can still be read outside the areas.
    pub fn elsewhere(&self) -> &[usize] {
        &self.elsewhere
    }

    /// Zero-based pages with text outside the areas that can be copied but not seen.
    pub fn unseen(&self) -> &[usize] {
        &self.unseen
    }

    /// Counts, page numbers from 1, and the output's digest.
    pub fn to_json(&self) -> serde_json::Value {
        let from_one = |pages: &[usize]| pages.iter().map(|page| page + 1).collect::<Vec<_>>();
        serde_json::json!({
            "version": 2,
            "kind": "folium.removal",
            "output_sha256": self.sha256,
            "method": self.method,
            "reason": self.reason,
            "pages": self.inspection.pages,
            "masks": self.inspection.masks,
            "masks_by_page": self.masks_by_page,
            "fill": self.fill,
            "labels": self.labels,
            "checks": {
                "page_dimensions_preserved": true,
                "selected_regions_without_original_text": true,
                "selected_regions_without_annotations": true,
                "selected_regions_filled": true,
                "properties_and_attachments_removed": true,
                "unselected_text_preserved": self.keeps_text(),
                "text_layer_absent": !self.keeps_text() && self.labels.unwrap_or(0) == 0
            },
            "pages_with_removed_words_elsewhere": from_one(&self.elsewhere),
            "pages_with_unseen_text": from_one(&self.unseen),
            "missed_content_assessed": false
        })
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        persist_new(path, &serde_json::to_vec_pretty(&self.to_json())?, "json")
    }
}

/// Return a report tied to the exact PDF bytes inspected and persisted. `as_images` turns every
/// page into an image, which also drops everything nobody can see.
pub fn save_with_report(
    bytes: &[u8],
    path: &Path,
    hits: &[Hit],
    as_images: bool,
    look: &Look,
) -> Result<RemovalReport> {
    let (pages, done) = run(bytes, |pdf| {
        Ok((pdf.sizes().len(), pdf.redact_with(hits, as_images, look)?))
    })?;
    let mut masks_by_page = vec![0; pages];
    for hit in hits {
        *masks_by_page
            .get_mut(hit.page)
            .context("検査のページ数が不正です")? += 1;
    }
    let sha256 = format!("{:x}", Sha256::digest(&done.bytes));
    write_new(path, &done.bytes)?;
    let mut unseen: Vec<usize> = done.unseen.iter().map(|(page, _)| *page).collect();
    unseen.dedup();
    Ok(RemovalReport {
        inspection: Inspection {
            pages,
            masks: hits.len(),
        },
        sha256,
        masks_by_page,
        method: done.method,
        reason: done.reason,
        elsewhere: done.elsewhere,
        unseen,
        fill: look.fill,
        labels: (!look.label.trim().is_empty()).then_some(done.labels),
    })
}

/// Check that every supplied mask is black and holds no text, not even a label, and no annotation.
/// This cannot detect missed regions or prove that arbitrary input lacks hidden objects.
pub fn inspect_masks(output: &[u8], hits: &[Hit]) -> Result<Inspection> {
    let pages = run(output, |pdf| {
        pdf.verify_redaction(hits)?;
        Ok(pdf.sizes().len())
    })?;
    Ok(Inspection {
        pages,
        masks: hits.len(),
    })
}

pub fn write_new(path: &Path, output: &[u8]) -> Result<()> {
    persist_new(path, output, "pdf")
}

/// Write a file that must not exist yet, complete or not at all.
pub fn persist_new(path: &Path, output: &[u8], extension: &str) -> Result<()> {
    ensure!(
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(extension)),
        "拡張子を .{extension} にしてください"
    );

    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    tmp.write_all(output)?;
    tmp.persist_noclobber(path)
        .context("新しいファイル名で保存してください")?;
    Ok(())
}
