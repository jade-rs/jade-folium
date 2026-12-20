//! Append-only candidates keep their selection and coordinates across repeated detection.
use crate::{
    Book,
    layout::plain_text,
    pdf::{Hit, Review},
};
use anyhow::Result;
use std::collections::HashSet;

#[derive(Default)]
pub struct Redactions {
    hits: Vec<Hit>,
    review: Review,
}

impl Redactions {
    pub fn new(book: &Book) -> Self {
        let hits = book.document().index.hits.clone();
        Self {
            review: Review::new(hits.len()),
            hits,
        }
    }
    pub fn hits(&self) -> &[Hit] {
        &self.hits
    }
    pub fn selected(&self, id: usize) -> bool {
        self.review.selected(id)
    }
    pub fn toggle(&mut self, id: usize) {
        self.review.toggle(id)
    }
    pub fn selected_count(&self) -> usize {
        (0..self.hits.len())
            .filter(|&i| self.review.selected(i))
            .count()
    }
    pub fn export(&self) -> Option<Vec<Hit>> {
        self.review
            .export()
            .map(|ids| ids.into_iter().map(|id| self.hits[id].clone()).collect())
    }
    /// Add rows without selecting them. The same rectangle is offered only once.
    pub fn add(&mut self, hits: impl IntoIterator<Item = Hit>) -> usize {
        let key = |h: &Hit| (h.page, h.bounds.map(|pair| pair.map(f32::to_bits)));
        let mut seen: HashSet<_> = self.hits.iter().map(key).collect();
        let before = self.hits.len();
        self.hits
            .extend(hits.into_iter().filter(|h| seen.insert(key(h))));
        let added = self.hits.len() - before;
        self.review.extend(added);
        added
    }
}

impl Book {
    /// Match the evidence returned by Ruri to complete, positioned source lines.
    /// On scanned pages also offer full lines containing an email-like address.
    pub fn suggest_redactions(&self) -> Result<Vec<Hit>> {
        let texts = self.positioned_pages().map(plain_text).collect::<Vec<_>>();
        let fields = self.engines.extractor.extract(&texts)?;
        let evidence: HashSet<_> = fields
            .iter()
            .map(|f| (f.page, f.evidence.as_str()))
            .collect();
        let mut hits = Vec::new();
        for (page, lines) in self.positioned_pages().enumerate() {
            for line in lines {
                if evidence.contains(&(page, line.text.as_str()))
                    || (self.pages[page].uses_ocr() && line.text.contains(['@', '＠']))
                {
                    hits.push(Hit {
                        page,
                        text: line.text.clone(),
                        bounds: line.bounds,
                    });
                }
            }
        }
        Ok(hits)
    }
}
