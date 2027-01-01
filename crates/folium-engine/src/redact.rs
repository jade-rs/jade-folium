//! Take the selected areas out of the PDF and leave the rest of it as it was.
//!
//! The library that rewrites the page is not trusted with the result. Every step is written,
//! opened again and compared with what went in. When a check fails, all pages become images.
use crate::{
    Bounds, Fill, Hit, Leak, Look, Pdf, SCALE, clip,
    detect::{Kind, fold, kinds_in},
    fonts::{self, Used, dict_of, reach},
    from_top, inside, raster, same_sizes, to_top, write,
};
use anyhow::{Context, Result, bail, ensure};
use reader_core::{Bitmap, Rect, TextChar, decode_text_raw};
use reader_ops::{
    edit::{
        self, Op, OpResult,
        draw::{DrawItem, PaintStyle, ShapeCmd},
        outline::Entry,
    },
    inspect::{ExtractMode, Inspector, PixelData},
    pdf::{
        doc::EditDoc,
        obj::{Dict, Obj, Ref},
    },
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Mutex,
};

/// How the content under the areas was taken out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    /// Cut out of the page. The text around it can still be searched and copied.
    Removed,
    /// Every page became an image.
    Flattened,
}

#[derive(Clone, Debug)]
pub struct Redaction {
    pub bytes: Vec<u8>,
    pub method: Method,
    /// Why the content could not be cut out, when the pages became images without being asked to.
    pub reason: Option<String>,
    /// The areas as painted: grown to hold every character they cut through, to whole points.
    pub areas: Vec<Hit>,
    /// Pages where a removed word can still be read somewhere else.
    pub elsewhere: Vec<usize>,
    /// Text outside the areas that cannot be seen but can be copied, with its page.
    pub unseen: Vec<(usize, String)>,
    /// How many boxes hold the label. The others are too small for it.
    pub labels: usize,
}

/// A character this much inside an area belongs to it.
const SHARE: f32 = 0.25;

impl Pdf {
    /// Cut the areas out of the PDF, or make every page an image if that cannot be proven.
    pub fn redact(&self, hits: &[Hit]) -> Result<Redaction> {
        self.redact_with(hits, false, &Look::default())
    }

    /// `redact`, or `redact_as_images`, with boxes of this look.
    pub fn redact_with(&self, hits: &[Hit], as_images: bool, look: &Look) -> Result<Redaction> {
        look.check()?;
        let areas = self.cover(hits)?;
        let mut done = if as_images {
            self.flatten(areas, look.fill)?
        } else {
            match self.cut(&areas, look.fill) {
                Ok(done) => done,
                Err(error) => Redaction {
                    reason: Some(format!("{error:#}")),
                    ..self.flatten(areas, look.fill)?
                },
            }
        };
        if !look.label.trim().is_empty() {
            (done.bytes, done.labels) = self.reopen(&done.bytes)?.labeled(&done.areas, look)?;
        }
        Ok(done)
    }

    /// Rebuild every page as an image with the areas painted over, then inspect the result.
    /// Nothing of the original file's structure is copied.
    pub fn redact_as_images(&self, hits: &[Hit]) -> Result<Redaction> {
        self.redact_with(hits, true, &Look::default())
    }

    fn flatten(&self, areas: Vec<Hit>, fill: Fill) -> Result<Redaction> {
        let mut out = raster::Pages::new(&self.sizes)?;
        for (page, &size) in self.sizes.iter().enumerate() {
            let mut image = self.render(page, SCALE)?;
            for hit in areas.iter().filter(|hit| hit.page == page) {
                raster::fill(&mut image, hit.bounds, size, fill.rgb());
            }
            out.add(page, &image)?;
        }
        let bytes = out.finish()?;
        let saved = self.reopen(&bytes)?;
        for page in 0..self.sizes.len() {
            ensure!(
                saved.doc.text_page(page)?.chars.is_empty() && saved.doc.annots(page).is_empty(),
                "{} ページ目に文字または注釈が残っています",
                page + 1
            );
        }
        saved.verify(&areas, fill)?;
        Ok(Redaction {
            bytes,
            method: Method::Flattened,
            reason: None,
            areas,
            elsewhere: Vec::new(),
            unseen: Vec::new(),
            labels: 0,
        })
    }

    /// Require areas without text or annotations, and black pixels throughout each of them.
    /// This cannot detect areas nobody selected.
    pub fn verify_redaction(&self, hits: &[Hit]) -> Result<()> {
        self.verify(hits, Fill::Black)
    }

