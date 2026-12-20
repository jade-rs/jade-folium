//! Match whole lines in reading order, retaining the PDF geometry for highlighting.
use crate::{layout::Line, pdf::Hit};

/// Return one hit per matching line, even when the query occurs multiple times.
/// Matching is literal after trimming the query and lowercasing both strings.
pub fn find(pages: impl IntoIterator<Item = impl AsRef<[Line]>>, query: &str) -> Vec<Hit> {
    let query = query.trim().to_lowercase();
    let mut hits = Vec::new();
    if query.is_empty() {
        return hits;
    }
    for (page, lines) in pages.into_iter().enumerate() {
        for line in lines.as_ref() {
            if line.text.to_lowercase().contains(&query) {
                hits.push(Hit {
                    page,
                    text: line.text.clone(),
                    bounds: line.bounds,
                });
            }
        }
    }
    hits
}

/// A document search wraps in both directions and starts at the first match.
#[derive(Default)]
pub struct Search {
    hits: Vec<Hit>,
    cursor: usize,
}

impl Search {
    pub fn reset(&mut self, hits: Vec<Hit>) {
        self.hits = hits;
        self.cursor = 0;
    }

    pub fn hits(&self) -> &[Hit] {
        &self.hits
    }

    /// Zero-based index into the current hit list, or None for an empty list.
    pub fn current(&self) -> Option<usize> {
        (!self.hits.is_empty()).then_some(self.cursor)
    }

    /// Ignore a click outside the current list.
    pub fn select(&mut self, i: usize) {
        if i < self.hits.len() {
            self.cursor = i;
        }
    }

    pub fn next_match(&mut self) {
        if !self.hits.is_empty() {
            self.cursor = (self.cursor + 1) % self.hits.len();
        }
    }

    pub fn previous_match(&mut self) {
        if !self.hits.is_empty() {
            self.cursor = if self.cursor == 0 {
                self.hits.len() - 1
            } else {
                self.cursor - 1
            };
        }
    }
}
