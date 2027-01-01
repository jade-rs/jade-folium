//! Look for content that a black box hides from the eye but leaves in the file.
use crate::{Bounds, Cell, Pdf, from_top, raster};
use anyhow::{Context, Result};
use folium_layout::Line;
use reader_core::{Bitmap, Rect, TextChar, TextPage};
use reader_ops::{
    edit::{
        Op, PageGeom,
        page_images::{self, PageImage},
    },
    inspect::Inspector,
    pdf::{
        doc::EditDoc,
        obj::{Data, Dict, Obj, Ref, StreamObj},
    },
};
use serde::Serialize;
use std::cell::OnceCell;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Leak {
    /// Text that can be selected although only a dark box or an image is visible there.
    CoveredText,
    /// Text drawn invisibly, such as an OCR layer, in the color of its background, or on the part
    /// of the page that its crop box cuts off.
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
        let without_images = WithoutImages::new(self);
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
                let under = without_images.page(page, &text);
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
                            let area = char.quad.bbox();
                            let hides = |under: &Under| under.hides(&image, area, size);
                            if under.as_ref().is_some_and(hides) {
                                Some(Leak::CoveredText)
                            } else {
                                hiding(&image, area, size)
                            }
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
                        let Some(area) = area else { continue };
                        if let Some(area) = crate::clip(area, size) {
                            hidden[usize::from(kind == Leak::InvisibleText)]
                                .1
                                .push(Cell {
                                    line: Line {
                                        text: content,
                                        bounds: from_top(area, size),
                                    },
                                    chars: Vec::new(),
                                });
                        }
                    }
                }
                for (kind, lines) in hidden {
                    findings.extend(crate::join_columns(lines).into_iter().map(|cell| Finding {
                        kind,
                        page: Some(page),
                        bounds: Some(cell.line.bounds),
                        text: cell.line.text,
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
        findings.extend(self.cropped_text().into_iter().map(|(page, text)| Finding {
            kind: Leak::InvisibleText,
            page: Some(page),
            bounds: None,
            text,
        }));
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

impl Pdf {
    /// Lines that lie wholly on the part of a page that its crop box cuts off. A page that
    /// cannot be given its full size again is skipped.
    fn cropped_text(&self) -> Vec<(usize, String)> {
        let Ok(mut doc) = self.edit() else {
            return Vec::new();
        };
        let shown: Vec<(usize, PageGeom)> = (0..self.sizes.len())
            .filter_map(|page| Some((page, PageGeom::of(&doc, doc.page(page).ok()?))))
            .filter(|(_, shape)| shape.visible() != shape.media)
            .collect();
        if shown.is_empty() {
            return Vec::new();
        }
        let pages = shown.iter().map(|(page, _)| *page).collect();
        let whole = doc
            .apply_unrecorded(Op::Uncrop { pages })
            .ok()
            .and_then(|_| Pdf::open(crate::write(&doc).ok()?).ok());
        let Some(whole) = whole else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (page, shape) in shown {
            let Ok(text) = whole.doc.text_page(page) else {
                continue;
            };
            let full = PageGeom {
                crop: shape.media,
                ..shape
            };
            let [left, bottom, right, top] = shape.visible();
            for line in &text.lines {
                let b = line.bbox;
                let [x0, y0, x1, y1] = full.user_rect([b.x0, b.y0, b.x1, b.y1].map(f64::from));
                let content = text.text_range(line.chars.clone());
                if (x1 <= left || x0 >= right || y1 <= bottom || y0 >= top)
                    && content.contains(char::is_alphanumeric)
                {
                    out.push((page, content));
                }
            }
        }
        out
    }
}

/// The document with the images of its pages taken away, to see what lies under them.
struct WithoutImages {
    source: Option<EditDoc>,
    /// The images each page draws.
    images: Vec<Vec<PageImage>>,
    /// Made once, when a page first needs it.
    bare: OnceCell<Option<Pdf>>,
}

struct Under {
    image: Bitmap,
    pictures: Vec<Rect>,
}

impl WithoutImages {
    fn new(pdf: &Pdf) -> Self {
        let source = pdf.edit().ok();
        let list = |page| page_images::list(source.as_ref()?, page).ok();
        Self {
            images: (0..pdf.sizes.len())
                .map(|page| list(page).unwrap_or_default())
                .collect(),
            source,
            bare: OnceCell::new(),
        }
    }

    /// `None` if no image of the page is drawn where it has text, or if they cannot be taken away.
    fn page(&self, page: usize, text: &TextPage) -> Option<Under> {
        let pictures: Vec<_> = self.images[page]
            .iter()
            .map(|image| {
                let [x0, y0, x1, y1] = image.rect.map(|v| v as f32);
                Rect::new(x0, y0, x1, y1)
            })
            .collect();
        let covered = |char: &TextChar| {
            !char.c.is_whitespace() && pictures.iter().any(|r| covers(r, &char.quad.bbox()))
        };
        if !text.chars.iter().any(covered) {
            return None;
        }
        let bare = self.bare.get_or_init(|| self.blank()).as_ref()?;
        // An inline image is part of the page's own content.
        let inline = self.images[page].iter().filter(|image| image.inline);
        let inline: Vec<usize> = inline.map(|image| image.index).collect();
        let image = if inline.is_empty() {
            bare.render(page, crate::SCALE).ok()?
        } else {
            let mut doc = bare.edit().ok()?;
            for index in inline.into_iter().rev() {
                doc.apply_unrecorded(Op::RemovePageImage { page, index })
                    .ok()?;
            }
            let rest = Pdf::open(crate::write(&doc).ok()?).ok()?;
            rest.render(page, crate::SCALE).ok()?
        };
        Some(Under { image, pictures })
    }

    /// Put an image that paints nothing in the place of every image object. Taking the images out
    /// of a page's content one by one reads and packs all of it again each time.
    fn blank(&self) -> Option<Pdf> {
        let mut doc = self.source.clone()?;
        let mut dict = Dict::new();
        for (key, value) in [
            ("Type", Obj::name(b"XObject")),
            ("Subtype", Obj::name(b"Image")),
            ("Width", Obj::Int(1)),
            ("Height", Obj::Int(1)),
            ("BitsPerComponent", Obj::Int(1)),
            ("ImageMask", Obj::Bool(true)),
        ] {
            dict.set(key, value);
        }
        let nothing = Obj::Stream(Box::new(StreamObj {
            dict,
            data: Data::Bytes(vec![0x80].into()),
        }));
        let objects = self.images.iter().flatten();
        for object in objects.filter_map(|image| image.object.as_deref()) {
            let (num, gn) = object.split_once(' ')?;
            let at = Ref {
                src: 0,
                num: num.parse().ok()?,
                gn: gn.parse().ok()?,
            };
            doc.set(at, nothing.clone());
        }
        Pdf::open(crate::write(&doc).ok()?).ok()
    }
}

fn covers(picture: &Rect, char: &Rect) -> bool {
    let [x, y] = [(char.x0 + char.x1) / 2., (char.y0 + char.y1) / 2.];
    (picture.x0..=picture.x1).contains(&x) && (picture.y0..=picture.y1).contains(&y)
}

impl Under {
    /// Whether the character appears once the images are gone, and what the page shows in its
    /// place is something else. Text set on a photograph has the same shape in both.
    fn hides(&self, shown: &Bitmap, area: Rect, size: [f32; 2]) -> bool {
        if !self.pictures.iter().any(|r| covers(r, &area)) {
            return false;
        }
        crate::clip(area, size)
            .and_then(|area| raster::likeness(&self.image, shown, from_top(area, size), size))
            .is_some_and(|likeness| likeness < 0.5)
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