    fn verify(&self, hits: &[Hit], fill: Fill) -> Result<()> {
        for (page, areas) in self.by_page(hits)? {
            let size = self.sizes[page];
            let areas: Vec<Rect> = areas.iter().map(|area| rect(*area, size)).collect();
            let text = self.doc.text_page(page)?;
            ensure!(
                !text.chars.iter().any(|c| visible(c) && holds(&areas, c)),
                "{} ページ目の墨消し範囲に文字が残っています",
                page + 1
            );
            let touches = |[x0, y0, x1, y1]: [f32; 4]| {
                let note = Rect::new(x0, y0, x1, y1);
                areas.iter().any(|area| !area.intersect(&note).is_empty())
            };
            ensure!(
                !self.doc.annots(page).iter().any(|a| touches(a.rect)),
                "{} ページ目の墨消し範囲に注釈が残っています",
                page + 1
            );
            let image = self.render(page, SCALE)?;
            for area in &areas {
                let bounds = from_top([area.x0, area.y0, area.x1, area.y1], size);
                ensure!(
                    raster::filled(&image, bounds, size, fill.rgb()),
                    "{} ページ目の墨消し範囲に塗り残しがあります",
                    page + 1
                );
            }
        }
        Ok(())
    }

    /// Grow each area until it holds the characters it cuts through, then to whole points, so
    /// its edges tell less about the exact width of what was there.
    pub fn cover(&self, hits: &[Hit]) -> Result<Vec<Hit>> {
        let mut out = Vec::with_capacity(hits.len());
        self.by_page(hits)?;
        for hit in hits {
            let size = self.size(hit.page)?;
            let picked = rect(hit.bounds, size);
            let text = self.doc.text_page(hit.page)?;
            let glyphs = text.chars.iter().filter(|c| visible(c));
            let (chosen, others): (Vec<Rect>, Vec<Rect>) =
                glyphs.map(|c| c.quad.bbox()).partition(|glyph| {
                    share(glyph, &picked) >= SHARE || contains(&picked, middle(glyph))
                });
            let all = chosen.iter().fold(picked, |area, glyph| area.union(glyph));
            // An edge that is already whole must not move when the area is covered again.
            let mut area = Rect::new(
                (all.x0 + 0.01).floor(),
                (all.y0 + 0.01).floor(),
                (all.x1 - 0.01).ceil(),
                (all.y1 - 0.01).ceil(),
            );
            // A narrow letter beside the word can have its center in the last fraction of a point.
            let takes = |area: &Rect| {
                let area = area.inflate(0.1, 0.1);
                others.iter().any(|glyph| contains(&area, middle(glyph)))
            };
            if takes(&area) && !takes(&all) {
                for (from, to) in [(area.x0, area.x0 + 1.), (area.x1, area.x1 - 1.)] {
                    let less = if from == area.x0 {
                        Rect { x0: to, ..area }
                    } else {
                        Rect { x1: to, ..area }
                    };
                    let whole = chosen.iter().all(|glyph| contains(&less, middle(glyph)));
                    if whole && !takes(&less) {
                        area = less;
                        break;
                    }
                }
            }
            let area = clip(area, size).context("選択した候補の範囲が無効です")?;
            out.push(Hit {
                bounds: from_top(area, size),
                ..hit.clone()
            });
        }
        Ok(out)
    }

    fn by_page(&self, hits: &[Hit]) -> Result<BTreeMap<usize, Vec<Bounds>>> {
        ensure!(!hits.is_empty(), "墨消しする候補を選択してください");
        let mut pages: BTreeMap<usize, Vec<Bounds>> = BTreeMap::new();
        for hit in hits {
            ensure!(
                inside(hit.bounds, self.size(hit.page)?),
                "選択した候補の範囲が無効です"
            );
            pages.entry(hit.page).or_default().push(hit.bounds);
        }
        Ok(pages)
    }

    pub(crate) fn reopen(&self, bytes: &[u8]) -> Result<Self> {
        let saved = Self::open(bytes.to_vec())?;
        ensure!(
            same_sizes(&saved.sizes, &self.sizes),
            "PDF のページ寸法を保持できませんでした"
        );
        Ok(saved)
    }

