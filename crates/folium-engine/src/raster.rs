//! Page images and the PDFs rebuilt from them.
use crate::{Bounds, image, is_column, locked, to_top, write};
use anyhow::{Context, Result, ensure};
use folium_layout::Line;
use reader_core::Bitmap;
use reader_ops::{
    edit::{
        Op,
        blank::{insert_blank, new_blank},
        fonts::{FontSpec, StandardFont, TextBox, measure},
    },
    pdf::doc::EditDoc,
};

/// Rendered pages are opaque, so the alpha channel is dropped.
pub fn png(image: &Bitmap) -> Result<Vec<u8>> {
    let rgb: Vec<u8> = image
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder.write_header()?.write_image_data(&rgb)?;
    Ok(out)
}

/// Every pixel the area touches, as `[left, top, right, bottom]`.
fn pixels(image: &Bitmap, bounds: Bounds, size: [f32; 2]) -> [usize; 4] {
    let [x0, y0, x1, y1] = to_top(bounds, size);
    let (sx, sy) = (image.width as f32 / size[0], image.height as f32 / size[1]);
    let at = |v: f32, max: u32| (v.max(0.) as usize).min(max as usize);
    [
        at((x0 * sx).floor(), image.width),
        at((y0 * sy).floor(), image.height),
        at((x1 * sx).ceil(), image.width),
        at((y1 * sy).ceil(), image.height),
    ]
}

pub fn fill(image: &mut Bitmap, bounds: Bounds, size: [f32; 2], [r, g, b]: [u8; 3]) {
    let [left, top, right, bottom] = pixels(image, bounds, size);
    let stride = image.width as usize * 4;
    for row in image.data.chunks_exact_mut(stride).take(bottom).skip(top) {
        for pixel in row[left * 4..right * 4].as_chunks_mut::<4>().0 {
            pixel.copy_from_slice(&[r, g, b, 255]);
        }
    }
}

/// Whether the area has this color. The pixels along its edge can mix with the paper around it,
/// because the edge of an area need not fall between two pixels.
pub fn filled(image: &Bitmap, bounds: Bounds, size: [f32; 2], color: [u8; 3]) -> bool {
    let [left, top, right, bottom] = pixels(image, bounds, size);
    let inner = |from: usize, to: usize| {
        if to > from + 2 {
            (from + 1, to - 1)
        } else {
            (from, to)
        }
    };
    let ((left, right), (top, bottom)) = (inner(left, right), inner(top, bottom));
    let stride = image.width as usize * 4;
    left < right
        && top < bottom
        && image
            .data
            .chunks_exact(stride)
            .take(bottom)
            .skip(top)
            .all(|row| {
                row[left * 4..right * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| p.iter().zip(color).all(|(v, c)| v.abs_diff(c) <= 8))
            })
}

/// The color behind a line: the median of samples along its two long edges, which ignores
/// isolated strokes of ink.
pub fn paper(image: &Bitmap, bounds: Bounds, size: [f32; 2], column: bool) -> [u8; 3] {
    let [x0, y0, x1, y1] = to_top(bounds, size);
    let mut samples = [const { Vec::new() }; 3];
    for edge in [0.03, 0.97] {
        for i in 0..15 {
            let along = (i as f32 + 0.5) / 15.;
            let (tx, ty) = if column { (edge, along) } else { (along, edge) };
            let x = (x0 + (x1 - x0) * tx) / size[0] * image.width as f32;
            let y = (y0 + (y1 - y0) * ty) / size[1] * image.height as f32;
            let x = (x.max(0.) as usize).min(image.width as usize - 1);
            let y = (y.max(0.) as usize).min(image.height as usize - 1);
            let at = (y * image.width as usize + x) * 4;
            for (channel, values) in samples.iter_mut().enumerate() {
                values.push(image.data[at + channel]);
            }
        }
    }
    samples.map(|mut values| {
        values.sort_unstable();
        values[values.len() / 2]
    })
}

