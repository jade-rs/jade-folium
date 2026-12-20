use anyhow::{Context, Result, ensure};
use std::{io::Write, path::Path, process::Command};

pub fn recognize(png: &[u8]) -> Result<String> {
    let runtime = Path::new(env!("CARGO_MANIFEST_DIR")).join("ocr/runtime");
    let mut page = tempfile::Builder::new().suffix(".png").tempfile()?;
    page.write_all(png)?;

    // NDLOCR resolves the model set relative to its working directory.
    let output = Command::new(runtime.join("release/ndlocr-lite-rs"))
        .current_dir(runtime)
        .env_clear()
        .args(["recognize-page", "--model-set", "v2", "--image"])
        .arg(page.path())
        .output()
        .context("OCR を起動できません。ocr/setup.sh を実行してください")?;
    ensure!(
        output.status.success(),
        "OCR に失敗しました。{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8(output.stdout)?.trim_end().to_owned())
}
