//! What a reader sees in place of the removed content: a plain box, and a reason if one is given.
use crate::{
    Hit, Pdf, SCALE,
    detect::fold,
    raster,
    session::Font,
    to_top,
    vertical::{self, Look as Column},
    write,
};
use anyhow::{Result, ensure};
use reader_core::Rect;
use reader_ops::edit::{
    Op,
    fonts::{self, Align, FontSpec, TextBox},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fill {
    #[default]
    Black,
    Gray,
    White,
}

impl Fill {
    pub fn rgb(self) -> [u8; 3] {
        [match self {
            Self::Black => 0,
            Self::Gray => 200,
            Self::White => 255,
        }; 3]
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Look {
    pub fill: Fill,
    /// Written into every box that has room for it, such as the reason for the redaction.
    pub label: String,
}

/// Smaller letters cannot be read.
const SMALLEST: f64 = 4.;
const LARGEST: f64 = 12.;
const MAX_LABEL: usize = 20;

/// The characters in an order that does not depend on how the page is read: labels in columns
/// that stand close together can look like lines across them.
fn sorted(text: &str) -> Vec<char> {
    let mut chars: Vec<char> = fold(text).chars().collect();
    chars.sort_unstable();
    chars
}

/// The size of a label with so many characters, which are `width` ems wide next to each other.
fn fit([w, h]: [f64; 2], count: usize, width: f64) -> Option<(f64, bool)> {
    let column = h >= 2.5 * w;
    let size = if column {
        (0.8 * w).min((h - 2.) / count as f64)
    } else {
        (0.75 * h).min((w - 2.) / width)
    };
    (size >= SMALLEST).then_some((size.min(LARGEST), column))
}

impl Look {
    pub(crate) fn check(&self) -> Result<()> {
        ensure!(
            self.label.chars().count() <= MAX_LABEL && !self.label.chars().any(char::is_control),
            "理由の文字は 1 行、{MAX_LABEL} 文字以内で指定してください"
        );
        Ok(())
    }

    /// How a label of square characters is written into a box of this width and height: its size,
    /// and whether it runs downward. `None` if the box has no room for it.
    pub fn letters(&self, [w, h]: [f32; 2]) -> Option<(f32, bool)> {
        let label = self.label.trim();
        let count = label.chars().count();
        let (size, column) = fit([w, h].map(f64::from), count, count as f64)?;
        (count > 0).then_some((size as f32, column))
    }
}

impl Pdf {
    /// Write the label into the boxes of a PDF whose redaction has been verified, then check
    /// that the label is all that was added. Returns how many boxes hold it.
    pub(crate) fn labeled(&self, areas: &[Hit], look: &Look) -> Result<(Vec<u8>, usize)> {
        let label = look.label.trim();
        let font = Font::Gothic.spec()?;
        ensure!(
            label.is_ascii() || !matches!(font, FontSpec::Standard(_)),
            "理由の文字に使う日本語フォントが見つかりません"
        );
        let ink = if look.fill == Fill::Black { 1. } else { 0. };
        let width = fonts::measure(&font, label, 1.)?;
        let mut doc = self.edit()?;
        let mut boxes: BTreeMap<usize, Vec<Rect>> = BTreeMap::new();
        for hit in areas {
            let corners = to_top(hit.bounds, self.size(hit.page)?);
            let [x0, y0, x1, y1] = corners;
            let area = Rect::new(x0, y0, x1, y1);
            let [x0, y0, x1, y1] = corners.map(f64::from);
            let (w, h) = (x1 - x0, y1 - y0);
            let taken = boxes.entry(hit.page).or_default();
            if taken.iter().any(|other| !other.intersect(&area).is_empty()) {
                continue;
            }
            let Some((size, column)) = fit([w, h], label.chars().count(), width) else {
                continue;
            };
            let middle = [(x0 + x1) / 2., (y0 + y1) / 2.];
            let ops = if column {
                let long = size * label.chars().count() as f64;
                let rect = [
                    middle[0] - size / 2.,
                    middle[1] - long / 2. - 0.1,
                    middle[0] + size / 2.,
                    middle[1] + long / 2. + 0.1,
                ];
                let look = Column {
                    font: &font,
                    size,
                    leading: 1.,
                    color: [ink; 3],
                };
                vertical::set(hit.page, label, rect, &look)?
            } else {
                // Darkline puts the baseline an ascent below the box's top, and Japanese letters
                // stand 0.88 em over it.
                let top = middle[1] + 0.38 * size - fonts::vertical_metrics(&font, size).0;
                vec![Op::AddText {
                    page: hit.page,
                    item: TextBox {
                        text: label.to_owned(),
                        rect: [x0, top, x1, 0.],
                        font: font.clone(),
                        size,
                        color: [ink; 3],
                        align: Align::Center,
                        ..TextBox::default()
                    },
                }]
            };
            for op in ops {
                doc.apply(op)?;
            }
            taken.push(area);
        }
        let bytes = write(&doc)?;
        let saved = self.reopen(&bytes)?;
        for (&page, boxes) in &boxes {
            let size = self.size(page)?;
            let (old, new) = (self.doc.text_page(page)?, saved.doc.text_page(page)?);
            let inside = |area: &Rect| {
                let chars = new.chars.iter().filter(|c| {
                    let r = c.quad.bbox();
                    let (x, y) = ((r.x0 + r.x1) / 2., (r.y0 + r.y1) / 2.);
                    area.x0 <= x && x <= area.x1 && area.y0 <= y && y <= area.y1
                });
                sorted(&chars.map(|c| c.c).collect::<String>())
            };
            let expected = sorted(label);
            ensure!(
                boxes.iter().all(|area| inside(area) == expected)
                    && fold(&new.text()).chars().count()
                        == fold(&old.text()).chars().count() + boxes.len() * expected.len(),
                "{} ページ目に理由の文字を正しく入れられません",
                page + 1
            );
            let places = areas.iter().filter(|hit| hit.page == page);
            let places: Vec<_> = places.map(|hit| hit.bounds).collect();
            ensure!(
                raster::alike_outside(
                    &self.render(page, SCALE)?,
                    &saved.render(page, SCALE)?,
                    &places,
                    size
                ),
                "{} ページ目の理由の文字が範囲からはみ出します",
                page + 1
            );
        }
        Ok((bytes, boxes.values().map(Vec::len).sum()))
    }
}