/// How much of each pixel along a line is drawn on, from 0 to 1: of each pixel column, or of each
/// row in a column of text. What runs through the whole line, such as a rule, is left out.
pub fn ink_along(image: &Bitmap, bounds: Bounds, size: [f32; 2], column: bool) -> Vec<f32> {
    let paper = paper(image, bounds, size, column);
    let [left, top, right, bottom] = pixels(image, bounds, size);
    let (wide, high) = (right - left, bottom - top);
    let difference = |along: usize, across: usize| {
        let (x, y) = if column {
            (left + across, top + along)
        } else {
            (left + along, top + across)
        };
        let at = (y * image.width as usize + x) * 4;
        let pixel = &image.data[at..at + 3];
        pixel.iter().zip(paper).map(|(v, p)| v.abs_diff(p)).max()
    };
    let (length, depth) = if column { (high, wide) } else { (wide, high) };
    let darkest = (0..length)
        .flat_map(|along| (0..depth).filter_map(move |across| difference(along, across)))
        .max();
    // Stains and the grain of a scan are not ink.
    let limit = (darkest.unwrap_or(0) / 3).max(24);
    let mut out: Vec<f32> = (0..length)
        .map(|along| {
            let drawn = (0..depth).filter(|&across| difference(along, across) > Some(limit));
            drawn.count() as f32 / depth.max(1) as f32
        })
        .collect();
    let mut sorted = out.clone();
    sorted.sort_by(f32::total_cmp);
    let always = sorted.get(length / 20).copied().unwrap_or(0.);
    out.iter_mut().for_each(|v| *v = (*v - always).max(0.));
    out
}

/// The color of the marks on the paper: the pixel furthest from the paper's color.
pub fn ink(image: &Bitmap, bounds: Bounds, size: [f32; 2]) -> [u8; 3] {
    let paper = paper(image, bounds, size, is_column(bounds));
    let [left, top, right, bottom] = pixels(image, bounds, size);
    let stride = image.width as usize * 4;
    let rows = image.data.chunks_exact(stride).take(bottom).skip(top);
    rows.flat_map(|row| row[left * 4..right * 4].as_chunks::<4>().0)
        .map(|p| [p[0], p[1], p[2]])
        .max_by_key(|p| {
            (0..3)
                .map(|c| u32::from(p[c].abs_diff(paper[c])))
                .sum::<u32>()
        })
        .unwrap_or_default()
}

pub fn is_dark([r, g, b]: [u8; 3]) -> bool {
    0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32 <= 127.
}

/// A new PDF with one image per page.
pub struct Pages {
    doc: EditDoc,
    sizes: Vec<[f64; 2]>,
}

impl Pages {
    pub fn new(sizes: &[[f32; 2]]) -> Result<Self> {
        let sizes: Vec<_> = sizes.iter().map(|s| s.map(f64::from)).collect();
        let mut doc = new_blank(1, *sizes.first().context("ページがありません")?)?;
        for (at, &size) in sizes.iter().enumerate().skip(1) {
            insert_blank(&mut doc, at, 1, size)?;
        }
        Ok(Self { doc, sizes })
    }

    pub fn add(&mut self, page: usize, bitmap: &Bitmap) -> Result<()> {
        let [w, h] = self.sizes[page];
        self.doc.apply_unrecorded(Op::AddImage {
            page,
            rect: [0., 0., w, h],
            image: image("page.png", png(bitmap)?),
            id: format!("page-{page}"),
            opts: locked(),
        })?;
        Ok(())
    }

    pub fn text(&mut self, page: usize, line: &Line, size: [f32; 2], gray: f64) -> Result<()> {
        self.doc.apply_unrecorded(fitted(page, line, size, gray)?)?;
        Ok(())
    }

    pub fn finish(self) -> Result<Vec<u8>> {
        write(&self.doc)
    }
}

/// Fit one line of text into its box. In a column, run it from top to bottom.
pub fn fitted(page: usize, line: &Line, size: [f32; 2], gray: f64) -> Result<Op> {
    let [x0, y0, x1, y1] = to_top(line.bounds, size).map(f64::from);
    let column = is_column(line.bounds) && line.text.chars().count() > 1;
    let (mut w, mut h) = (x1 - x0, y1 - y0);
    if column {
        (w, h) = (h, w);
    }
    let font = FontSpec::Standard(StandardFont::Helvetica);
    let width = measure(&font, &line.text, 1.)?;
    ensure!(width > 0., "訳文に表示できる文字がありません");
    // Ascent and descent of Japanese and Latin fallback fonts stay within 1.2 em.
    let em = 0.99 * (w / width).min(h / 1.2);
    // Centered on the box, then turned about its center.
    let (cx, cy) = ((x0 + x1) / 2., (y0 + y1) / 2.);
    let ascent = 0.718 * em;
    let top = cy + 0.35 * em - ascent;
    Ok(Op::AddText {
        page,
        item: TextBox {
            text: line.text.clone(),
            rect: [cx - w / 2., top, cx + w / 2., 2. * cy - top],
            font,
            size: em,
            color: [gray; 3],
            rotate_deg: if column { -90. } else { 0. },
            ..TextBox::default()
        },
    })
}

