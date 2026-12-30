//! Look for content that a black box hides from the eye but leaves in the file.
use crate::{Bounds, Pdf, from_top, raster};
use anyhow::{Context, Result};
use folium_layout::Line;
use reader_core::{Bitmap, Rect};
use reader_ops::inspect::Inspector;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Leak {
    /// Text that can be selected although only a uniform dark area is visible there.
    CoveredText,
    /// Text drawn invisibly, such as an OCR layer, or in the color of its background.
    InvisibleText,
    /// Notes, stamps, form fields and other objects that can be moved off the page.
    Annotation,
    /// Title, author or another document property.
    Property,
    /// A file attached to the document.
    Attachment,
}

#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    pub kind: Leak,
    /// Zero-based. Absent for the whole document.
    pub page: Option<usize>,
    pub bounds: Option<Bounds>,
    pub text: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Audit {
    pub pages: usize,
    /// Pages that hold only an image. Text in the image itself is not read.
    pub image_only_pages: Vec<usize>,
    /// Pages set in fonts that are neither in the file nor available here. Their text may be
    /// drawn elsewhere and blank here, so invisible text is not reported on them.
    pub undrawn_font_pages: Vec<usize>,
    pub findings: Vec<Finding>,
}

impl Pdf {
    /// Compare each page's text with its pixels. Finding nothing does not prove that a
    /// redaction is complete: the words in images and earlier revisions are not read.
    pub fn audit(&self) -> Result<Audit> {
        let mut findings = Vec::new();
        let mut image_only_pages = Vec::new();
        let inspector = Inspector::from_document(&self.doc).context("PDF を検査できません")?;
        let undrawn_font_pages = undrawn_font_pages(&inspector);
        for (page, &size) in self.sizes.iter().enumerate() {
            let text = self.doc.text_page(page)?;
            if text.chars.is_empty() {
                image_only_pages.push(page);
            } else {
                let image = self.render(page, crate::SCALE)?;
                let mut hidden = [
                    (Leak::CoveredText, Vec::new()),
                    (Leak::InvisibleText, Vec::new()),
                ];
                for line in &text.lines {
                    // Japanese has no spaces, so one word can be half covered: judge each character.
                    let kinds = line.chars.clone().map(|at| {
                        let char = &text.chars[at];
                        if char.c.is_whitespace() {
                            None
                        } else {
                            hiding(&image, char.quad.bbox(), size)
                        }
                    });
                    let mut kinds: Vec<_> = kinds.collect();
                    for at in 1..kinds.len().saturating_sub(1) {
                        if text.chars[line.chars.start + at].c.is_whitespace()
                            && kinds[at - 1] == kinds[at + 1]
                        {
                            kinds[at] = kinds[at - 1];
                        }
                    }
                    let mut start = 0;
                    for run in kinds.chunk_by(|a, b| a == b) {
                        let chars = line.chars.start + start..line.chars.start + start + run.len();
                        start += run.len();
                        let Some(kind) = run[0] else { continue };
                        let content = text.text_range(chars.clone());
                        // A solid bullet such as ■ looks like a covered character.
                        if !content.contains(char::is_alphanumeric)
                            || kind == Leak::InvisibleText && undrawn_font_pages.contains(&page)
                        {
                            continue;
                        }
                        let area = text
                            .range_rects(chars)
                            .into_iter()
                            .reduce(|a, b| a.union(&b));
                        if let Some(area) = area.and_then(|area| crate::clip(area, size)) {
                            hidden[usize::from(kind == Leak::InvisibleText)]
                                .1
                                .push(Line {
                                    text: content,
                                    bounds: from_top(area, size),
                                });
                        }
                    }
                }
                for (kind, lines) in hidden {
                    findings.extend(crate::join_columns(lines).into_iter().map(|line| Finding {
                        kind,
                        page: Some(page),
                        bounds: Some(line.bounds),
                        text: line.text,
                    }));
                }
            }
            for annot in self.doc.annots(page).iter() {
                if annot.subtype == "Link" {
                    continue;
                }
                findings.push(Finding {
                    kind: Leak::Annotation,
                    page: Some(page),
                    bounds: Some(from_top(annot.rect, size)),
                    text: match &annot.contents {
                        Some(note) if !note.is_empty() => format!("{}: {note}", annot.subtype),
                        _ => annot.subtype.clone(),
                    },
                });
            }
        }
        for file in inspector.attachments() {
            findings.push(Finding {
                kind: Leak::Attachment,
                page: None,
                bounds: None,
                text: file.filename,
            });
        }
        let info = self.doc.info();
        for (name, value) in [
            ("Title", info.title),
            ("Author", info.author),
            ("Subject", info.subject),
            ("Keywords", info.keywords),
        ] {
            if let Some(value) = value.filter(|v| !v.trim().is_empty()) {
                findings.push(Finding {
                    kind: Leak::Property,
                    page: None,
                    bounds: None,
                    text: format!("{name}: {value}"),
                });
            }
        }
        Ok(Audit {
            pages: self.sizes.len(),
            image_only_pages,
            undrawn_font_pages,
            findings,
        })
    }
}

/// Why a character cannot be seen, or `None` if there is something to see in its box.
fn hiding(image: &Bitmap, area: Rect, size: [f32; 2]) -> Option<Leak> {
    let color = |area| raster::uniform(image, from_top(crate::clip(area, size)?, size), size);
    // A covering box may end just inside the character's own box.
    let inner = area.inflate(-area.width() * 0.1, -area.height() * 0.2);
    if color(inner).is_some_and(raster::is_dark) {
        return Some(Leak::CoveredText);
    }
    // The ink of 。 or _ lies near the edge, so blankness takes the whole box.
    color(area).map(|_| Leak::InvisibleText)
}

/// Desktop builds draw such text with the system's fonts. Browsers offer none to this engine.
fn undrawn_font_pages(inspector: &Inspector) -> Vec<usize> {
    if cfg!(not(target_arch = "wasm32")) {
        return Vec::new();
    }
    let mut pages: Vec<_> = inspector
        .fonts(&(0..inspector.page_count()).collect::<Vec<_>>())
        .into_iter()
        .filter(|font| !font.embedded && !font.standard)
        .flat_map(|font| font.pages)
        .map(|number| number - 1)
        .collect();
    pages.sort_unstable();
    pages.dedup();
    pages
}
