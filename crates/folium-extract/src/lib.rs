//! Local Ruri extraction with page and evidence validation.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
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
#[derive(Deserialize)]
pub struct Field {
    pub page: usize,
    pub field: String,
    pub value: String,
    pub evidence: String,
}
pub struct Extractor {
    root: PathBuf,
}
impl Default for Extractor {
    fn default() -> Self {
        if option_env!("FOLIUM_DISTRIBUTION").is_some() {
            return Self::new(folium_paths::shared().join("extraction"));
        }
        Self::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extraction"))
    }
}
impl Extractor {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
    pub fn extract(&self, texts: &[String]) -> Result<Vec<Field>> {
        let root = &self.root;
        let mut cmd = Command::new(root.join(if cfg!(windows) {
            ".venv/Scripts/python.exe"
        } else {
            ".venv/bin/python"
        }));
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
}