    fn cut(&self, hits: &[Hit], fill: Fill) -> Result<Redaction> {
        let pages = self.by_page(hits)?;
        // Images are looked up in the file as it was opened, so form fields and notes have to be
        // part of a written page first.
        let mut doc = self.edit()?;
        inspectable(&doc, pages.keys().copied())?;
        // A sticky note is an icon that a viewer draws, so the page is compared without it.
        let note =
            |_: &EditDoc, item: &Dict| matches!(item.name(b"Subtype"), Some(b"Text" | b"Popup"));
        let unnoted = if drop_annotations(&mut doc, note)? {
            Some(self.reopen(&write(&doc)?)?)
        } else {
            None
        };
        let seen = unnoted.as_ref().unwrap_or(self);
        let flat = self.reopen(&seen.without_extras()?)?;
        let mut terms = self.words(&pages)?;
        terms.extend(flat.words(&pages)?);
        terms.sort_unstable();
        terms.dedup();
        let keys: Vec<String> = terms.iter().map(|t| fold(t)).filter(|t| tells(t)).collect();
        // A selected line can hold a name that is elsewhere on its own.
        let mut parts = keys.clone();
        parts.extend(terms.iter().flat_map(|t| parts_of(t)));
        parts.sort_unstable();
        parts.dedup();

        let mut doc = flat.edit()?;
        drop_links(&mut doc, &parts)?;
        let before = Used::read(&doc)?;
        // One page at a time: the library paints the areas of a call on the images of all its pages.
        for (&page, areas) in &pages {
            let size = self.sizes[page];
            for (i, areas) in by_line(areas).into_iter().enumerate() {
                // Where the edges of two areas are in line, the library keeps pieces without any
                // width and doubles them with each area. No neighbors have the same margin, which
                // is far less than a pixel.
                let margin = 0.002 * (i % 25) as f64;
                let areas = areas.into_iter().map(|a| {
                    let [x0, y0, x1, y1] = to_top(a, size).map(f64::from);
                    [x0 + margin, y0 + margin, x1 - margin, y1 - margin]
                });
                let areas = vec![(page, areas.collect::<Vec<_>>())];
                let images = edit::redact::images_under(&doc, &areas)?;
                ensure!(
                    images.is_empty() || !described(&doc, page),
                    "画像の説明文に、消した内容が残る可能性があります"
                );
                let done = doc.apply(Op::Redact {
                    areas,
                    images,
                    fill: None,
                    terms: if i == 0 { terms.clone() } else { Vec::new() },
                    remove_hidden: true,
                })?;
                ensure!(
                    matches!(done, OpResult::Redacted(_)),
                    "選択した範囲を消去できませんでした"
                );
            }
        }
        let mut outline = edit::outline::read(&doc);
        if blot(&mut outline, &parts) {
            doc.apply(Op::SetOutline { items: outline })?;
        }
        let after = Used::read(&doc)?;
        fonts::forget(&mut doc, &before, &after)?;
        let bare = self.reopen(&write(&doc)?)?;
        // Before a box is drawn over them, the areas have to be empty.
        let mut kept = BTreeMap::new();
        for (&page, areas) in &pages {
            bare.check_empty(page, areas)?;
            kept.insert(page, same_text(&flat, &bare, page, areas)?);
        }
        let hits: Vec<Hit> = hits
            .iter()
            .map(|hit| Hit {
                bounds: follow(hit.bounds, &kept[&hit.page], self.sizes[hit.page]),
                ..hit.clone()
            })
            .collect();

        let mut doc = bare.edit()?;
        for (&page, areas) in &self.by_page(&hits)? {
            let size = self.sizes[page];
            let items = areas
                .iter()
                .map(|&area| painted(area, size, fill))
                .collect();
            doc.apply(Op::Draw { page, items })?;
        }
        let bytes = write(&doc)?;
        let saved = self.reopen(&bytes)?;
        saved.verify(&hits, fill)?;
        for (page, &size) in self.sizes.iter().enumerate() {
            let none = Vec::new();
            let areas = pages.get(&page).unwrap_or(&none);
            let moved = same_text(&flat, &saved, page, areas)?
                .into_iter()
                .filter(|(from, to)| shift(from, to).iter().any(|by| by.abs() > 0.005))
                .flat_map(|(from, to)| [from, to])
                .map(|r| from_top([r.x0, r.y0, r.x1, r.y1], size));
            let boxes = hits.iter().filter(|hit| hit.page == page);
            // Ink can stand out of the box a font gives its character.
            let near = areas
                .iter()
                .copied()
                .chain(boxes.map(|hit| hit.bounds))
                .chain(moved)
                .map(|[[x, y], [w, h]]| [[x - 3., y - 3.], [w + 6., h + 6.]])
                .collect::<Vec<_>>();
            let scale = if areas.is_empty() { 1. } else { SCALE };
            let (before, after) = (seen.render(page, scale)?, saved.render(page, scale)?);
            ensure!(
                raster::alike_outside(&before, &after, &near, size),
                "{} ページ目の選択していない部分の見た目が変わります",
                page + 1
            );
        }
        if let Some(text) = strings(&saved.edit()?).into_iter().find(|s| {
            let text = fold(s);
            keys.iter().any(|key| text.contains(key.as_str()))
        }) {
            bail!(
                "消した語が、ページの外の情報（{} 文字）に残ります",
                text.chars().count()
            );
        }
        let mut elsewhere = Vec::new();
        for page in 0..self.sizes.len() {
            // The runs also have the text that clipping keeps from being shown.
            let runs: String = saved.text_runs(page)?.into_iter().map(|r| r.text).collect();
            let texts = [fold(&saved.doc.text_page(page)?.text()), fold(&runs)];
            let left = |key: &String| texts.iter().any(|text| text.contains(key.as_str()));
            if parts.iter().any(left) {
                elsewhere.push(page);
            }
        }
        let unseen = saved.audit()?.findings.into_iter().filter_map(|f| {
            matches!(f.kind, Leak::CoveredText | Leak::InvisibleText).then_some((f.page?, f.text))
        });
        Ok(Redaction {
            method: Method::Removed,
            reason: None,
            areas: hits,
            elsewhere,
            unseen: unseen.collect(),
            labels: 0,
            bytes,
        })
    }

