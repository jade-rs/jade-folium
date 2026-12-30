//! Rearrange original PDF pages without rasterizing their text.
//! Page indices and positions start at zero. Save a copy before closing the editor.
use anyhow::{Result, ensure};
use std::path::Path;

const MAX_PAGES: usize = 200;

/// Each history entry maps output positions to original page indices.
/// Editing after undo discards the redo branch. Invalid edits leave history intact.
#[derive(Clone)]
pub struct Editor {
    history: Vec<Vec<usize>>,
    current: usize,
}

impl Editor {
    pub fn new(page_count: usize) -> Result<Self> {
        ensure!(
            (1..=MAX_PAGES).contains(&page_count),
            "1〜200 ページの PDF を選択してください"
        );
        Ok(Self {
            history: vec![(0..page_count).collect()],
            current: 0,
        })
    }

    pub fn pages(&self) -> &[usize] {
        &self.history[self.current]
    }

    pub fn is_modified(&self) -> bool {
        self.pages() != self.history[0]
    }

    fn commit(&mut self, pages: Vec<usize>) -> bool {
        if pages == self.pages() {
            return false;
        }
        self.history.truncate(self.current + 1);
        self.history.push(pages);
        self.current += 1;
        true
    }

    /// Move a page to its final position.
    pub fn move_page(&mut self, from: usize, to: usize) -> bool {
        let mut pages = self.pages().to_vec();
        if from >= pages.len() || to >= pages.len() {
            return false;
        }
        let page = pages.remove(from);
        pages.insert(to, page);
        self.commit(pages)
    }

    /// Insert a copy immediately after the specified position.
    pub fn duplicate(&mut self, at: usize) -> bool {
        let mut pages = self.pages().to_vec();
        if at >= pages.len() || pages.len() == MAX_PAGES {
            return false;
        }
        pages.insert(at + 1, pages[at]);
        self.commit(pages)
    }

    pub fn remove(&mut self, at: usize) -> bool {
        let mut pages = self.pages().to_vec();
        if at >= pages.len() || pages.len() == 1 {
            return false;
        }
        pages.remove(at);
        self.commit(pages)
    }

    pub fn can_undo(&self) -> bool {
        self.current > 0
    }
    pub fn can_redo(&self) -> bool {
        self.current + 1 < self.history.len()
    }

    pub fn undo(&mut self) -> bool {
        if !self.can_undo() {
            return false;
        }
        self.current -= 1;
        true
    }

    pub fn redo(&mut self) -> bool {
        if !self.can_redo() {
            return false;
        }
        self.current += 1;
        true
    }

    /// Export a new PDF from the original bytes. This does not apply redactions
    /// or guarantee preservation of bookmarks, forms or digital signatures.
    pub fn save(&self, source: &[u8], path: &Path) -> Result<()> {
        ensure!(
            folium_pdf::page_count(source)? == self.history[0].len(),
            "編集中の PDF とページ数が一致しません"
        );
        folium_pdf::write_new(path, &folium_pdf::arranged_pdf(source, self.pages())?)
    }
}
