//! Append-only candidates keep their selection and coordinates across repeated detection.
use crate::{
    Book,
    layout::{Line, plain_text},
    pdf::{self, Audit, Bounds, Candidate, Hit, Kind, Leak, Review},
};
use anyhow::Result;
use std::collections::HashSet;

/// Why something is offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    /// Left in the file under a box or an image.
    Covered,
    /// Drawn on the page.
    Drawn,
    /// Searched for.
    Words,
    /// Found by rules.
    Kind(Kind),
    /// Found by the extraction model.
    Model,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Self::Covered => "覆われた文字",
            Self::Drawn => "囲んだ範囲",
            Self::Words => "検索した語",
            Self::Kind(kind) => kind.label(),
            Self::Model => "AI が見つけた項目",
        }
    }
}

/// One thing to remove. A word that wraps has an area on each of its lines, and they are
/// selected together.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub group: Group,
    pub page: usize,
    pub text: String,
    pub areas: Vec<Bounds>,
}

impl Mark {
    fn new(group: Group, found: Candidate) -> Self {
        Self {
            group,
            page: found.page,
            text: found.text,
            areas: found.areas,
        }
    }

    fn line(group: Group, page: usize, line: &Line) -> Self {
        Self {
            group,
            page,
            text: line.text.clone(),
            areas: vec![line.bounds],
        }
    }
}

#[derive(Default)]
pub struct Redactions {
    marks: Vec<Mark>,
    review: Review,
}

impl Redactions {
    pub fn new(book: &Book) -> Self {
        let mut all = Self::default();
        all.add(book.document().candidates.iter().filter_map(|found| {
            let group = Group::Kind(found.kind?);
            Some(Mark::new(group, found.clone()))
        }));
        all
    }
    pub fn marks(&self) -> &[Mark] {
        &self.marks
    }
    /// The positions of the marks of each group, in the order the groups are shown.
    pub fn groups(&self) -> Vec<(Group, Vec<usize>)> {
        let mut groups: Vec<(Group, Vec<usize>)> = Vec::new();
        for (id, mark) in self.marks.iter().enumerate() {
            match groups.binary_search_by_key(&mark.group, |g| g.0) {
                Ok(at) => groups[at].1.push(id),
                Err(at) => groups.insert(at, (mark.group, vec![id])),
            }
        }
        groups
    }
    pub fn selected(&self, id: usize) -> bool {
        self.review.selected(id)
    }
    pub fn toggle(&mut self, id: usize) {
        self.review.toggle(id)
    }
    /// Select every mark of the group, or none if all of them are selected.
    pub fn toggle_group(&mut self, group: Group) {
        let ids = self.marks.iter().enumerate();
        let ids: Vec<_> = ids
            .filter(|(_, m)| m.group == group)
            .map(|(id, _)| id)
            .collect();
        let all = ids.iter().all(|&id| self.selected(id));
        for id in ids {
            if self.selected(id) == all {
                self.toggle(id);
            }
        }
    }
    pub fn selected_count(&self) -> usize {
        (0..self.marks.len())
            .filter(|&i| self.review.selected(i))
            .count()
    }
    pub fn export(&self) -> Option<Vec<Hit>> {
        self.review.export().map(|ids| {
            let marks = ids.into_iter().map(|id| &self.marks[id]);
            marks
                .flat_map(|mark| {
                    mark.areas.iter().map(|&bounds| Hit {
                        page: mark.page,
                        text: mark.text.clone(),
                        bounds,
                    })
                })
                .collect()
        })
    }
    /// Select all text that a box or an image covers, adding the marks that are not listed yet.
    /// Other hidden content is left out: on a scan with a text layer it is the whole document.
    pub fn select_covered(&mut self, audit: &Audit) {
        self.select(covered(audit).collect());
    }
    /// Whether all covered text is selected.
    pub fn covers(&self, audit: &Audit) -> bool {
        let marks = self.marks.iter().enumerate();
        let chosen: HashSet<_> = marks
            .filter(|(id, _)| self.selected(*id))
            .map(|(_, mark)| key(mark))
            .collect();
        covered(audit).all(|mark| chosen.contains(&key(&mark)))
    }
    /// Add marks without selecting them. The same areas are offered only once.
    pub fn add(&mut self, marks: impl IntoIterator<Item = Mark>) -> usize {
        let mut seen: HashSet<_> = self.marks.iter().map(key).collect();
        let before = self.marks.len();
        self.marks
            .extend(marks.into_iter().filter(|m| seen.insert(key(m))));
        let added = self.marks.len() - before;
        self.review.extend(added);
        added
    }
    /// Add marks and select them, along with those of them that were already offered.
    pub fn select(&mut self, marks: Vec<Mark>) {
        self.add(marks.clone());
        for id in 0..self.marks.len() {
            let same = |m: &Mark| m.page == self.marks[id].page && m.areas == self.marks[id].areas;
            if !self.selected(id) && marks.iter().any(same) {
                self.toggle(id);
            }
        }
    }
}