    /// The PDF with fields and notes drawn into its pages, and without properties, scripts,
    /// attached files and the private data of other applications.
    fn without_extras(&self) -> Result<Vec<u8>> {
        let mut doc = self.edit()?;
        doc.apply(Op::Flatten {
            forms: true,
            annotations: true,
            pages: None,
        })?;
        doc.apply(Op::SetMetadata {
            changes: Vec::new(),
            clear: true,
            strip_xmp: true,
        })?;
        plain_masks(&mut doc);
        show_layers(&mut doc);
        for page in doc.pages() {
            let mut dict = doc.get_dict(page).context("PDF のページを読み取れません")?;
            for key in ["Metadata", "PieceInfo", "AA", "AF", "Thumb"] {
                dict.remove(key.as_bytes());
            }
            doc.set(page, Obj::Dict(dict));
        }
        let root = doc.root().context("PDF の目録を読み取れません")?;
        let mut catalog = doc.catalog().context("PDF の目録を読み取れません")?;
        for key in [
            "Metadata",
            "PieceInfo",
            "AA",
            "AF",
            "AcroForm",
            "Collection",
            "OpenAction",
            "SpiderInfo",
            // Describes images and annotations that may be gone, and leads to their originals.
            "StructTreeRoot",
            "MarkInfo",
            "OCProperties",
            // The rights that a signature gives end with the first change to the file.
            "Perms",
        ] {
            catalog.remove(key.as_bytes());
        }
        if let Some(Obj::Dict(mut names)) = doc.dget(&catalog, b"Names") {
            // Named places in the document are all that links need.
            names.0.retain(|(key, _)| key == b"Dests");
            catalog.set("Names", Obj::Dict(names));
        }
        doc.set(root, Obj::Dict(catalog));
        for (at, mut object) in reach(&doc, vec![root]) {
            let dict = match &mut object {
                Obj::Dict(dict) => dict,
                Obj::Stream(stream) => &mut stream.dict,
                _ => continue,
            };
            let count = dict.0.len();
            for key in ["Metadata", "PieceInfo", "AF", "OPI", "Alternates"] {
                dict.remove(key.as_bytes());
            }
            if dict.0.len() < count {
                doc.set(at, object);
            }
        }
        write(&doc)
    }

    /// The text inside each area, as it reads on each line.
    fn words(&self, pages: &BTreeMap<usize, Vec<Bounds>>) -> Result<Vec<String>> {
        let mut words = Vec::new();
        for (&page, areas) in pages {
            let text = self.doc.text_page(page)?;
            for &area in areas {
                let area = [rect(area, self.sizes[page])];
                for line in &text.lines {
                    let chars = &text.chars[line.chars.clone()];
                    for part in chars.split(|c| visible(c) && !holds(&area, c)) {
                        let word: String = part.iter().map(|c| c.c).collect();
                        if !word.trim().is_empty() {
                            words.push(word.trim().to_owned());
                        }
                    }
                }
            }
        }
        Ok(words)
    }

    /// Require every pixel inside the areas to be white paper, or black where an image was
    /// painted over, and those images to be black in the file itself.
    fn check_empty(&self, page: usize, areas: &[Bounds]) -> Result<()> {
        let size = self.sizes[page];
        let failed = || format!("{} ページ目の図や画像を安全に消去できません", page + 1);
        let inspector = Inspector::from_document(&self.doc).context("PDF を検査できません")?;
        let seen = Mutex::new(HashSet::new());
        let drawn = inspector.page_images(page, None, &seen)?;
        let areas: Vec<Rect> = areas.iter().map(|&area| rect(area, size)).collect();
        let under: Vec<_> = drawn
            .placements
            .iter()
            .filter(|p| {
                areas
                    .iter()
                    .any(|a| !a.intersect(&frame(p.quad)).is_empty())
            })
            .collect();
        if !under.is_empty() {
            let wanted: HashSet<&str> = under.iter().map(|p| p.image.as_str()).collect();
            let rest = drawn.images.iter().map(|image| image.id.clone());
            let rest = rest.filter(|id| !wanted.contains(id.as_str())).collect();
            let pixels = inspector
                .page_images(page, Some(ExtractMode::Decoded), &Mutex::new(rest))?
                .pixels;
            for placed in &under {
                let data = pixels.iter().find(|(id, _)| *id == placed.image);
                let Some((
                    _,
                    PixelData::Raw {
                        width,
                        height,
                        channels,
                        data,
                    },
                )) = data
                else {
                    bail!(failed());
                };
                let image = Samples {
                    size: [*width as usize, *height as usize],
                    channels: *channels as usize,
                    data,
                    quad: placed.quad,
                };
                ensure!(image.black_under(&areas), failed());
            }
        }
        let image = self.render(page, SCALE)?;
        let frames: Vec<Rect> = under.iter().map(|p| frame(p.quad)).collect();
        // A letter that stays can reach into an area from beside it, and out of its own box.
        let text = self.doc.text_page(page)?;
        let letters = text.chars.iter().filter(|c| visible(c));
        let letters: Vec<Rect> = letters.map(|c| c.quad.bbox()).collect();
        ensure!(blank(&image, &areas, &frames, &letters), failed());
        Ok(())
    }
}

/// An image's own pixels and the corners it is drawn between, clockwise from its top left.
struct Samples<'a> {
    size: [usize; 2],
    channels: usize,
    data: &'a [u8],
    quad: [[f32; 2]; 4],
}

