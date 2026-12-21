//! Private restart state. Export only Queue::save_report for sharing.
use super::{Outcome, Queue, Task};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::ErrorKind,
    path::{Path, PathBuf},
};

/// Hold this guard while processing to prevent two instances advancing one queue.
pub struct Checkpoint {
    path: PathBuf,
    _lock: File,
}

#[derive(Deserialize, Serialize)]
struct State<Q, D> {
    version: u32,
    queue: Q,
    directory: Option<D>,
}

impl Checkpoint {
    pub fn open(folder: &Path) -> Result<Self> {
        fs::create_dir_all(folder)?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(folder.join("batch.lock"))?;
        lock.try_lock()
            .context("別のウィンドウが一括処理を使用中です")?;
        Ok(Self {
            path: folder.join("pending.json"),
            _lock: lock,
        })
    }

    pub fn load(&self) -> Result<Option<(Queue, Option<PathBuf>)>> {
        let bytes = match fs::read(&self.path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        let state: State<Queue, PathBuf> =
            serde_json::from_slice(&bytes).context("一括処理の再開データを読み込めません")?;
        ensure!(state.version == 1, "未対応の再開データです");
        validate(&state.queue, state.directory.as_deref())?;
        Ok(Some((state.queue, state.directory)))
    }

    /// Save before starting and after each file. Completion removes private paths.
    pub fn save(&self, queue: &Queue, directory: Option<&Path>) -> Result<()> {
        validate(queue, directory)?;
        if queue.pending().is_none() {
            return self.clear();
        }
        let mut tmp = tempfile::NamedTempFile::new_in(self.path.parent().unwrap())?;
        serde_json::to_writer(
            &mut tmp,
            &State {
                version: 1,
                queue,
                directory,
            },
        )?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.path)?;
        Ok(())
    }

    pub fn clear(&self) -> Result<()> {
        match fs::remove_file(&self.path) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            result => Ok(result?),
        }
    }
}

fn validate(queue: &Queue, directory: Option<&Path>) -> Result<()> {
    ensure!(
        !queue.files.is_empty()
            && queue
                .files
                .iter()
                .all(|p| p.is_absolute() && p.to_str().is_some())
            && match queue.task {
                Task::Inspect => directory.is_none(),
                _ => directory.is_some_and(|p| p.is_absolute() && p.to_str().is_some()),
            },
        "再開用の入力または出力先が不正です"
    );
    ensure!(
        queue.results.len() <= queue.files.len()
            && queue.results.iter().all(|r| matches!(
                (queue.task, r),
                (_, Outcome::Failed)
                    | (Task::Inspect, Outcome::Inspected { .. })
                    | (Task::Ocr, Outcome::Recognized { .. })
                    | (
                        Task::English
                            | Task::Japanese
                            | Task::EnglishCompact
                            | Task::JapaneseCompact,
                        Outcome::Translated { .. }
                    )
            )),
        "再開用の処理結果が不正です"
    );
    Ok(())
}
