//! PDF work without a UI, files or helper processes. Runs natively and in the browser.
//!
//! Pages are what a viewer shows: cropped, then rotated. Rectangles are
//! `[[left, bottom], [width, height]]` in points from the lower left of that page.
//! The underlying reader measures from the top left; only this crate converts.
use anyhow::{Context, Result, bail, ensure};
use folium_layout::Line;
use reader_core::{CancelToken, Document, Rect, RenderRequest, TextPage};
use reader_ops::{
    edit::{self, Op, PlaceOpts, scan::LayerWord},
    pdf::{
        doc::{EditDoc, SaveMode, SaveOptions},
        source::Source,
    },
};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, LazyLock};

mod audit;
mod export;
mod raster;
mod replace;
mod session;
mod vertical;
pub use audit::{Audit, Finding, Leak};
pub use export::Format;
pub use session::{
    Align, Blob, Edit, Field, FieldKind, FieldValue, Font, Ink, LEADING, MARGIN, Mark, Note,
    Picture, Place, Session, Shape, Style, image_size,
};

pub const MAX_BYTES: usize = 50 * 1024 * 1024;
pub const MAX_PAGES: usize = 200;
/// Pixels per point in every exported or recognized page image (144 dpi).
const SCALE: f32 = 2.;
const MAX_PIXELS: f64 = 160_000_000.;

/// `[[left, bottom], [width, height]]`.
pub type Bounds = [[f32; 2]; 2];

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Hit {
    pub page: usize,
    #[serde(default, skip_serializing)]
    pub text: String,
    pub bounds: Bounds,
}

#[derive(Clone, Debug)]
pub struct Index {
    pub pages: usize,
    pub sizes: Vec<[f32; 2]>,
    pub texts: Vec<String>,
    pub lines: Vec<Vec<Line>>,
    pub hits: Vec<Hit>,
}

/// One piece of text the PDF draws with a single operator, as an editor can replace it.
#[derive(Clone, Debug, Serialize)]
pub struct TextRun {
    pub index: usize,
    pub text: String,
    pub bounds: Bounds,
    pub font: String,
    pub size: f32,
    /// The reason this run cannot be edited.
    pub blocked: Option<String>,
}

/// An opened PDF. All operations read the same bytes.
pub struct Pdf {
    doc: Document,
    sizes: Vec<[f32; 2]>,
}

