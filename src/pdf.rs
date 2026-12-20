use anyhow::{Context, Result, ensure};
use jade_folium::Review;
use serde::Deserialize;
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
};

#[derive(Deserialize)]
pub struct Hit {
    pub page: usize,
    pub text: String,
    pub bounds: [[f32; 2]; 2],
}
#[derive(Deserialize)]
pub struct Index {
    pub pages: usize,
    pub sizes: Vec<[f32; 2]>,
    pub texts: Vec<String>,
    pub hits: Vec<Hit>,
}
pub struct Document {
    pub path: PathBuf,
    pub index: Index,
    pub review: Review,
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
    pub fn open(path: PathBuf) -> Result<Self> {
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
            review: Review::new(index.hits.len()),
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
    ensure!(
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf")),
        "拡張子を .pdf にしてください"
    );
    let output = run(bytes, &["export", &selection(ids)])?;
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    tmp.write_all(&output)?;
    tmp.persist_noclobber(path)
        .context("新しいファイル名で保存してください")?;
    Ok(())
}

#[derive(Deserialize)]
pub struct Field {
    pub page: usize,
    pub field: String,
    pub value: String,
    pub evidence: String,
}
pub fn extract(texts: &[String]) -> Result<Vec<Field>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("extraction");
    let mut cmd = Command::new(root.join(".venv/bin/python"));
    cmd.arg("-I").arg(root.join("extract.py"));
    let out = process(&mut cmd, &serde_json::to_vec(texts)?)
        .context("Ruri を起動できません。抽出環境を確認してください")?;
    let fields: Vec<Field> = serde_json::from_slice(&out)?;
    for f in &fields {
        ensure!(
            texts
                .get(f.page)
                .is_some_and(|text| text.contains(&f.evidence))
                && !f.value.is_empty()
                && f.evidence.contains(&f.value),
            "抽出結果を原文と照合できませんでした"
        );
    }
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let text = crate::ocr::recognize(&page_image(&scan.source, 0)?)?;
        assert!(text.contains("業務委託契約書") && text.contains("120,000"));
        assert!(!text.contains("contact"));
        Ok(())
    }

    #[test]
    #[ignore = "requires extraction/setup.sh"]
    fn extract_japanese_fields_from_pdf() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let doc = sample(dir.path())?;
        let fields = extract(&doc.index.texts)?;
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
        let mut doc = sample(dir.path())?;
        let path = doc.path.clone();
        assert_eq!(doc.index.pages, 2);
        let thumbs = thumbnails(&doc.source)?;
        assert_eq!(thumbs.len(), 2);
        assert!(thumbs.iter().all(|png| png.starts_with(b"\x89PNG")));
        assert_ne!(thumbs[0], thumbs[1]);
        assert_eq!(doc.index.hits[0].text, "contact@example.com");
        assert_eq!(doc.index.hits[1].page, 1);
        doc.review.toggle(0);
        let ids = doc.review.export().unwrap();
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
}
