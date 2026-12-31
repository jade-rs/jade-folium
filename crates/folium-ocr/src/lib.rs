//! Offline Japanese line recognition using NDLOCR-Lite v2.
use anyhow::{Context, Result, ensure};
use folium_layout::Line;
use serde::Deserialize;
use std::{
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Child, ExitStatus, Stdio},
    time::{Duration, Instant},
};

#[derive(Deserialize)]
struct Trace {
    width: u32,
    height: u32,
    body: String,
    stages: Stages,
}

#[derive(Deserialize)]
struct Stages {
    reading_order: Vec<OcrLine>,
}

#[derive(Deserialize)]
struct OcrLine {
    text: String,
    bbox: [u32; 4],
}

pub struct Ocr {
    runtime: PathBuf,
    timeout: Duration,
}

impl Default for Ocr {
    fn default() -> Self {
        if option_env!("FOLIUM_DISTRIBUTION").is_some() {
            return Self::new(folium_paths::shared().join("ocr/runtime"));
        }
        Self::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ocr/runtime"))
    }
}

impl Ocr {
    /// Use a runtime directory containing release/ndlocr-lite-rs and models/.
    pub fn new(runtime: impl Into<PathBuf>) -> Self {
        Self {
            runtime: runtime.into(),
            timeout: Duration::from_secs(300),
        }
    }

    /// Set the time budget for each page. Defaults to five minutes.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Return lines in reading order, scaled to the requested PDF page size in points.
    pub fn recognize(&self, png: &[u8], size: [f32; 2]) -> Result<Vec<Line>> {
        ensure!(
            size.iter().all(|v| v.is_finite() && *v > 0.),
            "ページサイズが不正です"
        );
        let runtime = std::path::absolute(&self.runtime)?;
        let mut page = tempfile::Builder::new().suffix(".png").tempfile()?;
        page.write_all(png)?;
        let trace = tempfile::NamedTempFile::new()?;

        // NDLOCR resolves the model set relative to its working directory.
        // The OCR result is in the trace. Avoid waiting on pipe EOF from
        // descendants or blocking on a full stderr buffer during inference.
        let mut errors = tempfile::tempfile()?;
        let child = folium_paths::isolated(runtime.join("release/ndlocr-lite-rs"))
            .current_dir(runtime)
            .args(["recognize-page", "--model-set", "v2", "--image"])
            .arg(page.path())
            // Structural rules merge or remove lines after NDLOCR records their boxes.
            .args(["--structure-rules", "false", "--trace-json"])
            .arg(trace.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(errors.try_clone()?)
            .spawn()
            .context("OCR を起動できません。ocr/setup.sh を実行してください")?;
        let status = wait_for_page(child, self.timeout)?;
        if !status.success() {
            errors.rewind()?;
            let mut detail = Vec::new();
            errors.take(4096).read_to_end(&mut detail)?;
            anyhow::bail!(
                "OCR に失敗しました（{status}）。{}",
                String::from_utf8_lossy(&detail).trim()
            );
        }
        let trace: Trace =
            serde_json::from_reader(trace.as_file()).context("OCR の行情報を読み取れません")?;
        trace.lines(size)
    }
}

fn wait_for_page(mut child: Child, timeout: Duration) -> Result<ExitStatus> {
    let start = Instant::now();
    let failure = loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Err(err) => break anyhow::Error::from(err),
            Ok(None) if start.elapsed() >= timeout => {
                break anyhow::anyhow!(
                    "OCR が制限時間（{} 秒）を超えました。",
                    timeout.as_secs_f64()
                );
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
        }
    };
    let _ = child.kill();
    child.wait().context("OCR プロセスの回収に失敗しました")?;
    Err(failure)
}

impl Trace {
    fn lines(self, size: [f32; 2]) -> Result<Vec<Line>> {
        let lines = self.stages.reading_order;
        ensure!(
            self.body
                .lines()
                .eq(lines.iter().map(|line| line.text.as_str())),
            "OCR の本文と行位置が一致しません"
        );
        ensure!(
            self.width > 0 && self.height > 0,
            "OCR の画像サイズが不正です"
        );
        let sx = size[0] / self.width as f32;
        let sy = size[1] / self.height as f32;
        lines
            .into_iter()
            .map(|OcrLine { text, bbox }| {
                let [left, top, right, bottom] = bbox;
                ensure!(
                    left < right && right <= self.width && top < bottom && bottom <= self.height,
                    "OCR の行位置が不正です"
                );
                Ok(Line {
                    text,
                    bounds: [
                        [left as f32 * sx, (self.height - bottom) as f32 * sy],
                        [(right - left) as f32 * sx, (bottom - top) as f32 * sy],
                    ],
                })
            })
            .collect()
    }
}

#[test]
fn reading_order_keeps_each_line_with_its_pdf_bounds() {
    let trace = || {
        serde_json::from_str::<Trace>(
            r#"{"width":200,"height":300,"body":"右\n左","stages":{"reading_order":[
            {"text":"右","bbox":[150,15,170,75]},
            {"text":"左","bbox":[20,30,40,120]}
        ]}}"#,
        )
        .unwrap()
    };
    let size = [100., 100.];
    let lines = trace().lines(size).unwrap();
    assert_eq!(lines[0].text, "右");
    assert_eq!(lines[0].bounds, [[75., 75.], [10., 20.]]);
    assert_eq!(lines[1].text, "左");
    assert_eq!(lines[1].bounds, [[10., 60.], [10., 30.]]);

    let mut mismatched = trace();
    mismatched.body = "左\n右".into();
    assert!(mismatched.lines(size).is_err());
}

#[cfg(unix)]
#[test]
fn expired_page_is_reaped_before_next_page() -> Result<()> {
    let ocr = Ocr::new(".").with_timeout(Duration::from_millis(50));
    let child = std::process::Command::new("/bin/sleep").arg("10").spawn()?;
    let pid = child.id();
    let err = wait_for_page(child, ocr.timeout).unwrap_err();
    assert!(err.to_string().contains("制限時間"));
    // SAFETY: only query the specific test child, without a status pointer.
    let result = unsafe { libc::waitpid(pid as libc::pid_t, std::ptr::null_mut(), libc::WNOHANG) };
    let error = std::io::Error::last_os_error();
    assert_eq!(result, -1);
    assert_eq!(error.raw_os_error(), Some(libc::ECHILD));
    let next = std::process::Command::new("/usr/bin/true").spawn()?;
    assert!(wait_for_page(next, Duration::from_secs(5))?.success());
    Ok(())
}