impl Samples<'_> {
    fn black_under(&self, areas: &[Rect]) -> bool {
        let [w, h] = self.size;
        let [origin, right, _, down] = self.quad;
        if self.data.len() != w * h * self.channels {
            return false;
        }
        let colors = self.channels.div_ceil(2) * 2 - 1;
        self.data
            .chunks_exact(self.channels)
            .enumerate()
            .all(|(i, pixel)| {
                let (u, v) = (
                    ((i % w) as f32 + 0.5) / w as f32,
                    ((i / w) as f32 + 0.5) / h as f32,
                );
                let [x, y] = [0, 1].map(|axis| {
                    origin[axis]
                        + (right[axis] - origin[axis]) * u
                        + (down[axis] - origin[axis]) * v
                });
                !areas.iter().any(|a| contains(a, [x, y]))
                    || pixel[..colors].iter().all(|&c| c == 0)
            })
    }
}

fn blank(image: &Bitmap, areas: &[Rect], frames: &[Rect], letters: &[Rect]) -> bool {
    let near = |r: &Rect, [x, y]: [f32; 2], by: f32| contains(&r.inflate(by, by), [x, y]);
    let stride = image.width as usize * 4;
    areas.iter().all(|area| {
        // The pixels along the edge mix with what is next to them.
        let area = area.inflate(-1., -1.);
        // Some fonts have boxes far higher than their letters, so the middle has no exception.
        let margin = 0.3 * area.width().min(area.height());
        let core = area.inflate(-margin, -margin);
        let letters: Vec<_> = letters
            .iter()
            .map(|r| r.inflate(0.2 * r.height(), 0.2 * r.height()))
            .filter(|letter| !letter.intersect(&area).is_empty())
            .collect();
        let range = |from: f32, to: f32, max: u32| {
            (from * SCALE).ceil().max(0.) as usize
                ..((to * SCALE).floor() as usize).min(max as usize)
        };
        range(area.y0, area.y1, image.height).all(|y| {
            range(area.x0, area.x1, image.width).all(|x| {
                let pixel = &image.data[y * stride + x * 4..][..3];
                let at = [x, y].map(|v| (v as f32 + 0.5) / SCALE);
                pixel.iter().all(|&c| c >= 247)
                    || frames.iter().any(|f| {
                        near(f, at, 1.) && (!near(f, at, -1.) || pixel.iter().all(|&c| c <= 8))
                    })
                    || !contains(&core, at) && letters.iter().any(|letter| contains(letter, at))
            })
        })
    })
}

/// How far a character moved to the right and down.
fn shift(from: &Rect, to: &Rect) -> [f32; 2] {
    [to.x0 - from.x0, to.y0 - from.y0]
}

/// Require the characters outside the areas to be all there is now, and return where each was and
/// is. The gap a removed word leaves in its string is rounded up to a quarter of the letter size,
/// because its exact width would tell what the word was. The letters that follow in the string
/// move along the line by that much for each area, and by no more.
fn same_text(
    before: &Pdf,
    after: &Pdf,
    page: usize,
    areas: &[Bounds],
) -> Result<Vec<(Rect, Rect)>> {
    let size = before.sizes[page];
    let areas: Vec<Rect> = areas.iter().map(|&a| rect(a, size)).collect();
    let text = |pdf: &Pdf, areas: &[Rect]| -> Result<Vec<(char, Rect)>> {
        let text = pdf.doc.text_page(page)?;
        let chars = text.chars.iter();
        let chars = chars.filter(|c| visible(c) && !holds(areas, c));
        Ok(chars.map(|c| (c.c, c.quad.bbox())).collect())
    };
    let (before, after) = (text(before, &areas)?, text(after, &[])?);
    let failed = || {
        let page = page + 1;
        format!("{page} ページ目の選択していない文字が変わります")
    };
    ensure!(before.len() == after.len(), failed());
    // The sides along the line and across it.
    let by = |from: &Rect, to: &Rect| {
        let mut by = shift(from, to).map(f32::abs);
        by.sort_unstable_by(f32::total_cmp);
        by
    };
    let near = |from: &Rect, to: &Rect| {
        let [across, along] = by(from, to);
        let most = from.width().max(from.height()) * 0.25 * areas.len() as f32 + 0.1;
        across < 0.1 && along <= most
    };
    let mut pairs = before.iter().zip(&after);
    if pairs.all(|((a, from), (b, to))| a == b && near(from, to)) {
        let places = |list: Vec<(char, Rect)>| list.into_iter().map(|(_, place)| place);
        return Ok(places(before).zip(places(after)).collect());
    }
    // What is removed between columns that stand close together changes which of them look like
    // one line, and so the order. Then characters are paired by their place.
    let mut left: HashMap<char, Vec<Rect>> = HashMap::new();
    for (c, place) in after {
        left.entry(c).or_default().push(place);
    }
    // First those that stayed, so that no moved character takes the place of one of them.
    let (mut pairs, mut moved) = (Vec::new(), Vec::new());
    for (c, from) in before {
        let places = left.entry(c).or_default();
        match places.iter().position(|to| by(&from, to)[1] <= 0.1) {
            Some(at) => pairs.push((from, places.swap_remove(at))),
            None => moved.push((c, from)),
        }
    }
    for (c, from) in moved {
        let places = left.entry(c).or_default();
        let nearest = (0..places.len())
            .filter(|&i| near(&from, &places[i]))
            .min_by(|&i, &j| by(&from, &places[i])[1].total_cmp(&by(&from, &places[j])[1]))
            .with_context(failed)?;
        pairs.push((from, places.swap_remove(nearest)));
    }
    Ok(pairs)
}

