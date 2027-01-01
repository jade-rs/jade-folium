//! Append-only candidates keep their selection and coordinates across repeated detection.
use crate::{
    Book,
    layout::plain_text,
    pdf::{Audit, Hit, Leak, Review},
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
    /// Select all text that a box or an image covers, adding the rows that are not listed yet.
    /// Other hidden content is left out: on a scan with a text layer it is the whole document.
    pub fn select_covered(&mut self, audit: &Audit) {
        self.add(covered(audit));
        let wanted: HashSet<_> = covered(audit).map(|hit| key(&hit)).collect();
        for id in 0..self.hits.len() {
            if wanted.contains(&key(&self.hits[id])) && !self.selected(id) {
                self.toggle(id);
            }
        }
    }
    /// Whether all covered text is selected.
    pub fn covers(&self, audit: &Audit) -> bool {
        let chosen: HashSet<_> = self.export().unwrap_or_default().iter().map(key).collect();
        covered(audit).all(|hit| chosen.contains(&key(&hit)))
    }
    /// Add rows without selecting them. The same rectangle is offered only once.
    pub fn add(&mut self, hits: impl IntoIterator<Item = Hit>) -> usize {
        let mut seen: HashSet<_> = self.hits.iter().map(key).collect();
        let before = self.hits.len();
        self.hits
            .extend(hits.into_iter().filter(|h| seen.insert(key(h))));
        let added = self.hits.len() - before;
        self.review.extend(added);
        added
    }
}

fn key(hit: &Hit) -> (usize, [[u32; 2]; 2]) {
    (hit.page, hit.bounds.map(|pair| pair.map(f32::to_bits)))
}

fn covered(audit: &Audit) -> impl Iterator<Item = Hit> {
    let found = audit.findings.iter();
    found
        .filter(|f| f.kind == Leak::CoveredText)
        .filter_map(|f| {
            Some(Hit {
                page: f.page?,
                text: f.text.clone(),
                bounds: f.bounds?,
            })
        })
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
