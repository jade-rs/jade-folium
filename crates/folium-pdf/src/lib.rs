//! Native PDF inspection, rendering, redaction and translated PDF export on macOS.
use anyhow::{Context, Result, ensure};
mod review;
use folium_layout::Line;
pub use review::Review;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
pub struct Hit {
    pub page: usize,
    #[serde(skip_serializing)]
    pub text: String,
    pub bounds: [[f32; 2]; 2],
}
#[derive(Deserialize)]
pub struct Index {
    pub pages: usize,
    pub sizes: Vec<[f32; 2]>,
    pub texts: Vec<String>,
    pub lines: Vec<Vec<Line>>,
    pub hits: Vec<Hit>,
}
pub struct Document {
    pub path: PathBuf,
    pub index: Index,
    pub source: Arc<Vec<u8>>,
}

fn run(bytes: &[u8], args: &[&str]) -> Result<Vec<u8>> {
    run_parts(&[bytes], args)
}

fn run_parts(parts: &[&[u8]], args: &[&str]) -> Result<Vec<u8>> {
    let helper = if option_env!("FOLIUM_DISTRIBUTION").is_some() {
        std::env::current_exe()?.with_file_name("folium-pdf")
    } else {
        PathBuf::from(env!("PDF_HELPER"))
    };
    let mut child = Command::new(helper)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let sent = {
        let mut stdin = child
            .stdin
            .take()
            .context("PDF ヘルパーの入力がありません")?;
        parts.iter().try_for_each(|part| stdin.write_all(part))
    };
    let output = child.wait_with_output()?;
    ensure!(
        output.status.success(),
        "処理に失敗しました。{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    sent?;
    Ok(output.stdout)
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
        let index: Index = serde_json::from_slice(&run(&bytes, &["inspect"])?)?;
        Ok(Self {
            path,
            index,
            source: Arc::new(bytes),
        })
    }
}
pub fn page_image(bytes: &[u8], page: usize) -> Result<Vec<u8>> {
    run(bytes, &["image", &page.to_string()])
}
pub fn thumbnails(bytes: &[u8]) -> Result<Vec<Vec<u8>>> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let pages: Vec<String> = serde_json::from_slice(&run(bytes, &["thumbnails"])?)?;
    pages
        .iter()
        .map(|data| Ok(STANDARD.decode(data)?))
        .collect()
}
fn selection(ids: &[usize]) -> String {
    ids.iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(",")
}
pub fn save(bytes: &[u8], path: &Path, ids: &[usize]) -> Result<()> {
    ensure!(!ids.is_empty(), "墨消しする候補を選択してください");
    write_new(path, &run(bytes, &["export", &selection(ids)])?)
}

pub fn translated_pdf(bytes: &[u8], pages: &[&[Line]]) -> Result<Vec<u8>> {
    with_layout(bytes, pages, "translate")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inspection {
    pub pages: usize,
    pub masks: usize,
}

/// Rasterize selected PDF rectangles and inspect the rendered result before writing a new file.
pub fn save_masks(bytes: &[u8], path: &Path, hits: &[Hit]) -> Result<Inspection> {
    Ok(save_with_report(bytes, path, hits)?.inspection)
}

/// Receipt for a successfully inspected export. Only the output digest and counts are retained.
#[derive(Clone, Debug)]
pub struct RemovalReport {
    inspection: Inspection,
    sha256: String,
    masks_by_page: Vec<usize>,
}

impl RemovalReport {
    pub fn inspection(&self) -> &Inspection {
        &self.inspection
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let report = serde_json::json!({
            "version": 1,
            "kind": "folium.removal",
            "output_sha256": self.sha256,
            "pages": self.inspection.pages,
            "masks": self.inspection.masks,
            "masks_by_page": self.masks_by_page,
            "checks": {
                "page_dimensions_preserved": true,
                "text_layer_absent": true,
                "annotations_absent": true,
                "selected_regions_black": true
            },
            "missed_content_assessed": false
        });
        persist_new(path, &serde_json::to_vec_pretty(&report)?, "json")
    }
}

/// Return a report tied to the exact PDF bytes inspected and persisted.
pub fn save_with_report(bytes: &[u8], path: &Path, hits: &[Hit]) -> Result<RemovalReport> {
    let output = with_layout(bytes, hits, "mask")?;
    let (header, pdf) = output.split_at_checked(8).context("検査結果がありません")?;
    let pages = usize::try_from(u64::from_be_bytes(header.try_into()?))?;
    ensure!(
        pages > 0 && pdf.starts_with(b"%PDF-"),
        "PDF の生成に失敗しました"
    );
    let mut masks_by_page = vec![0; pages];
    for hit in hits {
        *masks_by_page
            .get_mut(hit.page)
            .context("検査のページ数が不正です")? += 1;
    }
    let sha256 = format!("{:x}", Sha256::digest(pdf));
    write_new(path, pdf)?;
    Ok(RemovalReport {
        inspection: Inspection {
            pages,
            masks: hits.len(),
        },
        sha256,
        masks_by_page,
    })
}

/// Check for text and annotations on all pages and black pixels at every supplied mask.
/// This cannot detect missed regions or prove that arbitrary input lacks hidden objects.
pub fn inspect_masks(output: &[u8], hits: &[Hit]) -> Result<Inspection> {
    let pages = serde_json::from_slice(&with_layout(output, hits, "verify")?)?;
    Ok(Inspection {
        pages,
        masks: hits.len(),
    })
}

fn with_layout<T: serde::Serialize>(bytes: &[u8], layout: &[T], action: &str) -> Result<Vec<u8>> {
    let json = serde_json::to_vec(layout)?;
    let length = (json.len() as u64).to_be_bytes();
    run_parts(&[&length, &json, bytes], &[action])
}

pub fn write_new(path: &Path, output: &[u8]) -> Result<()> {
    persist_new(path, output, "pdf")
}

fn persist_new(path: &Path, output: &[u8], extension: &str) -> Result<()> {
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