/// The place of the gap that the content of an area left. Each word removed before it on its
/// line moved it a little, together with the letters beside it.
fn follow(area: Bounds, kept: &[(Rect, Rect)], size: [f32; 2]) -> Bounds {
    let was = rect(area, size);
    let sides = |r: &Rect| [[r.x0, r.x1], [r.y0, r.y1]];
    let mut now = sides(&was);
    for axis in [0, 1] {
        let ([low, high], [top, bottom]) = (sides(&was)[axis], sides(&was)[1 - axis]);
        // Letters farther away belong to another string.
        let reach = 1.5 * (bottom - top);
        let (mut before, mut after) = ((reach, 0.), (reach, None));
        for (from, to) in kept {
            let (at, by) = (middle(from), shift(from, to)[axis]);
            let [start, end] = sides(from)[axis];
            if at[1 - axis] <= top || bottom <= at[1 - axis] {
                continue;
            }
            if at[axis] <= low && low - end < before.0 {
                before = (low - end, by);
            } else if at[axis] >= high && start - high < after.0 {
                after = (start - high, Some(by));
            }
        }
        let high_by = after.1.unwrap_or(before.1);
        if [before.1, high_by] == [0.; 2] {
            continue;
        }
        // Inward, so that no center of a letter beside the gap comes to lie in the box.
        let moved = [(low + before.1).ceil(), (high + high_by).floor()];
        if moved[1] - moved[0] >= 2. {
            now[axis] = moved;
        }
    }
    let now = Rect::new(now[0][0], now[1][0], now[0][1], now[1][1]);
    clip(now, size).map_or(area, |now| from_top(now, size))
}

/// Whether any annotation was dropped.
fn drop_annotations(doc: &mut EditDoc, unwanted: impl Fn(&EditDoc, &Dict) -> bool) -> Result<bool> {
    let mut dropped = false;
    for page in doc.pages() {
        let mut dict = doc.get_dict(page).context("PDF のページを読み取れません")?;
        let Some(Obj::Array(list)) = doc.dget(&dict, b"Annots") else {
            continue;
        };
        let count = list.len();
        let keep = |item: &Obj| match doc.resolve(item) {
            Obj::Dict(item) => !unwanted(doc, &item),
            _ => false,
        };
        let kept: Vec<Obj> = list.into_iter().filter(keep).collect();
        if kept.len() == count {
            continue;
        }
        dropped = true;
        dict.set("Annots", Obj::Array(kept));
        doc.set(page, Obj::Dict(dict));
    }
    Ok(dropped)
}

/// Drop every annotation that is not a plain link, and the links that name a removed word.
fn drop_links(doc: &mut EditDoc, keys: &[String]) -> Result<()> {
    drop_annotations(doc, |doc, link| {
        let plain = match doc.dget(link, b"A") {
            Some(Obj::Dict(action)) => {
                matches!(action.name(b"S"), Some(b"URI" | b"GoTo")) && !action.has(b"Next")
            }
            Some(_) => false,
            None => link.has(b"Dest"),
        };
        let mut found = Vec::new();
        for key in [b"A".as_slice(), b"Contents", b"Dest"] {
            if let Some(value) = doc.dget(link, key) {
                own_strings(&value, &mut found);
            }
        }
        link.name(b"Subtype") != Some(b"Link")
            || !plain
            || found.iter().any(|s| {
                let text = fold(&percent_decoded(s));
                keys.iter().any(|key| text.contains(key.as_str()))
            })
    })?;
    Ok(())
}

/// Make every layer a nameless one that is always shown. What was hidden can then be checked, and
/// the comparison with the original fails if any of it is outside the areas.
fn show_layers(doc: &mut EditDoc) {
    fn show(object: &mut Obj) -> bool {
        match object {
            Obj::Dict(dict) if dict.is_type(b"OCG") || dict.is_type(b"OCMD") => {
                let mut layer = Dict::new();
                layer.set("Type", Obj::name(b"OCG"));
                layer.set("Name", Obj::Str(Vec::new()));
                *dict = layer;
                true
            }
            Obj::Dict(dict) => dict.0.iter_mut().fold(false, |any, (_, v)| show(v) | any),
            Obj::Stream(stream) => {
                let values = stream.dict.0.iter_mut();
                values.fold(false, |any, (_, v)| show(v) | any)
            }
            Obj::Array(list) => list.iter_mut().fold(false, |any, v| show(v) | any),
            _ => false,
        }
    }
    for (at, mut object) in reach(doc, doc.root().into_iter().collect()) {
        if show(&mut object) {
            doc.set(at, object);
        }
    }
}