impl Pdf {
    pub fn open(bytes: Vec<u8>) -> Result<Self> {
        ensure!(
            bytes.len() <= MAX_BYTES,
            "50 MiB 以下の PDF を選択してください"
        );
        let doc = Document::from_bytes(bytes, None).map_err(|e| match e.kind {
            reader_core::ErrorKind::Encrypted => {
                anyhow::anyhow!("パスワード不要な PDF を選択してください")
            }
            _ => anyhow::anyhow!("PDF を開けません（{}）", e.message),
        })?;
        let pages = doc.page_count();
        ensure!(
            (1..=MAX_PAGES).contains(&pages),
            "1〜200 ページの PDF を選択してください"
        );
        let mut pixels = 0.;
        let sizes = doc
            .page_sizes()
            .into_iter()
            .map(|s| {
                let [w, h] = [s.w as f64, s.h as f64];
                pixels += (w * 2.).ceil() * (h * 2.).ceil();
                ensure!(
                    (1. ..=4096.).contains(&w)
                        && (1. ..=4096.).contains(&h)
                        && w * h <= 6_000_000.
                        && pixels <= MAX_PIXELS,
                    "ページサイズが大きすぎる PDF には対応していません"
                );
                Ok([s.w, s.h])
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self { doc, sizes })
    }

    pub fn sizes(&self) -> &[[f32; 2]] {
        &self.sizes
    }

    fn size(&self, page: usize) -> Result<[f32; 2]> {
        self.sizes
            .get(page)
            .copied()
            .context("ページ番号が範囲外です")
    }

    /// Read the text of every page, its lines, and the email addresses in it.
    pub fn index(&self) -> Result<Index> {
        let mut index = Index {
            pages: self.sizes.len(),
            sizes: self.sizes.clone(),
            texts: Vec::new(),
            lines: Vec::new(),
            hits: Vec::new(),
        };
        for (page, &size) in self.sizes.iter().enumerate() {
            let text = self.doc.text_page(page)?;
            ensure!(text.chars.len() <= 500_000, "ページの文字数が多すぎます");
            let lines = text_lines(&text, size);
            index.hits.extend(emails(&text, page, size));
            ensure!(index.hits.len() <= 5000, "メールアドレスの候補が多すぎます");
            index.texts.push(folium_layout::plain_text(&lines));
            index.lines.push(lines);
        }
        Ok(index)
    }

    /// The text of one page, line by line in reading order.
    pub fn lines(&self, page: usize) -> Result<Vec<Line>> {
        let text = self.doc.text_page(page)?;
        Ok(text_lines(&text, self.size(page)?))
    }

    fn render(&self, page: usize, scale: f32) -> Result<reader_core::Bitmap> {
        self.size(page)?;
        let image = self
            .doc
            .render(&RenderRequest::page(page, scale), &CancelToken::new())?;
        // A partly drawn page would pass for a complete one in a comparison or a redacted copy.
        ensure!(
            !image.truncated,
            "{} ページ目は複雑すぎるため描画できません",
            page + 1
        );
        Ok(image)
    }

    /// The page as PNG at 144 dpi.
    pub fn page_image(&self, page: usize) -> Result<Vec<u8>> {
        raster::png(&self.render(page, SCALE)?)
    }

    /// Whether two pages look the same, allowing for the font's fitting to the pixel grid.
    pub fn looks_like(&self, page: usize, other: &Self, other_page: usize) -> Result<bool> {
        Ok(raster::alike(
            &self.render(page, SCALE)?,
            &other.render(other_page, SCALE)?,
        ))
    }

    /// The page as PNG, with the given longer side in pixels.
    pub fn thumbnail(&self, page: usize, side: f32) -> Result<Vec<u8>> {
        let [w, h] = self.size(page)?;
        raster::png(&self.render(page, side / w.max(h))?)
    }

    fn check(&self, hits: &[Hit]) -> Result<()> {
        ensure!(!hits.is_empty(), "墨消しする候補を選択してください");
        for hit in hits {
            ensure!(
                inside(hit.bounds, self.size(hit.page)?),
                "選択した候補の範囲が無効です"
            );
        }
        Ok(())
    }

    /// Rebuild every page as an image with the areas painted black, then inspect the result.
    /// Nothing of the original file's structure is copied.
    pub fn redact(&self, hits: &[Hit]) -> Result<Vec<u8>> {
        self.check(hits)?;
        let mut out = raster::Pages::new(&self.sizes)?;
        for (page, &size) in self.sizes.iter().enumerate() {
            let mut image = self.render(page, SCALE)?;
            for hit in hits.iter().filter(|hit| hit.page == page) {
                raster::fill(&mut image, hit.bounds, size, [0; 3]);
            }
            out.add(page, &image)?;
        }
        let bytes = out.finish()?;
        let saved = Self::open(bytes.clone())?;
        ensure!(
            saved.sizes == self.sizes,
            "PDF のページ寸法を保持できませんでした"
        );
        saved.verify_redaction(hits)?;
        Ok(bytes)
    }

    /// Require pages without text or annotations, and black pixels throughout each area.
    /// This cannot detect areas nobody selected.
    pub fn verify_redaction(&self, hits: &[Hit]) -> Result<()> {
        self.check(hits)?;
        for (page, &size) in self.sizes.iter().enumerate() {
            ensure!(
                self.doc.text_page(page)?.chars.is_empty() && self.doc.annots(page).is_empty(),
                "{} ページ目に文字または注釈が残っています",
                page + 1
            );
            let mut areas = hits.iter().filter(|hit| hit.page == page).peekable();
            if areas.peek().is_none() {
                continue;
            }
            let image = self.render(page, SCALE)?;
            for hit in areas {
                ensure!(
                    raster::all_black(&image, hit.bounds, size),
                    "{} ページ目の墨消し範囲に黒以外の画素があります",
                    page + 1
                );
            }
        }
        Ok(())
    }

    /// Put each translated line in its source line's box, in the original's structure.
    /// A page whose content cannot be rewritten makes the copy a set of page images instead.
    pub fn translate(&self, pages: &[&[Line]]) -> Result<Vec<u8>> {
        ensure!(
            pages.len() == self.sizes.len(),
            "翻訳結果のページ数が一致しません"
        );
        self.replace_lines(pages)
            .or_else(|_| self.translate_images(pages))
    }

    fn translate_images(&self, pages: &[&[Line]]) -> Result<Vec<u8>> {
        let mut out = raster::Pages::new(&self.sizes)?;
        for (page, (lines, &size)) in pages.iter().zip(&self.sizes).enumerate() {
            let mut image = self.render(page, SCALE)?;
            let mut colors = Vec::with_capacity(lines.len());
            for line in *lines {
                ensure!(inside(line.bounds, size), "訳文の位置が不正です");
                let paper = raster::paper(&image, line.bounds, size, is_column(line.bounds));
                raster::fill(&mut image, line.bounds, size, paper);
                colors.push(if raster::is_dark(paper) { 1. } else { 0. });
            }
            out.add(page, &image)?;
            for (line, color) in lines.iter().zip(colors) {
                out.text(page, line, size, color)?;
            }
        }
        let bytes = out.finish()?;
        let saved = Self::open(bytes.clone())?;
        ensure!(
            saved.sizes == self.sizes,
            "PDF のページ寸法を保持できませんでした"
        );
        for (page, lines) in pages.iter().enumerate() {
            ensure!(
                lines.is_empty() || !saved.doc.text_page(page)?.chars.is_empty(),
                "訳文を PDF に書き込めませんでした"
            );
        }
        Ok(bytes)
    }

    fn source(&self) -> Result<Arc<Source>> {
        let file = self.doc.engine_file().context("PDF を編集できません")?;
        Ok(Arc::new(Source::from_engine(file, None, 0)?))
    }

    fn edit(&self) -> Result<EditDoc> {
        Ok(EditDoc::open(self.source()?))
    }

    /// Keep the listed original pages, in the listed order. A page may repeat.
    pub fn arrange(&self, pages: &[usize]) -> Result<Vec<u8>> {
        ensure!(
            (1..=MAX_PAGES).contains(&pages.len()),
            "1〜200 ページの PDF を選択してください"
        );
        let picks = pages
            .iter()
            .map(|&page| {
                self.size(page)?;
                Ok(edit::Pick {
                    source: 0,
                    page,
                    rotate: 0,
                })
            })
            .collect::<Result<_>>()?;
        let mut doc = self.edit()?;
        doc.apply(Op::SetPages {
            picks,
            options: edit::AssembleOptions::default(),
        })?;
        let bytes = write(&doc)?;
        let saved = Self::open(bytes.clone())?;
        ensure!(
            saved.sizes.len() == pages.len(),
            "編集後のページ数が一致しません"
        );
        for (at, &page) in pages.iter().enumerate() {
            ensure!(
                saved.sizes[at] == self.sizes[page]
                    && saved.doc.text_page(at)?.text() == self.doc.text_page(page)?.text(),
                "保存後の本文またはページサイズが原本と一致しません"
            );
        }
        Ok(bytes)
    }

    /// Add recognized lines as invisible, selectable text over the original pages.
    /// `None` leaves a page as it is. The appearance of every page is checked.
    pub fn searchable(&self, pages: &[Option<&[Line]>]) -> Result<Vec<u8>> {
        ensure!(
            pages.len() == self.sizes.len(),
            "OCR 結果のページ数が一致しません"
        );
        let mut doc = self.edit()?;
        for (page, lines) in pages.iter().enumerate() {
            let Some(lines) = lines else { continue };
            let size = self.sizes[page];
            let words = lines.iter().map(|line| layer_word(line, size)).collect();
            doc.apply(Op::AddTextLayer { page, words })?;
        }
        let bytes = write(&doc)?;
        let saved = Self::open(bytes.clone())?;
        ensure!(
            saved.sizes == self.sizes,
            "PDF のページ寸法を保持できませんでした"
        );
        for (page, lines) in pages.iter().enumerate() {
            let Some(lines) = lines else { continue };
            ensure!(
                self.render(page, 1.)?.data == saved.render(page, 1.)?.data,
                "{} ページ目の見た目が変わるため保存を中止しました",
                page + 1
            );
            let found = saved.doc.text_page(page)?.text();
            for line in *lines {
                ensure!(
                    squeeze(&found).contains(&squeeze(&line.text)),
                    "{} ページ目の文字を検索可能な形で保存できませんでした",
                    page + 1
                );
            }
        }
        Ok(bytes)
    }

    /// The runs of text on a page, in drawing order. Pass an index to `replace_text`.
    pub fn text_runs(&self, page: usize) -> Result<Vec<TextRun>> {
        let size = self.size(page)?;
        Ok(edit::text::runs(&self.edit()?, page)?
            .into_iter()
            .map(|run| TextRun {
                index: run.index,
                bounds: from_top(run.rect.map(|v| v as f32), size),
                text: run.text,
                font: run.font,
                size: run.size as f32,
                blocked: run.blocked,
            })
            .collect())
    }

    /// Replace one run of text inside the PDF. Returns the new file and the fonts substituted
    /// for characters the original font lacks.
    pub fn replace_text(
        &self,
        page: usize,
        index: usize,
        text: &str,
    ) -> Result<(Vec<u8>, Vec<String>)> {
        ensure!(
            !text.chars().any(char::is_control),
            "1 行で入力してください"
        );
        let run = self
            .text_runs(page)?
            .into_iter()
            .find(|run| run.index == index)
            .context("編集する文字が見つかりません")?;
        if let Some(reason) = run.blocked {
            bail!("この文字は編集できません（{reason}）");
        }
        let mut doc = self.edit()?;
        let edit::OpResult::Text(setting) = doc.apply(Op::EditText {
            page,
            index,
            text: text.to_owned(),
            font: None,
        })?
        else {
            bail!("文字を編集できませんでした");
        };
        let bytes = write(&doc)?;
        let saved = Self::open(bytes.clone())?;
        ensure!(
            saved.sizes == self.sizes
                && squeeze(&saved.doc.text_page(page)?.text()).contains(&squeeze(text)),
            "編集した文字を保存後の PDF から読み取れません"
        );
        let fonts = setting.fallbacks.into_iter().map(|f| f.font).collect();
        Ok((bytes, fonts))
    }
}

fn write(doc: &EditDoc) -> Result<Vec<u8>> {
    let bytes = doc.to_bytes(&SaveOptions {
        // Appending would leave replaced and removed objects in the file.
        mode: SaveMode::Rewrite,
        new_file: true,
        ..SaveOptions::default()
    })?;
    ensure!(
        bytes.len() <= MAX_BYTES,
        "保存後の PDF が 50 MiB を超えています"
    );
    Ok(bytes)
}

fn squeeze(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

fn from_top([x0, y0, x1, y1]: [f32; 4], [_, height]: [f32; 2]) -> Bounds {
    [[x0, height - y1], [x1 - x0, y1 - y0]]
}

/// `[left, top, right, bottom]` from the top left.
fn to_top([[x, y], [w, h]]: Bounds, [_, height]: [f32; 2]) -> [f32; 4] {
    [x, height - y - h, x + w, height - y]
}

fn clip(r: Rect, [w, h]: [f32; 2]) -> Option<[f32; 4]> {
    let r = r.intersect(&Rect::new(0., 0., w, h));
    (!r.is_empty()).then_some([r.x0, r.y0, r.x1, r.y1])
}

fn inside([[x, y], [w, h]]: Bounds, [width, height]: [f32; 2]) -> bool {
    const SLACK: f32 = 0.01;
    [x, y, w, h].iter().all(|v| v.is_finite())
        && w > 0.
        && h > 0.
        && x >= -SLACK
        && y >= -SLACK
        && x + w <= width + SLACK
        && y + h <= height + SLACK
}

/// OCR gives one box per line, so a tall narrow box holds a vertical column.
fn is_column([_, [w, h]]: Bounds) -> bool {
    h >= 2.5 * w
}

/// The page's lines in reading order. A gap wider than the line's height separates table cells.
fn text_lines(text: &TextPage, size: [f32; 2]) -> Vec<Line> {
    let mut out = Vec::new();
    for line in &text.lines {
        let height = line.bbox.height().min(line.bbox.width());
        let mut start = line.chars.start;
        let mut push = |range: std::ops::Range<usize>| {
            let content = text.text_range(range.clone()).trim().to_owned();
            let bounds = text
                .range_rects(range)
                .into_iter()
                .reduce(|a, b| a.union(&b))
                .and_then(|r| clip(r, size));
            if let (false, Some(bounds)) = (content.is_empty(), bounds) {
                out.push(Line {
                    text: content,
                    bounds: from_top(bounds, size),
                });
            }
        };
        for i in line.chars.clone() {
            let char = &text.chars[i];
            let gap = char.quad.bbox();
            if char.c == ' ' && gap.width().max(gap.height()) > height {
                push(start..i);
                start = i + 1;
            } else if i > start && is_stop(char.c) {
                // In a column set from a horizontal font, a stop overlaps the cell above it.
                let before = text.chars[i - 1].quad.bbox();
                if gap.y0 - before.y0 > 0.25 * height && gap.x0 - before.x0 > 0. {
                    push(start..i);
                    start = i;
                }
            }
        }
        push(start..line.chars.end);
    }
    in_order(join_columns(out))
}

/// Text arrives in the order it is drawn, and an edited line is drawn last. Put a line that was
/// drawn out of turn next to the one right above or below it.
fn in_order(lines: Vec<Line>) -> Vec<Line> {
    // Whether `b` is the next line under `a`.
    let follows = |a: &Line, b: &Line| {
        let ([[ax, ay], [aw, ah]], [[bx, by], [bw, bh]]) = (a.bounds, b.bounds);
        let height = ah.max(bh);
        !is_column(a.bounds)
            && !is_column(b.bounds)
            && (0.6 * height..=3.5 * height).contains(&(ay - by))
            && (ax - bx).abs() <= 2.3 * height
            && ax.max(bx) < (ax + aw).min(bx + bw)
    };
    let mut out: Vec<Line> = Vec::with_capacity(lines.len());
    for line in lines {
        let [_, y] = line.bounds[0];
        let slack = line.bounds[1][1] * 0.5;
        let below = |other: &Line| other.bounds[0][1] < y - slack;
        let at = out
            .iter()
            .rposition(|above| follows(above, &line))
            .map(|i| i + 1)
            .filter(|&i| i < out.len() && out[i..].iter().all(below))
            .or_else(|| {
                let mut at = out.iter().position(|under| follows(&line, under))?;
                // The rest of a table row stays to the right.
                while at > 0
                    && (out[at - 1].bounds[0][1] - y).abs() <= slack
                    && out[at - 1].bounds[0][0] > line.bounds[0][0]
                {
                    at -= 1;
                }
                Some(at)
            });
        out.insert(at.unwrap_or(out.len()), line);
    }
    out
}

fn is_stop(c: char) -> bool {
    matches!(c, '、' | '。' | '，' | '．')
}

/// Vertical text arrives as one line per character, top to bottom. Join each column.
/// Its cells touch, while the lines of horizontal text leave a gap between them. A comma or a
/// full stop drawn from a horizontal font sits up and right of its cell.
fn join_columns(lines: Vec<Line>) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    let mut em = 0.;
    for line in lines {
        let [[x, y], [w, h]] = line.bounds;
        if let Some(column) = out.last_mut() {
            let [[left, bottom], [width, height]] = column.bounds;
            let gap = bottom - (y + h);
            let japanese =
                |text: &str| text.chars().any(|c| ('\u{3040}'..='\u{9fff}').contains(&c));
            let mark = line.text.chars().count() == 1 && line.text.ends_with(is_stop);
            if mark
                && (0. ..=0.85 * em).contains(&(x - left))
                && (-0.85 * em..=-0.4 * em).contains(&gap)
            {
                column.text.push_str(&line.text);
                column.bounds = [[left, bottom - em], [width, height + em]];
                continue;
            }
            if width.max(w) <= em * 1.25
                && (left + width / 2. - x - w / 2.).abs() <= em * 0.25
                && (-0.4 * em..=0.3 * em).contains(&gap)
                && (japanese(&column.text) || japanese(&line.text))
            {
                let right = (left + width).max(x + w);
                let left = left.min(x);
                column.text.push_str(&line.text);
                column.bounds = [[left, y], [right - left, bottom + height - y]];
                continue;
            }
        }
        em = w.min(h);
        out.push(line);
    }
    out
}

static EMAIL: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"[A-Za-z0-9_!#$%&'*+/=?^`{|}~-]+(?:\.[A-Za-z0-9_!#$%&'*+/=?^`{|}~-]+)*@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,63}",
    )
    .unwrap()
});

