//! Edit pages and their contents with one undo history, recover edits after a crash, and
//! check the result against the original before writing a new file.
use anyhow::{Context, Result, ensure};
pub use folium_engine::{
    Align, Blob, Edit, Field, FieldKind, FieldValue, Font, Format, Ink, LEADING, MARGIN, Mark,
    Note, Pdf, Picture, Place, Session, Shape, Style, TextRun, image_size,
};
use folium_pdf::{guarded, persist_new, write_new};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    sync::Arc,
};

const MAX_RECOVERY_BYTES: u64 = 256 * 1024 * 1024;

/// Edits not saved yet. They hold document text, so the file is readable by its owner only.
pub struct Recovery {
    path: PathBuf,
    digest: String,
}

#[derive(Serialize, Deserialize)]
struct Record<E> {
    version: u32,
    digest: String,
    edits: E,
}

impl Recovery {
    /// Recovery data in `folder` for a file with this content, whatever its name.
    pub fn new(folder: &Path, source: &[u8]) -> Self {
        let digest = format!("{:x}", Sha256::digest(source));
        Self {
            path: folder.join(format!("{digest}.edits.json")),
            digest,
        }
    }

    /// The edits left by a session that ended without saving.
    pub fn load(&self) -> Result<Vec<Edit>> {
        let file = match fs::File::open(&self.path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            file => file?,
        };
        ensure!(
            file.metadata()?.len() <= MAX_RECOVERY_BYTES,
            "編集の復旧データが大きすぎます"
        );
        let record: Record<Vec<Edit>> = serde_json::from_reader(io::BufReader::new(file))
            .context("編集の復旧データを読み込めません")?;
        ensure!(
            record.version == 1 && record.digest == self.digest,
            "編集の復旧データが文書と一致しません"
        );
        Ok(record.edits)
    }

    fn save(&self, session: &Session) -> Result<()> {
        let edits: Vec<&Edit> = session.edits().collect();
        if edits.is_empty() {
            return self.clear();
        }
        let folder = self
            .path
            .parent()
            .context("復旧データの保存先がありません")?;
        fs::create_dir_all(folder)?;
        let mut file = tempfile::NamedTempFile::new_in(folder)?;
        serde_json::to_writer(
            io::BufWriter::new(&mut file),
            &Record {
                version: 1,
                digest: self.digest.clone(),
                edits,
            },
        )?;
        file.persist(&self.path)?;
        Ok(())
    }

    pub fn clear(&self) -> Result<()> {
        match fs::remove_file(&self.path) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            result => Ok(result?),
        }
    }
}

pub struct Editor {
    session: Session,
    recovery: Option<Recovery>,
}

impl Editor {
    pub fn new(source: &[u8]) -> Result<Self> {
        Ok(Self {
            session: guarded(|| Session::open(source.to_vec()))?,
            recovery: None,
        })
    }

    /// Continue from recovery data if there is any, and keep it up to date from here on.
    pub fn recoverable(source: &[u8], folder: &Path) -> Result<Self> {
        let recovery = Recovery::new(folder, source);
        let edits = recovery.load()?;
        Ok(Self {
            session: guarded(|| Session::restore(source.to_vec(), edits))?,
            recovery: Some(recovery),
        })
    }

    /// Read text, images and fields of the document as it is now.
    pub fn session(&self) -> &Session {
        &self.session
    }
    pub fn view(&self) -> &Pdf {
        self.session.view()
    }
    pub fn file(&self) -> &Arc<Vec<u8>> {
        self.session.file()
    }
    pub fn pages(&self) -> Vec<Place> {
        self.session.pages()
    }
    pub fn is_modified(&self) -> bool {
        self.session.can_undo()
    }
    pub fn can_undo(&self) -> bool {
        self.session.can_undo()
    }
    pub fn can_redo(&self) -> bool {
        self.session.can_redo()
    }

    fn record(&self) -> Result<()> {
        match &self.recovery {
            Some(recovery) => recovery
                .save(&self.session)
                .context("編集の復旧データを保存できません"),
            None => Ok(()),
        }
    }

    /// Apply one edit. If it fails, the document and its history stay as they were.
    /// Returns the fonts used in place of the document's own.
    pub fn apply(&mut self, edit: Edit) -> Result<Vec<String>> {
        let fonts = guarded(|| self.session.apply(edit))?;
        self.record()?;
        Ok(fonts)
    }

    pub fn undo(&mut self) -> Result<bool> {
        let changed = guarded(|| self.session.undo())?;
        self.record()?;
        Ok(changed)
    }

    pub fn redo(&mut self) -> Result<bool> {
        let changed = guarded(|| self.session.redo())?;
        self.record()?;
        Ok(changed)
    }

    fn arrange(&mut self, change: impl FnOnce(&mut Vec<usize>)) -> Result<bool> {
        let count = self.view().sizes().len();
        let mut order: Vec<usize> = (0..count).collect();
        change(&mut order);
        if order.iter().copied().eq(0..count) {
            return Ok(false);
        }
        self.apply(Edit::Arrange(order))?;
        Ok(true)
    }

    /// Move a page to its final position. An invalid position changes nothing.
    pub fn move_page(&mut self, from: usize, to: usize) -> Result<bool> {
        self.arrange(|order| {
            if from < order.len() && to < order.len() {
                let page = order.remove(from);
                order.insert(to, page);
            }
        })
    }

    /// Insert a copy of a page after it.
    pub fn duplicate(&mut self, at: usize) -> Result<bool> {
        self.arrange(|order| {
            if at < order.len() && order.len() < folium_engine::MAX_PAGES {
                order.insert(at + 1, at);
            }
        })
    }

    /// Remove a page, except the last one left.
    pub fn remove(&mut self, at: usize) -> Result<bool> {
        self.arrange(|order| {
            if at < order.len() && order.len() > 1 {
                order.remove(at);
            }
        })
    }

    /// Require every page no edit touched to look as it does in the original.
    pub fn check(&self) -> Result<()> {
        guarded(|| {
            let original = Pdf::open(self.session.original().to_vec())?;
            for (page, place) in self.pages().iter().enumerate() {
                if let Place {
                    origin: Some(origin),
                    touched: false,
                } = *place
                {
                    ensure!(
                        self.view().looks_like(page, &original, origin)?,
                        "編集していない {} ページ目の見た目が原本と異なります",
                        page + 1
                    );
                }
            }
            Ok(())
        })
    }

    /// Check the result and write it to a new file. The original is never changed.
    pub fn save(&self, path: &Path) -> Result<()> {
        self.check()?;
        write_new(path, self.file())?;
        self.finish()
    }

    /// Write some pages, by position, to a new file.
    pub fn save_pages(&self, pages: &[usize], path: &Path) -> Result<()> {
        write_new(path, &folium_pdf::arranged_pdf(self.file(), pages)?)
    }

    pub fn export(&self, format: Format, path: &Path) -> Result<()> {
        let bytes = guarded(|| self.view().export(format))?;
        persist_new(path, &bytes, format.extension())
    }

    /// Forget the recovery data, after saving or when the edits are thrown away.
    pub fn finish(&self) -> Result<()> {
        self.recovery.as_ref().map_or(Ok(()), Recovery::clear)
    }
}
