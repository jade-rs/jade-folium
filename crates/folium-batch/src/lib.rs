//! Sequential local file processing. Keep the queue to resume at the next file.
mod checkpoint;
use anyhow::{Context, Result};
pub use checkpoint::Checkpoint;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Task {
    Inspect,
    Ocr,
    English,
    Japanese,
    #[serde(rename = "en-compact")]
    EnglishCompact,
    #[serde(rename = "ja-compact")]
    JapaneseCompact,
}

impl Task {
    pub fn is_compact(self) -> bool {
        matches!(self, Self::EnglishCompact | Self::JapaneseCompact)
    }

    pub fn with_compact(self, enabled: bool) -> Self {
        match (self, enabled) {
            (Self::English, true) => Self::EnglishCompact,
            (Self::Japanese, true) => Self::JapaneseCompact,
            (Self::EnglishCompact, false) => Self::English,
            (Self::JapaneseCompact, false) => Self::Japanese,
            _ => self,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum Outcome {
    Inspected {
        pages: usize,
        emails: usize,
        empty_pages: usize,
    },
    Recognized {
        pages: usize,
        lines: usize,
    },
    Translated {
        pages: usize,
    },
    Failed,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Queue {
    task: Task,
    files: Vec<PathBuf>,
    results: Vec<Outcome>,
}

impl Queue {
    pub fn new(task: Task, files: Vec<PathBuf>) -> Self {
        Self {
            task,
            files,
            results: Vec::new(),
        }
    }

    pub fn task(&self) -> Task {
        self.task
    }

    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// One result per completed file, in input order. Failures also count as completed.
    pub fn results(&self) -> &[Outcome] {
        &self.results
    }

    pub fn pending(&self) -> Option<&Path> {
        self.files.get(self.results.len()).map(PathBuf::as_path)
    }

    /// Record the current file. To pause before processing it, leave the queue unchanged.
    pub fn record(&mut self, outcome: Outcome) {
        if self.pending().is_some() {
            self.results.push(outcome);
        }
    }

    /// Write an anonymous snapshot with one-based file numbers, including unfinished files.
    pub fn save_report(&self, path: &Path) -> Result<()> {
        anyhow::ensure!(
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json")),
            "レポートの拡張子は .json にしてください"
        );
        let files = (0..self.files.len())
            .map(|i| {
                let mut entry = match self.results.get(i) {
                    Some(result) => json!(result),
                    None => json!({"status": "pending"}),
                };
                entry["index"] = json!(i + 1);
                entry
            })
            .collect::<Vec<_>>();
        let report = json!({"task": self.task, "files": files});
        let mut file =
            tempfile::NamedTempFile::new_in(path.parent().context("保存先を指定してください")?)?;
        serde_json::to_writer_pretty(&mut file, &report)?;
        file.persist_noclobber(path)
            .context("レポートには新しいファイル名を指定してください")?;
        Ok(())
    }
}