/// Whether two images differ only by shifts of up to one pixel. The outlines of small letters
/// are fitted to the pixel grid by a font's other letters, so the same words set in another
/// subset of the font move that much.
pub fn alike(a: &Bitmap, b: &Bitmap) -> bool {
    alike_outside(a, b, &[], [1.; 2])
}

/// `alike`, ignoring the pixels the areas touch.
pub fn alike_outside(a: &Bitmap, b: &Bitmap, areas: &[Bounds], size: [f32; 2]) -> bool {
    const TOLERANCE: u8 = 24;
    let [w, h] = [a.width as usize, a.height as usize];
    if a.data == b.data {
        return true;
    }
    let areas: Vec<_> = areas.iter().map(|area| pixels(a, *area, size)).collect();
    // A page can end within the outermost pixels, which are then drawn in part or not at all.
    let edge = |x: usize, y: usize| x == 0 || y == 0 || x + 1 == w || y + 1 == h;
    let ignored = |x: usize, y: usize| {
        let mut areas = areas.iter();
        edge(x, y)
            || areas.any(|&[left, top, right, bottom]| {
                (left..right).contains(&x) && (top..bottom).contains(&y)
            })
    };
    let near = |from: &Bitmap, to: &Bitmap| {
        (0..h).all(|y| {
            (0..w).all(|x| {
                let at = (y * w + x) * 4;
                from.data[at..at + 3] == to.data[at..at + 3]
                    || ignored(x, y)
                    || (0..3).all(|channel| {
                        let (mut low, mut high) = (255, 0);
                        for y in y.saturating_sub(1)..(y + 2).min(h) {
                            for x in x.saturating_sub(1)..(x + 2).min(w) {
                                let value = to.data[(y * w + x) * 4 + channel];
                                low = low.min(value);
                                high = high.max(value);
                            }
                        }
                        (low.saturating_sub(TOLERANCE)..=high.saturating_add(TOLERANCE))
                            .contains(&from.data[at + channel])
                    })
            })
        })
    };
    (a.width, a.height) == (b.width, b.height) && near(a, b) && near(b, a)
}

/// The area's color when no mark is visible in it.
pub fn uniform(image: &Bitmap, bounds: Bounds, size: [f32; 2]) -> Option<[u8; 3]> {
    const TOLERANCE: u8 = 12;
    let [left, top, right, bottom] = pixels(image, bounds, size);
    let (mut low, mut high) = ([255u8; 3], [0u8; 3]);
    let stride = image.width as usize * 4;
    for row in image.data.chunks_exact(stride).take(bottom).skip(top) {
        for pixel in row[left * 4..right * 4].as_chunks::<4>().0 {
            for channel in 0..3 {
                low[channel] = low[channel].min(pixel[channel]);
                high[channel] = high[channel].max(pixel[channel]);
            }
        }
    }
    (0..3)
        .all(|c| high[c] >= low[c] && high[c] - low[c] <= TOLERANCE)
        .then_some(low)
}

/// How alike the light and dark parts of an area are in two images of the same size, from -1 to
/// 1. `None` if the area of the first has nothing drawn in it.
pub fn likeness(a: &Bitmap, b: &Bitmap, bounds: Bounds, size: [f32; 2]) -> Option<f32> {
    if (a.width, a.height) != (b.width, b.height) || uniform(a, bounds, size).is_some() {
        return None;
    }
    let [left, top, right, bottom] = pixels(a, bounds, size);
    let light = |image: &Bitmap| -> Vec<f32> {
        let stride = image.width as usize * 4;
        let rows = image.data.chunks_exact(stride).take(bottom).skip(top);
        rows.flat_map(|row| row[left * 4..right * 4].as_chunks::<4>().0)
            .map(|p| 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32)
            .collect()
    };
    let (a, b) = (light(a), light(b));
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    let (ma, mb) = (mean(&a), mean(&b));
    let (mut ab, mut aa, mut bb) = (0., 0., 0.);
    for (a, b) in a.iter().zip(&b) {
        ab += (a - ma) * (b - mb);
        aa += (a - ma).powi(2);
        bb += (b - mb).powi(2);
    }
    // A flat second image shows nothing of the first.
    Some(if bb == 0. { 0. } else { ab / (aa * bb).sqrt() })
}