fn emails(text: &TextPage, page: usize, size: [f32; 2]) -> Vec<Hit> {
    let mut hits = Vec::new();
    for line in &text.lines {
        let content: String = text.chars[line.chars.clone()].iter().map(|c| c.c).collect();
        for found in EMAIL.find_iter(&content) {
            let start = line.chars.start + content[..found.start()].chars().count();
            let end = start + found.as_str().chars().count();
            let Some(area) = text
                .range_rects(start..end)
                .into_iter()
                .reduce(|a, b| a.union(&b))
            else {
                continue;
            };
            let area = area.inflate(2., 2.);
            // Whole points, so the painted edge does not reveal the exact width of the text.
            let area = Rect::new(
                area.x0.floor(),
                area.y0.floor(),
                area.x1.ceil(),
                area.y1.ceil(),
            );
            if let Some(bounds) = clip(area, size) {
                hits.push(Hit {
                    page,
                    text: found.as_str().to_owned(),
                    bounds: from_top(bounds, size),
                });
            }
        }
    }
    hits
}

/// The box a line is written into, by the corners of its text: top left, top right, bottom
/// right, bottom left. A column is laid on its side, reading downward, because viewers search
/// and copy it as one line only if its characters follow a common baseline.
fn layer_word(line: &Line, size: [f32; 2]) -> LayerWord {
    let [x0, y0, x1, y1] = to_top(line.bounds, size).map(f64::from);
    let quad = if is_column(line.bounds) {
        [[x1, y0], [x1, y1], [x0, y1], [x0, y0]]
    } else {
        [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
    };
    LayerWord {
        text: line.text.clone(),
        quad,
    }
}

fn image(name: &str, bytes: Vec<u8>) -> edit::picture::ImageData {
    edit::picture::ImageData {
        name: name.to_owned(),
        bytes: Arc::new(bytes),
    }
}

fn locked() -> PlaceOpts {
    PlaceOpts {
        locked: true,
        ..PlaceOpts::default()
    }
}
