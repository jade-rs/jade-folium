//! Text taken out of a page and set in its place, leaving the rest of the page as it is.
use crate::{Bounds, Pdf, inside, is_column, raster, same_sizes, squeeze, to_top, write};
use anyhow::{Result, ensure};
use folium_layout::Line;
use reader_ops::{
    edit::{
        self, Op,
        draw::{DrawItem, PaintStyle, ShapeCmd},
        redact,
    },
    pdf::doc::EditDoc,
};

impl Pdf {
    /// Operations that remove the text, and the pixels of a scan, under each area. Also returns
    /// the paper color behind each.
    pub(crate) fn erase(
        &self,
        doc: &EditDoc,
        page: usize,
        areas: &[Bounds],
    ) -> Result<(Vec<Op>, Vec<[u8; 3]>)> {
        let size = self.size(page)?;
        let image = self.render(page, 2.)?;
        let pictures: Vec<Bounds> = edit::page_images::list(doc, page)?
            .into_iter()
            .map(|picture| crate::from_top(picture.rect.map(|v| v as f32), size))
            .collect();
        let written = self.lines(page)?;
        let papers: Vec<_> = areas
            .iter()
            .map(|&area| raster::paper(&image, area, size, is_column(area)))
            .collect();
        let mut strips: Vec<Bounds> = Vec::new();
        let mut covers = Vec::new();
        for (&area, &paper) in areas.iter().zip(&papers) {
            // In a scan the letters are pixels, so the area is painted over. The pixels under it
            // are taken out up to a point from its edge, because those on the edge go whole.
            if pictures.iter().any(|&picture| overlap(picture, area)) {
                let [[x, y], [w, h]] = area;
                let inset = 1_f32.min(w / 4.).min(h / 4.);
                strips.push([[x + inset, y + inset], [w - 2. * inset, h - 2. * inset]]);
                covers.push(DrawItem {
                    shape: ShapeCmd::Rect {
                        rect: to_top(area, size).map(f64::from),
                        radius: 0.,
                    },
                    style: PaintStyle {
                        fill: Some(paper.map(|v| f64::from(v) / 255.)),
                        stroke: None,
                        ..PaintStyle::default()
                    },
                    rotate_deg: 0.,
                    clip_rect: None,
                    under: false,
                    ocg: None,
                });
            }
            // A thin strip through each line takes its letters out and leaves the rules around
            // them.
            strips.extend(written.iter().filter_map(|line| {
                let column = is_column(line.bounds);
                let mut area = area;
                if column {
                    area[1][0] += line.bounds[1][0] * 0.25;
                }
                crossing(core(line.bounds, column), area)
            }));
        }
        let mut ops = Vec::new();
        if !strips.is_empty() {
            let rects: Vec<_> = strips
                .iter()
                .map(|strip| to_top(*strip, size).map(f64::from))
                .collect();
            ops.push(Op::Redact {
                images: redact::images_under(doc, &[(page, rects.clone())])?,
                areas: vec![(page, rects)],
                fill: None,
                terms: Vec::new(),
                remove_hidden: false,
            });
        }
        if !covers.is_empty() {
            ops.push(Op::Draw {
                page,
                items: covers,
            });
        }
        Ok((ops, papers))
    }

    /// Set each line in its box in place of the text that was there. Rules, pictures and
    /// everything outside the boxes stay as they were.
    pub(crate) fn replace_lines(&self, pages: &[&[Line]]) -> Result<Vec<u8>> {
        let mut doc = self.edit()?;
        for (page, lines) in pages.iter().enumerate() {
            let size = self.size(page)?;
            ensure!(
                lines.iter().all(|line| inside(line.bounds, size)),
                "訳文の位置が不正です"
            );
            if lines.is_empty() {
                continue;
            }
            let areas: Vec<_> = lines.iter().map(|line| line.bounds).collect();
            let (mut ops, papers) = self.erase(&doc, page, &areas)?;
            for (line, paper) in lines.iter().zip(papers) {
                let gray = if raster::is_dark(paper) { 1. } else { 0. };
                ops.push(raster::fitted(page, line, size, gray)?);
            }
            for op in ops {
                doc.apply_unrecorded(op)?;
            }
        }
        let bytes = write(&doc)?;
        let saved = Self::open(bytes.clone())?;
        ensure!(
            same_sizes(&saved.sizes, &self.sizes),
            "PDF のページ寸法を保持できませんでした"
        );
        for (page, lines) in pages.iter().enumerate() {
            if lines.is_empty() {
                continue;
            }
            let areas: Vec<_> = lines
                .iter()
                .map(|line| {
                    let [[x, y], [w, h]] = line.bounds;
                    [[x - 1.5, y - 1.5], [w + 3., h + 3.]]
                })
                .collect();
            ensure!(
                raster::alike_outside(
                    &self.render(page, 1.)?,
                    &saved.render(page, 1.)?,
                    &areas,
                    self.sizes[page]
                ),
                "訳文の範囲の外が変わります"
            );
            for line in *lines {
                ensure!(
                    saved.reads(page, &line.text)?,
                    "訳文を PDF に書き込めませんでした"
                );
            }
        }
        Ok(bytes)
    }

    /// Whether the page's text holds `text`, whatever its line breaks and character widths.
    pub(crate) fn reads(&self, page: usize, text: &str) -> Result<bool> {
        let plain = |text: &str| squeeze(&folium_layout::folded(text));
        let found = plain(&folium_layout::plain_text(&self.lines(page)?));
        // A vertical column with turned letters is read in pieces, so its letters are counted.
        let wanted = plain(text);
        Ok(found.contains(&wanted) || {
            let mut left: Vec<char> = found.chars().collect();
            left.sort_unstable();
            let mut need: Vec<char> = wanted.chars().collect();
            need.sort_unstable();
            let mut have = left.into_iter();
            need.into_iter().all(|c| have.any(|h| h == c))
        })
    }
}

pub fn overlap([[ax, ay], [aw, ah]]: Bounds, [[bx, by], [bw, bh]]: Bounds) -> bool {
    ax < bx + bw && bx < ax + aw && ay < by + bh && by < ay + ah
}

/// The part of `strip` inside `area`, if its middle line is.
pub fn crossing(strip: Bounds, area: Bounds) -> Option<Bounds> {
    let [[x, y], [w, h]] = strip;
    let [[ax, ay], [aw, ah]] = area;
    let (left, right) = (x.max(ax), (x + w).min(ax + aw));
    let (bottom, top) = (y.max(ay), (y + h).min(ay + ah));
    let (cx, cy) = (x + w / 2., y + h / 2.);
    let held = if w >= h {
        (ay..=ay + ah).contains(&cy)
    } else {
        (ax..=ax + aw).contains(&cx)
    };
    (held && right > left && top > bottom).then_some([[left, bottom], [right - left, top - bottom]])
}

/// A strip holding the center of every letter. Stops in a column stand out to its right.
fn core([[x, y], [w, h]]: Bounds, column: bool) -> Bounds {
    if column {
        [[x + w * 0.3, y], [w * 0.95, h]]
    } else {
        [[x, y + h * 0.3], [w, h * 0.4]]
    }
}
