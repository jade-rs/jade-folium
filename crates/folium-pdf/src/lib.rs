//! Native PDF inspection, rendering, redaction and translated PDF export on macOS.
use anyhow::{Context, Result, ensure};
mod review;
use folium_layout::Line;
pub use review::Review;
use serde::Deserialize;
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
    process(Command::new(env!("PDF_HELPER")).args(args), bytes)
}
fn process(command: &mut Command, bytes: &[u8]) -> Result<Vec<u8>> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let sent = child.stdin.take().unwrap().write_all(bytes);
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
        const LIMIT: u64 = 50 * 1024 * 1024;
        let path = std::path::absolute(path)?;
        let file = File::open(&path)?;
        ensure!(file.metadata()?.is_file(), "PDF ファイルを選択してください");
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= LIMIT,
            "50 MiB 以下の PDF を選択してください"
        );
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

#[derive(Debug, PartialEq, Eq)]
pub struct Inspection {
    pub pages: usize,
    pub masks: usize,
}

/// Rasterize selected PDF rectangles and inspect the rendered result before writing a new file.
pub fn save_masks(bytes: &[u8], path: &Path, hits: &[Hit]) -> Result<Inspection> {
    let output = with_layout(bytes, hits, "mask")?;
    let (header, pdf) = output.split_at_checked(8).context("検査結果がありません")?;
    let pages = usize::try_from(u64::from_be_bytes(header.try_into()?))?;
    ensure!(
        pages > 0 && pdf.starts_with(b"%PDF-"),
        "PDF の生成に失敗しました"
    );
    write_new(path, pdf)?;
    Ok(Inspection {
        pages,
        masks: hits.len(),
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
    let mut input = Vec::with_capacity(8 + json.len() + bytes.len());
    input.extend((json.len() as u64).to_be_bytes());
    input.extend(json);
    input.extend_from_slice(bytes);
    run(&input, &[action])
}

pub fn write_new(path: &Path, output: &[u8]) -> Result<()> {
    ensure!(
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf")),
        "拡張子を .pdf にしてください"
    );

    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    tmp.write_all(output)?;
    tmp.persist_noclobber(path)
        .context("新しいファイル名で保存してください")?;
    Ok(())
}