/// Write soft masks whose values are reversed the usual way round. The library drops the
/// `/Decode [1 0]` of a mask it paints on, which turns the picture inside out.
fn plain_masks(doc: &mut EditDoc) {
    let mut masks = Vec::new();
    for (_, object) in fonts::reach(doc, doc.pages()) {
        each_dict(&object, &mut |dict| {
            if let Some(&Obj::Ref(mask)) = dict.get(b"SMask") {
                masks.push(mask);
            }
        });
    }
    masks.sort_unstable();
    masks.dedup();
    for at in masks {
        let Some(Obj::Stream(stream)) = doc.get(at) else {
            continue;
        };
        let Some(Obj::Array(range)) = doc.dget(&stream.dict, b"Decode") else {
            continue;
        };
        if range.iter().map(Obj::as_f64).eq([Some(1.), Some(0.)])
            && let Some(mut bytes) = fonts::decoded(doc, at)
        {
            bytes.iter_mut().for_each(|b| *b = !*b);
            fonts::replace(doc, at, bytes);
            if let Some(Obj::Stream(mut stream)) = doc.get(at) {
                stream.dict.remove(b"Decode");
                doc.set(at, Obj::Stream(stream));
            }
        }
    }
}

/// The areas of a page, line by line. The library cuts every area of a call out of each shape
/// and clip that one of them touches, and the pieces multiply. In the next call only the pieces
/// that it touches are cut again. Areas on one line stay together, because removing a word can
/// move the rest of its line a little.
fn by_line(areas: &[Bounds]) -> Vec<Vec<Bounds>> {
    let mut areas = areas.to_vec();
    areas.sort_by(|a, b| b[0][1].total_cmp(&a[0][1]));
    let mut out: Vec<Vec<Bounds>> = Vec::new();
    let mut bottom = f32::INFINITY;
    for area in areas {
        let [[_, y], [_, height]] = area;
        match out.last_mut() {
            Some(line) if y + height > bottom => line.push(area),
            _ => out.push(vec![area]),
        }
        bottom = y;
    }
    out
}

fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = bytes
            .get(at + 1..at + 3)
            .filter(|_| bytes[at] == b'%')
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        out.push(code.unwrap_or(bytes[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Every text string reachable from the document's root, outside the pages' content.
fn strings(doc: &EditDoc) -> Vec<String> {
    let mut out = Vec::new();
    for (_, object) in reach(doc, doc.root().into_iter().chain(doc.info_ref()).collect()) {
        // Glyph names, code maps and color tables are strings too, but never the text of a page.
        if !matches!(&object, Obj::Dict(d) if d.is_type(b"Font") || d.is_type(b"FontDescriptor")) {
            own_strings(&object, &mut out);
        }
    }
    out.into_iter().map(|s| percent_decoded(&s)).collect()
}

fn own_strings(object: &Obj, out: &mut Vec<String>) {
    let mut each = |dict: &Dict| {
        for (key, value) in &dict.0 {
            // The character set of a font is a list of glyph names.
            if ![&b"ColorSpace"[..], b"ID", b"CharSet"].contains(&key.as_slice()) {
                own_strings(value, out);
            }
        }
    };
    match object {
        Obj::Str(bytes) => out.push(decode_text_raw(bytes)),
        Obj::Dict(dict) => each(dict),
        Obj::Stream(stream) => each(&stream.dict),
        Obj::Array(items) => {
            // `[/Indexed base last table]` holds colors.
            if !matches!(items.first(), Some(Obj::Name(name)) if name == b"Indexed") {
                for item in items {
                    own_strings(item, out);
                }
            }
        }
        _ => {}
    }
}

/// Replace the removed words in the outline's titles. Whether any was there.
fn blot(entries: &mut [Entry], keys: &[String]) -> bool {
    let mut changed = false;
    for entry in entries {
        let title = fold(&entry.title);
        if keys.iter().any(|key| title.contains(key.as_str())) {
            let text = keys
                .iter()
                .fold(title, |t, key| t.replace(key.as_str(), "■"));
            entry.title = text;
            changed = true;
        }
        changed |= blot(&mut entry.children, keys);
    }
    changed
}

/// Refuse what the page can hide from the checks.
fn inspectable(doc: &EditDoc, pages: impl Iterator<Item = usize>) -> Result<()> {
    for page in pages {
        for object in on_page(doc, page) {
            let mut masks = Vec::new();
            each_dict(&object, &mut |dict| {
                // An image's own mask is a stream. One in a graphics state has a group.
                if let Some(Obj::Dict(mask)) = doc.dget(dict, b"SMask")
                    && let Some(&Obj::Ref(group)) = mask.get(b"G")
                {
                    masks.push(group);
                }
            });
            let image = |(_, object): (Ref, Obj)| {
                dict_of(&object).is_some_and(|d| d.name(b"Subtype") == Some(b"Image"))
            };
            ensure!(
                !reach(doc, masks).into_iter().any(image),
                "{} ページ目に、画像を使った透明の設定があります",
                page + 1
            );
        }
    }
    Ok(())
}

/// Everything a page draws with.
fn on_page(doc: &EditDoc, page: usize) -> Vec<Obj> {
    let Some(&at) = doc.pages().get(page) else {
        return Vec::new();
    };
    let mut next = Vec::new();
    let mut out: Vec<Obj> = doc.inherited(at, b"Resources").into_iter().collect();
    for resources in &out {
        resources.refs(&mut next);
    }
    if let Some(contents) = doc.get_dict(at).as_ref().and_then(|d| d.get(b"Contents")) {
        contents.refs(&mut next);
    }
    out.extend(reach(doc, next).into_iter().map(|(_, object)| object));
    out
}

/// Whether the page's content has text that stands for a picture.
fn described(doc: &EditDoc, page: usize) -> bool {
    on_page(doc, page).iter().any(|object| {
        let mut found = false;
        each_dict(object, &mut |dict| {
            found |= dict.has(b"Alt") || dict.has(b"ActualText");
        });
        // The page's own streams have no type. Those of images and fonts are not content.
        if let Obj::Stream(stream) = object
            && !found
            && matches!(stream.dict.name(b"Subtype"), None | Some(b"Form"))
            && !stream.dict.has(b"Length1")
        {
            let content = doc.stream_decoded(stream).unwrap_or_default();
            let names = |name: &[u8]| content.windows(name.len()).any(|w| w == name);
            found = names(b"/ActualText") || names(b"/Alt");
        }
        found
    })
}

fn each_dict(object: &Obj, each: &mut impl FnMut(&Dict)) {
    match object {
        Obj::Array(items) => items.iter().for_each(|item| each_dict(item, each)),
        _ => {
            if let Some(dict) = dict_of(object) {
                each(dict);
                for (_, value) in &dict.0 {
                    each_dict(value, each);
                }
            }
        }
    }
}

/// What a selected text says about someone, and its pieces when it is as short as a label and
/// its value.
fn parts_of(text: &str) -> Vec<String> {
    let named = kinds_in(text).into_iter();
    let named = named.filter(|(kind, _)| !matches!(kind, Kind::Date | Kind::Amount));
    let mut out: Vec<String> = named.map(|(_, text)| text).collect();
    let mark = |c: char| "：:、。，,；;（）()「」『』【】[]<>＜＞|｜/／\t".contains(c);
    let pieces: Vec<&str> = text.split(mark).filter(|t| !t.trim().is_empty()).collect();
    if pieces.len() <= 3 {
        out.extend(pieces.into_iter().map(str::to_owned));
    }
    let keys = out.iter().map(|part| fold(part));
    keys.filter(|part| tells(part)).collect()
}

/// Whether a removed word can be told apart from ordinary text elsewhere in the file. One letter
/// or a short number appears everywhere.
fn tells(key: &str) -> bool {
    let letters = key.chars().filter(|c| c.is_alphabetic()).count();
    letters >= 2 || key.chars().filter(|c| c.is_alphanumeric()).count() >= 4
}

fn painted(area: Bounds, size: [f32; 2], fill: Fill) -> DrawItem {
    DrawItem {
        shape: ShapeCmd::Rect {
            rect: to_top(area, size).map(f64::from),
            radius: 0.,
        },
        style: PaintStyle {
            fill: Some(fill.rgb().map(|v| f64::from(v) / 255.)),
            // The default is a black line around the shape.
            stroke: None,
            ..PaintStyle::default()
        },
        rotate_deg: 0.,
        clip_rect: None,
        under: false,
        ocg: None,
    }
}

fn rect(bounds: Bounds, size: [f32; 2]) -> Rect {
    let [x0, y0, x1, y1] = to_top(bounds, size);
    Rect::new(x0, y0, x1, y1)
}

fn frame(quad: [[f32; 2]; 4]) -> Rect {
    let axis = |i: usize| quad.map(|p| p[i]);
    let low = |v: [f32; 4]| v.into_iter().fold(f32::INFINITY, f32::min);
    let high = |v: [f32; 4]| v.into_iter().fold(f32::NEG_INFINITY, f32::max);
    Rect::new(low(axis(0)), low(axis(1)), high(axis(0)), high(axis(1)))
}

fn contains(area: &Rect, [x, y]: [f32; 2]) -> bool {
    area.x0 < x && x < area.x1 && area.y0 < y && y < area.y1
}

fn visible(c: &TextChar) -> bool {
    !c.synthetic && !c.c.is_whitespace()
}

fn holds(areas: &[Rect], c: &TextChar) -> bool {
    let at = middle(&c.quad.bbox());
    areas.iter().any(|area| contains(area, at))
}

fn middle(area: &Rect) -> [f32; 2] {
    let center = area.center();
    [center.x, center.y]
}

fn share(glyph: &Rect, area: &Rect) -> f32 {
    let common = glyph.intersect(area);
    let whole = glyph.width() * glyph.height();
    if common.is_empty() || whole <= 0. {
        0.
    } else {
        common.width() * common.height() / whole
    }
}