fn key(mark: &Mark) -> (usize, Vec<u32>) {
    let bits = mark.areas.iter().flatten().flatten().map(|v| v.to_bits());
    (mark.page, bits.collect())
}

fn covered(audit: &Audit) -> impl Iterator<Item = Mark> {
    let found = audit.findings.iter();
    found
        .filter(|f| f.kind == Leak::CoveredText)
        .filter_map(|f| {
            Some(Mark {
                group: Group::Covered,
                page: f.page?,
                text: f.text.clone(),
                areas: vec![f.bounds?],
            })
        })
}

impl Book {
    /// Every place where the words appear. The text of a scan is known by the line, so there
    /// the whole line is meant.
    pub fn mark_words(&self, words: &str) -> Result<Vec<Mark>> {
        let found = pdf::find_words(&self.document().source, &[words.to_owned()])?;
        let mut marks: Vec<Mark> = found
            .into_iter()
            .flatten()
            .filter(|found| !self.pages[found.page].uses_ocr())
            .map(|found| Mark::new(Group::Words, found))
            .collect();
        let key = pdf::fold(words);
        for (page, lines) in self.scans() {
            let same = |line: &&Line| !key.is_empty() && pdf::fold(&line.text).contains(&key);
            let lines = lines.iter().filter(same);
            marks.extend(lines.map(|line| Mark::line(Group::Words, page, line)));
        }
        marks.sort_by_key(|mark| mark.page);
        Ok(marks)
    }

    /// A rectangle drawn on a page, grown to hold the characters it cuts through.
    pub fn mark_area(&self, page: usize, bounds: Bounds) -> Result<Mark> {
        let hit = Hit {
            page,
            text: String::new(),
            bounds,
        };
        let areas = pdf::cover(&self.document().source, &[hit])?;
        Ok(Mark {
            group: Group::Drawn,
            page,
            text: format!("{} ページの範囲", page + 1),
            areas: areas.into_iter().map(|hit| hit.bounds).collect(),
        })
    }

    /// The lines of recognized pages that hold a word of some kind. Needs no model.
    pub fn suggest_scanned(&self) -> Vec<Mark> {
        let mut marks = Vec::new();
        for (page, lines) in self.scans() {
            for line in lines {
                if let Some((kind, _)) = pdf::kinds_in(&line.text).first() {
                    marks.push(Mark::line(Group::Kind(*kind), page, line));
                }
            }
        }
        marks
    }

    /// Ask Ruri for names, dates and amounts, and place the values it returns on the pages.
    /// Where a value cannot be found, offer the line it was read from.
    pub fn suggest_redactions(&self) -> Result<Vec<Mark>> {
        let mut marks = self.suggest_scanned();
        let texts = self.positioned_pages().map(plain_text).collect::<Vec<_>>();
        let fields = self.engines.extractor.extract(&texts)?;
        let values: Vec<String> = fields.iter().map(|f| f.value.clone()).collect();
        let places = pdf::find_words(&self.document().source, &values)?;
        for (field, places) in fields.iter().zip(places) {
            let lines = self.positioned_pages().nth(field.page).unwrap_or_default();
            for line in lines.iter().filter(|line| line.text == field.evidence) {
                let on_line = |found: &&Candidate| {
                    found.page == field.page && found.areas.iter().any(|a| meets(a, &line.bounds))
                };
                let found: Vec<_> = if self.pages[field.page].uses_ocr() {
                    Vec::new()
                } else {
                    places.iter().filter(on_line).cloned().collect()
                };
                if found.is_empty() {
                    marks.push(Mark::line(Group::Model, field.page, line));
                }
                marks.extend(
                    found
                        .into_iter()
                        .map(|found| Mark::new(Group::Model, found)),
                );
            }
        }
        Ok(marks)
    }

    fn scans(&self) -> impl Iterator<Item = (usize, &[Line])> {
        let pages = self.positioned_pages().enumerate();
        pages.filter(|(page, _)| self.pages[*page].uses_ocr())
    }
}

fn meets(a: &Bounds, b: &Bounds) -> bool {
    let center = [0, 1].map(|i| a[0][i] + a[1][i] / 2.);
    (0..2).all(|i| (b[0][i]..=b[0][i] + b[1][i]).contains(&center[i]))
}
