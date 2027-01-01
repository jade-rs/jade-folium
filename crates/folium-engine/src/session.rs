//! Edits to one document, with a single undo history for pages and their contents.
use crate::{
    Bounds, MAX_BYTES, MAX_PAGES, Pdf, SCALE, TextRun, from_top, inside, is_column, layer, raster,
    replace::{crossing, overlap},
    to_top, vertical, write,
};
use anyhow::{Context, Result, bail, ensure};
use folium_layout::Line;
use reader_core::CancelToken;
use reader_ops::{
    edit::{
        self, Op, OpResult, PlaceOpts,
        annots::{self, LineEnding},
        draw::{DrawItem, PaintStyle, ShapeCmd},
        fonts::{self, FontSpec, StandardFont, TextBox},
        forms,
        picture::ImageData,
    },
    pdf::doc::EditDoc,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::sync::{Arc, RwLock};

/// A file inside an edit: an image, a font or a PDF.
#[derive(Clone, PartialEq)]
pub struct Blob(pub Arc<Vec<u8>>);

impl std::fmt::Debug for Blob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Blob({} bytes)", self.0.len())
    }
}
impl From<Vec<u8>> for Blob {
    fn from(bytes: Vec<u8>) -> Self {
        Self(Arc::new(bytes))
    }
}
impl Serialize for Blob {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use base64::{Engine, prelude::BASE64_STANDARD};
        s.serialize_str(&BASE64_STANDARD.encode(&*self.0))
    }
}
impl<'de> Deserialize<'de> for Blob {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use base64::{Engine, prelude::BASE64_STANDARD};
        let text = String::deserialize(d)?;
        let bytes = BASE64_STANDARD.decode(text);
        Ok(bytes.map_err(serde::de::Error::custom)?.into())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Font {
    #[default]
    Gothic,
    Mincho,
    /// An installed family.
    Family(String),
    File(Blob),
}

#[cfg(target_os = "macos")]
const FAMILIES: [&[&str]; 2] = [
    &["Hiragino Sans", "Hiragino Kaku Gothic ProN"],
    &["Hiragino Mincho ProN"],
];
#[cfg(windows)]
const FAMILIES: [&[&str]; 2] = [
    &["Yu Gothic", "Meiryo", "MS Gothic"],
    &["Yu Mincho", "MS Mincho"],
];
#[cfg(not(any(target_os = "macos", windows)))]
const FAMILIES: [&[&str]; 2] = [
    &[
        "Noto Sans CJK JP",
        "Noto Sans JP",
        "IPAexGothic",
        "IPAGothic",
    ],
    &[
        "Noto Serif CJK JP",
        "Noto Serif JP",
        "IPAexMincho",
        "IPAMincho",
    ],
];

/// From one line of set text to the next, in ems.
pub const LEADING: f64 = 1.4;
/// Text that is set anew stays this far from the right edge of the page, in points.
pub const MARGIN: f32 = 24.;

/// The Japanese font of a program that no system lends one, such as a browser page.
static SUPPLIED: RwLock<Option<Blob>> = RwLock::new(None);

impl Font {
    /// Use this font file for Japanese text where the system has neither style installed.
    pub fn supply(file: Blob) -> Result<()> {
        let font = FontSpec::embedded(file.0.clone(), 0);
        ensure!(
            fonts::measure(&font, "あ漢", 10.).is_ok(),
            "日本語の文字があるフォントを選択してください"
        );
        *SUPPLIED.write().unwrap_or_else(|e| e.into_inner()) = Some(file);
        Ok(())
    }

    pub(crate) fn spec(&self) -> Result<FontSpec> {
        match self {
            Self::File(Blob(bytes)) => Ok(FontSpec::embedded(bytes.clone(), 0)),
            Self::Family(name) => self
                .family()
                .map(FontSpec::System)
                .with_context(|| format!("フォント「{name}」が見つかりません")),
            Self::Gothic | Self::Mincho => {
                if let Some(family) = self.family() {
                    return Ok(FontSpec::System(family));
                }
                // Without any, Latin text still works in the font every reader has.
                let supplied = SUPPLIED.read().unwrap_or_else(|e| e.into_inner()).clone();
                Ok(
                    supplied.map_or(FontSpec::Standard(StandardFont::Helvetica), |file| {
                        FontSpec::embedded(file.0, 0)
                    }),
                )
            }
        }
    }

    /// The installed family this font is drawn with, if it is one.
    pub fn family(&self) -> Option<String> {
        let families = match self {
            Self::File(_) => return None,
            Self::Family(name) => return reader_core::fonts::canonical_family(name),
            Self::Gothic => FAMILIES[0],
            Self::Mincho => FAMILIES[1],
        };
        families
            .iter()
            .find_map(|name| reader_core::fonts::canonical_family(name))
    }

    /// The font a PDF names if it is installed, or else the nearer of the two Japanese styles.
    pub fn like(name: &str) -> Self {
        let plain = name.split(['-', ',']).next().unwrap_or(name);
        if let Some(family) = [name, plain]
            .iter()
            .find_map(|name| reader_core::fonts::canonical_family(name))
        {
            return Self::Family(family);
        }
        let lower = name.to_lowercase();
        let serif = ["min", "明朝", "serif", "roman", "times", "ryumin", "song"];
        if serif.iter().any(|part| lower.contains(part)) && !lower.contains("sans") {
            Self::Mincho
        } else {
            Self::Gothic
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Style {
    pub font: Font,
    /// Points. Text that does not fit its box is refused, never cut.
    pub size: f32,
    /// RGB from 0 to 1.
    pub color: [f32; 3],
    pub align: Align,
    pub vertical: bool,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            font: Font::Gothic,
            size: 12.,
            color: [0.; 3],
            align: Align::Left,
            vertical: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Rect(Bounds),
    Ellipse(Bounds),
    Line { from: [f32; 2], to: [f32; 2] },
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
pub struct Ink {
    pub stroke: Option<[f32; 3]>,
    pub fill: Option<[f32; 3]>,
    pub width: f32,
}

/// An annotation, which readers list and can remove. Unlike a shape it is not page content.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    Highlight(Vec<Bounds>),
    Underline(Vec<Bounds>),
    StrikeOut(Vec<Bounds>),
    Frame(Bounds),
    Arrow {
        from: [f32; 2],
        to: [f32; 2],
    },
    /// A note's icon, by its upper left corner.
    Note([f32; 2]),
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldValue {
    Text(String),
    Checked(bool),
    /// One choice, by the text shown.
    Choice(String),
}

/// One step of the history. Pages count from zero in the document as it is at that step.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Edit {
    /// Keep these pages in this order. A page may repeat.
    Arrange(Vec<usize>),
    Rotate {
        page: usize,
        degrees: i32,
    },
    Crop {
        page: usize,
        bounds: Bounds,
    },
    /// Insert every page of another PDF before page `at`.
    InsertPdf {
        at: usize,
        file: Blob,
    },
    InsertBlank {
        at: usize,
        size: [f32; 2],
    },
    /// Change one run's words. Its font, size, color and left end stay.
    SetText {
        page: usize,
        run: usize,
        text: String,
    },
    /// Change a paragraph, given its lines, and break its lines again.
    SetParagraph {
        page: usize,
        lines: Vec<Bounds>,
        text: String,
    },
    /// Remove the text and image pixels under the areas, then set `text` in the box around them.
    Rewrite {
        page: usize,
        areas: Vec<Bounds>,
        text: String,
        style: Style,
    },
    AddText {
        page: usize,
        bounds: Bounds,
        text: String,
        style: Style,
    },
    ReplaceAll {
        find: String,
        with: String,
    },
    AddImage {
        page: usize,
        bounds: Bounds,
        image: Blob,
    },
    MoveImage {
        page: usize,
        index: usize,
        bounds: Bounds,
    },
    ReplaceImage {
        page: usize,
        index: usize,
        image: Blob,
    },
    RemoveImage {
        page: usize,
        index: usize,
    },
    Draw {
        page: usize,
        shape: Shape,
        ink: Ink,
    },
    AddMark {
        page: usize,
        mark: Mark,
        color: [f32; 3],
        note: String,
        id: String,
        date: String,
    },
    RemoveMark {
        page: usize,
        index: usize,
    },
    SetField {
        name: String,
        value: FieldValue,
    },
    /// Turn form fields into page content that can no longer be filled in.
    FlattenForm,
    /// `{page}` and `{pages}` are filled in.
    HeaderFooter {
        text: String,
        footer: bool,
        align: Align,
        size: f32,
        skip_first: bool,
    },
    /// A red seal: a ring with one to three columns of vertical text.
    Seal {
        page: usize,
        center: [f32; 2],
        diameter: f32,
        name: String,
    },
    /// Recognized lines as invisible, searchable text.
    TextLayer {
        page: usize,
        lines: Vec<Line>,
    },
}

impl Edit {
    pub fn mark(page: usize, mark: Mark, color: [f32; 3], note: impl Into<String>) -> Self {
        let (id, date) = annots::stamp();
        Self::AddMark {
            page,
            mark,
            color,
            note: note.into(),
            id,
            date,
        }
    }

    /// The page whose content this edit changes. None if it may change any page.
    pub fn page(&self) -> Option<usize> {
        match self {
            Self::Rotate { page, .. }
            | Self::Crop { page, .. }
            | Self::SetText { page, .. }
            | Self::SetParagraph { page, .. }
            | Self::Rewrite { page, .. }
            | Self::AddText { page, .. }
            | Self::AddImage { page, .. }
            | Self::MoveImage { page, .. }
            | Self::ReplaceImage { page, .. }
            | Self::RemoveImage { page, .. }
            | Self::Draw { page, .. }
            | Self::AddMark { page, .. }
            | Self::RemoveMark { page, .. }
            | Self::Seal { page, .. }
            | Self::TextLayer { page, .. } => Some(*page),
            Self::Arrange(_)
            | Self::InsertPdf { .. }
            | Self::InsertBlank { .. }
            | Self::ReplaceAll { .. }
            | Self::SetField { .. }
            | Self::FlattenForm
            | Self::HeaderFooter { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Picture {
    pub index: usize,
    pub bounds: Bounds,
    /// The reason it cannot be moved, only replaced or removed.
    pub fixed: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Note {
    pub index: usize,
    pub kind: String,
    pub bounds: Bounds,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    Text { multiline: bool },
    Check,
    Choice { options: Vec<String> },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Field {
    pub name: String,
    pub label: Option<String>,
    pub kind: FieldKind,
    pub value: String,
    pub page: Option<usize>,
    pub bounds: Option<Bounds>,
}

/// Where a page of the edited document comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// The original page. Inserted pages have none.
    pub origin: Option<usize>,
    /// Whether an edit changed the page itself.
    pub touched: bool,
}

struct Step {
    edit: Edit,
    pages: Vec<Place>,
    /// The file after this step. Dropped from old steps when the history grows large.
    file: Option<Arc<Vec<u8>>>,
}

struct Plan {
    ops: Vec<Op>,
    /// The page and the only areas on it that may look different. None if not limited.
    area: Option<(usize, Vec<Bounds>)>,
    /// Text that must be readable on a page of the result.
    expect: Vec<(usize, String)>,
}

/// Files kept for undoing. Steps beyond this are repeated from the original instead.
const MAX_HISTORY_BYTES: usize = 8 * MAX_BYTES;

/// The original file, the edits made to it, and the file they lead to.
/// Steps after `at` have been undone and can be redone.
pub struct Session {
    source: Arc<Vec<u8>>,
    steps: Vec<Step>,
    at: usize,
    file: Arc<Vec<u8>>,
    view: Pdf,
    doc: EditDoc,
}

struct Applied {
    file: Vec<u8>,
    view: Pdf,
    pages: Vec<Place>,
    fonts: Vec<String>,
}

impl Session {
    pub fn open(bytes: Vec<u8>) -> Result<Self> {
        let view = Pdf::open(bytes.clone())?;
        let doc = view.edit()?;
        ensure!(
            !doc.is_signed(),
            "電子署名のある PDF です。編集すると署名が無効になるため、編集できません"
        );
        let source = Arc::new(bytes);
        Ok(Self {
            file: source.clone(),
            source,
            steps: Vec::new(),
            at: 0,
            view,
            doc,
        })
    }

    /// Repeat recorded edits on the same original.
    pub fn restore(bytes: Vec<u8>, edits: Vec<Edit>) -> Result<Self> {
        let mut session = Self::open(bytes)?;
        for (at, edit) in edits.into_iter().enumerate() {
            session
                .apply(edit)
                .with_context(|| format!("{} 番目の編集を再現できません", at + 1))?;
        }
        Ok(session)
    }

    /// The document as it is now.
    pub fn view(&self) -> &Pdf {
        &self.view
    }
    pub fn original(&self) -> &Arc<Vec<u8>> {
        &self.source
    }
    /// The current document as a file. The original bytes if nothing was edited.
    pub fn file(&self) -> &Arc<Vec<u8>> {
        &self.file
    }
    pub fn edits(&self) -> impl Iterator<Item = &Edit> {
        self.steps[..self.at].iter().map(|step| &step.edit)
    }
    pub fn pages(&self) -> Vec<Place> {
        match self.steps[..self.at].last() {
            Some(step) => step.pages.clone(),
            None => (0..self.view.sizes().len())
                .map(|page| Place {
                    origin: Some(page),
                    touched: false,
                })
                .collect(),
        }
    }
    pub fn can_undo(&self) -> bool {
        self.at > 0
    }
    pub fn can_redo(&self) -> bool {
        self.at < self.steps.len()
    }

    /// Apply an edit, or leave the document as it was and say why.
    /// Returns the fonts that stand in for ones the text could not keep.
    pub fn apply(&mut self, edit: Edit) -> Result<Vec<String>> {
        let applied = self.run(&edit)?;
        self.doc = applied.view.edit()?;
        self.view = applied.view;
        self.file = Arc::new(applied.file);
        self.steps.truncate(self.at);
        self.steps.push(Step {
            edit,
            pages: applied.pages,
            file: Some(self.file.clone()),
        });
        self.at += 1;
        let mut kept = 0;
        for step in self.steps.iter_mut().rev() {
            kept += step.file.as_ref().map_or(0, |file| file.len());
            if kept > MAX_HISTORY_BYTES {
                step.file = None;
            }
        }
        Ok(applied.fonts)
    }

    pub fn undo(&mut self) -> Result<bool> {
        Ok(self.can_undo() && self.go(self.at - 1).map(|()| true)?)
    }

    pub fn redo(&mut self) -> Result<bool> {
        Ok(self.can_redo() && self.go(self.at + 1).map(|()| true)?)
    }

    fn go(&mut self, at: usize) -> Result<()> {
        let kept = match at.checked_sub(1) {
            None => Some(self.source.clone()),
            Some(last) => self.steps[last].file.clone(),
        };
        let file = match kept {
            Some(file) => file,
            None => {
                let edits = self.steps[..at].iter().map(|step| step.edit.clone());
                Self::restore(self.source.to_vec(), edits.collect())?.file
            }
        };
        let view = Pdf::open(file.to_vec())?;
        self.doc = view.edit()?;
        self.view = view;
        self.file = file;
        self.at = at;
        Ok(())
    }

    fn run(&self, edit: &Edit) -> Result<Applied> {
        if let Some((doc, pages)) = self.rearranged(edit)? {
            let file = write(&doc)?;
            let view = Pdf::open(file.clone())?;
            ensure!(
                view.sizes().len() == pages.len(),
                "編集後のページ数が一致しません"
            );
            return Ok(Applied {
                file,
                view,
                pages,
                fonts: Vec::new(),
            });
        }
        let plan = self.plan(edit)?;
        ensure!(!plan.ops.is_empty(), "変更する箇所がありません");
        let mut doc = self.view.edit()?;
        let mut fonts = Vec::new();
        let rewritten: Vec<usize> = plan
            .ops
            .iter()
            .filter_map(|op| match op {
                Op::EditText { page, .. } => Some(*page),
                _ => None,
            })
            .collect();
        for op in plan.ops {
            let result = doc
                .apply(op)
                .map_err(|e| anyhow::anyhow!("編集できませんでした（{}）", e.message))?;
            if let OpResult::Text(setting) = result {
                fonts.extend(setting.fallbacks.into_iter().map(|f| f.font));
            }
        }
        if let Edit::TextLayer { page, lines } = edit {
            let image = self.view.render(*page, SCALE)?;
            layer::settle(&mut doc, *page, lines, self.view.size(*page)?, &image)?;
        }
        fonts.sort();
        fonts.dedup();

        // Read the edited file again and compare the page with what it was.
        let file = write(&doc)?;
        let view = Pdf::open(file.clone())?;
        if let Some((page, areas)) = plan.area {
            ensure!(
                raster::alike_outside(
                    &self.view.render(page, 1.)?,
                    &view.render(page, 1.)?,
                    &areas,
                    self.view.size(page)?
                ),
                "編集した範囲の外も変わるため取り消しました"
            );
        }
        for (page, text) in plan.expect {
            ensure!(
                view.reads(page, &text)?,
                "編集した文字を保存後の PDF から読み取れません"
            );
        }
        let mut pages = self.pages();
        match (edit.page(), edit) {
            (Some(page), _) => pages[page].touched = true,
            (None, Edit::ReplaceAll { .. }) => {
                for page in rewritten {
                    pages[page].touched = true;
                }
            }
            (None, _) => pages.iter_mut().for_each(|place| place.touched = true),
        }
        Ok(Applied {
            file,
            view,
            pages,
            fonts,
        })
    }

    fn rearranged(&self, edit: &Edit) -> Result<Option<(EditDoc, Vec<Place>)>> {
        let count = self.view.sizes().len();
        let pick = |source, page| edit::Pick {
            source,
            page,
            rotate: 0,
        };
        let mut doc = self.view.edit()?;
        let mut places = self.pages();
        let new = Place {
            origin: None,
            touched: false,
        };
        let picks: Vec<_> = match edit {
            Edit::Arrange(pages) => {
                ensure!(
                    !pages.is_empty() && pages.iter().all(|&page| page < count),
                    "ページ番号が範囲外です"
                );
                places = pages.iter().map(|&page| places[page]).collect();
                pages.iter().map(|&page| pick(0, page)).collect()
            }
            Edit::InsertPdf { at, file } => {
                ensure!(*at <= count, "ページ番号が範囲外です");
                let other = Pdf::open(file.0.to_vec())?;
                let added = other.sizes().len();
                let source = doc.add_source(other.source()?);
                places.splice(at..at, vec![new; added]);
                let mut picks: Vec<_> = (0..count).map(|page| pick(0, page)).collect();
                picks.splice(at..at, (0..added).map(|page| pick(source, page)));
                picks
            }
            Edit::InsertBlank { at, size } => {
                ensure!(
                    *at <= count && size.iter().all(|v| (72. ..=4096.).contains(v)),
                    "追加するページの位置または寸法が無効です"
                );
                ensure!(count < MAX_PAGES, "200 ページを超えます");
                doc.apply(Op::InsertBlank {
                    at: *at,
                    count: 1,
                    size: size.map(f64::from),
                })?;
                places.insert(*at, new);
                return Ok(Some((doc, places)));
            }
            _ => return Ok(None),
        };
        ensure!(picks.len() <= MAX_PAGES, "200 ページを超えます");
        doc.apply(Op::SetPages {
            picks,
            options: edit::AssembleOptions::default(),
        })?;
        Ok(Some((doc, places)))
    }

    fn plan(&self, edit: &Edit) -> Result<Plan> {
        let pages = self.view.sizes().len();
        let wide = |bounds: &Bounds, pad: f32| -> Bounds {
            let [[x, y], [w, h]] = *bounds;
            [[x - pad, y - pad], [w + 2. * pad, h + 2. * pad]]
        };
        let one = |op, page, areas| Plan {
            ops: vec![op],
            area: Some((page, areas)),
            expect: Vec::new(),
        };
        Ok(match edit {
            Edit::Arrange(_) | Edit::InsertPdf { .. } | Edit::InsertBlank { .. } => unreachable!(),
            Edit::Rotate { page, degrees } => {
                self.view.size(*page)?;
                ensure!(
                    degrees % 90 == 0 && degrees % 360 != 0,
                    "回転は 90 度単位で指定してください"
                );
                Plan {
                    ops: vec![Op::Rotate {
                        pages: vec![*page],
                        degrees: *degrees,
                        absolute: false,
                    }],
                    area: None,
                    expect: Vec::new(),
                }
            }
            Edit::Crop { page, bounds } => {
                let rect = self.rect(*page, *bounds)?;
                ensure!(
                    bounds[1].iter().all(|&v| v >= 10.),
                    "切り抜く範囲が小さすぎます"
                );
                Plan {
                    ops: vec![Op::Crop {
                        boxes: vec![(*page, rect)],
                    }],
                    area: None,
                    expect: Vec::new(),
                }
            }
            Edit::SetText { page, run, text } => {
                one_line(text)?;
                let runs = self.runs(*page)?;
                let run = runs
                    .iter()
                    .find(|r| r.index == *run)
                    .context("編集する文字が見つかりません")?;
                if let Some(reason) = &run.blocked {
                    bail!("この文字は編集できません（{reason}）");
                }
                Plan {
                    area: Some((*page, vec![self.to_edge(*page, run.bounds)?])),
                    ops: vec![self.retext(*page, run, text)?],
                    expect: vec![(*page, text.clone())],
                }
            }
            Edit::SetParagraph { page, lines, text } => {
                ensure!(!text.trim().is_empty(), "段落を空欄にはできません");
                let rects = lines
                    .iter()
                    .map(|line| self.rect(*page, *line))
                    .collect::<Result<Vec<_>>>()?;
                if edit::text::block_text(&self.doc, *page, &rects).is_err() {
                    return self.set_paragraph(*page, lines, text);
                }
                Plan {
                    ops: vec![Op::EditBlock {
                        page: *page,
                        lines: rects,
                        text: text.clone(),
                        grow: edit::text::Grow::Push,
                    }],
                    area: None,
                    expect: vec![(*page, text.clone())],
                }
            }
            Edit::Rewrite {
                page,
                areas,
                text,
                style,
            } => {
                let (ops, area) = self.rewrite(*page, areas, text, style)?;
                Plan {
                    ops,
                    area: Some((*page, vec![wide(&area, 1.5_f32.max(style.size * 0.15))])),
                    expect: vec![(*page, text.clone())],
                }
            }
            Edit::AddText {
                page,
                bounds,
                text,
                style,
            } => {
                ensure!(!text.trim().is_empty(), "文字を入力してください");
                Plan {
                    ops: self.set(*page, *bounds, text, style)?,
                    area: Some((*page, vec![wide(bounds, 1.5_f32.max(style.size * 0.15))])),
                    expect: vec![(*page, text.clone())],
                }
            }
            Edit::ReplaceAll { find, with } => {
                ensure!(!find.is_empty(), "検索する文字を入力してください");
                one_line(with)?;
                let mut ops = Vec::new();
                let mut expect = Vec::new();
                for page in 0..pages {
                    let size = self.view.size(page)?;
                    for run in self.runs(page)? {
                        if run.blocked.is_none() && run.text.contains(find) {
                            let text = run.text.replace(find, with);
                            // A cropped page can hold text outside of what it shows.
                            if inside(run.bounds, size) {
                                expect.push((page, text.clone()));
                            }
                            ops.push(self.retext(page, &run, &text)?);
                        }
                    }
                }
                Plan {
                    ops,
                    area: None,
                    expect,
                }
            }
            Edit::AddImage {
                page,
                bounds,
                image,
            } => one(
                Op::AddImage {
                    page: *page,
                    rect: self.rect(*page, *bounds)?,
                    image: picture(image),
                    id: format!("folium-{}", self.at),
                    opts: PlaceOpts::default(),
                },
                *page,
                vec![wide(bounds, 1.)],
            ),
            Edit::MoveImage {
                page,
                index,
                bounds,
            } => one(
                Op::MovePageImage {
                    page: *page,
                    index: *index,
                    rect: self.rect(*page, *bounds)?,
                },
                *page,
                vec![wide(&self.image(*page, *index)?, 1.), wide(bounds, 1.)],
            ),
            Edit::ReplaceImage { page, index, image } => one(
                Op::ReplacePageImage {
                    page: *page,
                    index: *index,
                    image: picture(image),
                },
                *page,
                vec![wide(&self.image(*page, *index)?, 1.)],
            ),
            Edit::RemoveImage { page, index } => one(
                Op::RemovePageImage {
                    page: *page,
                    index: *index,
                },
                *page,
                vec![wide(&self.image(*page, *index)?, 1.)],
            ),
            Edit::Draw { page, shape, ink } => {
                let (shape, bounds) = self.shape(*page, shape)?;
                let item = DrawItem {
                    shape,
                    style: PaintStyle {
                        fill: ink.fill.map(rgb),
                        stroke: ink.stroke.map(rgb),
                        stroke_width: ink.width.into(),
                        ..PaintStyle::default()
                    },
                    rotate_deg: 0.,
                    clip_rect: None,
                    under: false,
                    ocg: None,
                };
                one(
                    Op::Draw {
                        page: *page,
                        items: vec![item],
                    },
                    *page,
                    vec![wide(&bounds, ink.width + 1.)],
                )
            }
            Edit::AddMark {
                page,
                mark,
                color,
                note,
                id,
                date,
            } => {
                let markup = annots::Markup {
                    shape: self.mark(*page, mark)?,
                    color: rgb(*color),
                    opacity: if matches!(mark, Mark::Highlight(_)) {
                        0.4
                    } else {
                        1.
                    },
                    width: 1.5,
                    contents: (!note.is_empty()).then(|| note.clone()),
                    ..annots::Markup::default()
                };
                Plan {
                    ops: vec![Op::AddMarkup {
                        page: *page,
                        markup,
                        id: id.clone(),
                        date: date.clone(),
                    }],
                    area: None,
                    expect: Vec::new(),
                }
            }
            Edit::RemoveMark { page, index } => {
                let annot = annots::list(&self.doc, *page)?
                    .get(*index)
                    .context("注釈が見つかりません")?
                    .annot;
                Plan {
                    ops: vec![Op::DeleteAnnots {
                        items: vec![(*page, annot)],
                    }],
                    area: None,
                    expect: Vec::new(),
                }
            }
            Edit::SetField { name, value } => self.set_field(name, value)?,
            Edit::FlattenForm => Plan {
                ops: vec![Op::FlattenForm { pages: None }],
                area: None,
                expect: Vec::new(),
            },
            Edit::HeaderFooter {
                text,
                footer,
                align,
                size,
                skip_first,
            } => {
                one_line(text)?;
                ensure!((4. ..=72.).contains(size), "文字の大きさが無効です");
                let mut plan = Plan {
                    ops: Vec::new(),
                    area: None,
                    expect: Vec::new(),
                };
                for page in usize::from(*skip_first)..pages {
                    let [w, h] = self.view.size(page)?;
                    let text = text
                        .replace("{pages}", &pages.to_string())
                        .replace("{page}", &(page + 1).to_string());
                    let y = if *footer { 18. } else { h - 18. - size * 1.3 };
                    let style = Style {
                        size: *size,
                        align: *align,
                        ..Style::default()
                    };
                    plan.ops.extend(self.set(
                        page,
                        [[28., y], [w - 56., size * 1.3]],
                        &text,
                        &style,
                    )?);
                    plan.expect.push((page, text));
                }
                plan
            }
            Edit::Seal {
                page,
                center: [cx, cy],
                diameter,
                name,
            } => self.seal(*page, [*cx, *cy], *diameter, name)?,
            Edit::TextLayer { page, lines } => {
                let size = self.view.size(*page)?;
                ensure!(
                    lines.iter().all(|line| inside(line.bounds, size)),
                    "OCR の位置が不正です"
                );
                Plan {
                    ops: vec![layer::op(*page, lines, size)],
                    area: Some((*page, Vec::new())),
                    expect: lines.iter().map(|l| (*page, l.text.clone())).collect(),
                }
            }
        })
    }

    fn rect(&self, page: usize, bounds: Bounds) -> Result<[f64; 4]> {
        let size = self.view.size(page)?;
        ensure!(inside(bounds, size), "指定した範囲がページの外にあります");
        Ok(to_top(bounds, size).map(f64::from))
    }

    /// From the left end of a run to the right edge of the page.
    fn to_edge(&self, page: usize, [[x, y], [w, h]]: Bounds) -> Result<Bounds> {
        let [width, _] = self.view.size(page)?;
        let pad = h * 0.4;
        Ok([
            [x - pad, y - pad],
            [(width - x).max(w) + 2. * pad, h + 2. * pad],
        ])
    }

    fn image(&self, page: usize, index: usize) -> Result<Bounds> {
        self.images(page)?
            .into_iter()
            .find(|image| image.index == index)
            .map(|image| image.bounds)
            .context("画像が見つかりません")
    }

    fn shape(&self, page: usize, shape: &Shape) -> Result<(ShapeCmd, Bounds)> {
        Ok(match shape {
            Shape::Rect(bounds) => (
                ShapeCmd::Rect {
                    rect: self.rect(page, *bounds)?,
                    radius: 0.,
                },
                *bounds,
            ),
            Shape::Ellipse(bounds) => (
                ShapeCmd::Ellipse {
                    rect: self.rect(page, *bounds)?,
                },
                *bounds,
            ),
            Shape::Line { from, to } => {
                let [from_top, to_top] = [self.point(page, *from)?, self.point(page, *to)?];
                let low = [from[0].min(to[0]), from[1].min(to[1])];
                let size = [(from[0] - to[0]).abs(), (from[1] - to[1]).abs()];
                (
                    ShapeCmd::Line {
                        from: from_top,
                        to: to_top,
                    },
                    [low, size],
                )
            }
        })
    }

    fn point(&self, page: usize, [x, y]: [f32; 2]) -> Result<[f64; 2]> {
        let [w, h] = self.view.size(page)?;
        ensure!(
            (0. ..=w).contains(&x) && (0. ..=h).contains(&y),
            "指定した位置がページの外にあります"
        );
        Ok([x.into(), (h - y).into()])
    }

    fn mark(&self, page: usize, mark: &Mark) -> Result<annots::Shape> {
        let rects = |areas: &[Bounds]| {
            ensure!(!areas.is_empty(), "範囲を選択してください");
            areas.iter().map(|area| self.rect(page, *area)).collect()
        };
        Ok(match mark {
            Mark::Highlight(areas) => annots::Shape::Highlight(rects(areas)?),
            Mark::Underline(areas) => annots::Shape::Underline(rects(areas)?),
            Mark::StrikeOut(areas) => annots::Shape::StrikeOut(rects(areas)?),
            Mark::Frame(bounds) => annots::Shape::Square(self.rect(page, *bounds)?),
            Mark::Arrow { from, to } => annots::Shape::Line {
                from: self.point(page, *from)?,
                to: self.point(page, *to)?,
                start_end: LineEnding::None,
                end_end: LineEnding::OpenArrow,
            },
            Mark::Note(at) => annots::Shape::Note(self.point(page, *at)?),
        })
    }

    /// More lines than the box holds run on below it if the paper there is blank.
    fn deepened(&self, page: usize, bounds: Bounds, text: &str, style: &Style) -> Result<Bounds> {
        let [[x, y], [w, h]] = bounds;
        if style.vertical {
            return Ok(bounds);
        }
        let (width, size) = (f64::from(w), f64::from(style.size));
        let lines = broken(text, &style.font.spec()?, size, width, width)?.len();
        let more = (size * (1.15 + (lines as f64 - 1.) * LEADING)) as f32 - h;
        if lines < 2 || more <= 0.5 || more > y {
            return Ok(bounds);
        }
        // The letters above may reach a little under their box.
        let below = [[x, y - more], [w, (more - style.size * 0.2).max(1.)]];
        let image = self.view.render(page, 2.)?;
        let blank = raster::uniform(&image, below, self.view.size(page)?).is_some();
        Ok(if blank {
            [[x, y - more], [w, h + more]]
        } else {
            bounds
        })
    }

    fn set(&self, page: usize, bounds: Bounds, text: &str, style: &Style) -> Result<Vec<Op>> {
        let rect = self.rect(page, bounds)?;
        let size = f64::from(style.size);
        ensure!((1. ..=400.).contains(&size), "文字の大きさが無効です");
        let font = style.font.spec()?;
        let color = rgb(style.color);
        if style.vertical {
            let look = vertical::Look {
                font: &font,
                size,
                leading: 1.5,
                color,
            };
            return vertical::set(page, text, rect, &look);
        }
        let [x0, y0, x1, y1] = rect;
        let lines = broken(text, &font, size, x1 - x0, x1 - x0)?.len();
        let height = size * (1.15 + (lines as f64 - 1.) * LEADING);
        // A single line may stand in a box as tight as its letters, such as the line it replaces.
        let over = height - (y1 - y0);
        let slack = if lines == 1 { size * 0.35 } else { 0.5 };
        ensure!(
            over <= slack,
            "文字が枠に収まりません。枠を広げるか、文字を小さくしてください"
        );
        // Japanese letters stand 0.88 em over the baseline and reach 0.12 em under it.
        let top = if lines == 1 && over > 0. {
            y1 - size
        } else {
            y0
        };
        // Darkline puts the first baseline an ascent below the box's top.
        let top = top + 0.88 * size - fonts::vertical_metrics(&font, size).0;
        Ok(vec![Op::AddText {
            page,
            item: TextBox {
                text: text.to_owned(),
                // Darkline drops lines below the box, so the height is checked above instead.
                rect: [x0, top, x1, 0.],
                font,
                size,
                line_height: LEADING,
                color,
                align: match style.align {
                    Align::Left => fonts::Align::Left,
                    Align::Center => fonts::Align::Center,
                    Align::Right => fonts::Align::Right,
                },
                ..TextBox::default()
            },
        }])
    }

    /// One line too long for its box runs on to the right if the paper there is blank, but not
    /// into the margin of the page.
    fn extended(&self, page: usize, bounds: Bounds, text: &str, style: &Style) -> Result<Bounds> {
        let [[x, y], [w, h]] = bounds;
        if style.vertical || style.align != Align::Left || h > style.size * 2. {
            return Ok(bounds);
        }
        let font = style.font.spec()?;
        let needed = fonts::measure(&font, text.trim_end(), style.size.into())? as f32 + 1.;
        let size = self.view.size(page)?;
        if text.trim_end().contains('\n') || needed <= w {
            return Ok(bounds);
        }
        let needed = needed.min((size[0] - MARGIN - x).max(w));
        // Stay clear of what comes next by a quarter of a letter.
        let next = [[x + w + 1., y], [needed - w + style.size * 0.25, h]];
        let blank = raster::uniform(&self.view.render(page, 2.)?, next, size).is_some();
        Ok([[x, y], [if blank { needed } else { w }, h]])
    }

    fn rewrite(
        &self,
        page: usize,
        areas: &[Bounds],
        text: &str,
        style: &Style,
    ) -> Result<(Vec<Op>, Bounds)> {
        ensure!(!areas.is_empty(), "範囲を選択してください");
        for area in areas {
            self.rect(page, *area)?;
        }
        ensure!(
            !self
                .notes(page)?
                .iter()
                .any(|note| areas.iter().any(|area| overlap(*area, note.bounds))),
            "注釈が重なっています。先に注釈を削除してください"
        );
        let (mut ops, _) = self.view.erase(&self.doc, page, areas)?;
        let mut area = union(areas);
        if !text.trim().is_empty() {
            area = self.extended(page, area, text, style)?;
            area = self.deepened(page, area, text, style)?;
            ops.extend(self.set(page, area, text, style)?);
        }
        Ok((ops, area))
    }

    fn seal(&self, page: usize, [cx, cy]: [f32; 2], diameter: f32, name: &str) -> Result<Plan> {
        const RED: [f32; 3] = [0.8, 0.1, 0.1];
        one_line(name)?;
        let letters = name.chars().count();
        ensure!(
            (1..=9).contains(&letters) && (12. ..=200.).contains(&diameter),
            "印影は 1〜9 文字、直径 12〜200 pt で指定してください"
        );
        let bounds = [
            [cx - diameter / 2., cy - diameter / 2.],
            [diameter, diameter],
        ];
        let width = diameter * 0.05;
        let ring = self.shape(
            page,
            &Shape::Ellipse([
                [bounds[0][0] + width, bounds[0][1] + width],
                [diameter - 2. * width; 2],
            ]),
        )?;
        let columns = letters.div_ceil(3).max(if letters == 4 { 2 } else { 1 });
        let rows = letters.div_ceil(columns);
        // The corners of the block of letters stay inside the ring.
        let em = f64::from(diameter) * 0.43 / (columns as f64 / 2.).hypot(rows as f64 / 2.);
        let font = Font::Mincho.spec()?;
        let [_, height] = self.view.size(page)?;
        let (cx, cy) = (f64::from(cx), f64::from(height - cy));
        let half = [columns as f64 * em / 2., rows as f64 * em / 2.];
        let mut ops = vec![Op::Draw {
            page,
            items: vec![DrawItem {
                shape: ring.0,
                style: PaintStyle {
                    stroke: Some(rgb(RED)),
                    stroke_width: width.into(),
                    ..PaintStyle::default()
                },
                rotate_deg: 0.,
                clip_rect: None,
                under: false,
                ocg: None,
            }],
        }];
        ops.extend(vertical::set(
            page,
            name,
            [cx - half[0], cy - half[1], cx + half[0], cy + half[1]],
            &vertical::Look {
                font: &font,
                size: em,
                leading: 1.,
                color: rgb(RED),
            },
        )?);
        Ok(Plan {
            ops,
            area: Some((page, vec![bounds])),
            expect: Vec::new(),
        })
    }

    fn set_field(&self, name: &str, value: &FieldValue) -> Result<Plan> {
        let fields = forms::fields(&self.doc);
        let field = fields
            .iter()
            .find(|field| field.name == name)
            .with_context(|| format!("入力欄「{name}」が見つかりません"))?;
        ensure!(!field.read_only, "入力欄「{name}」は変更できません");
        let mut expect = Vec::new();
        let value = match (&field.kind, value) {
            (forms::Kind::Text { password, .. }, FieldValue::Text(text)) => {
                ensure!(
                    field
                        .max_len
                        .is_none_or(|limit| text.chars().count() <= limit),
                    "入力欄「{name}」の文字数を超えています"
                );
                if !password {
                    expect.push(text.clone());
                }
                forms::Value::Text(text.clone())
            }
            (forms::Kind::Check, FieldValue::Checked(on)) => forms::Value::On(
                on.then(|| field.widgets.iter().find_map(|w| w.on.clone()))
                    .flatten(),
            ),
            (forms::Kind::Radio, FieldValue::Choice(choice)) => {
                ensure!(
                    field.widgets.iter().any(|w| w.on.as_ref() == Some(choice)),
                    "選択肢「{choice}」がありません"
                );
                forms::Value::On(Some(choice.clone()))
            }
            (
                forms::Kind::Combo { editable: false } | forms::Kind::List { .. },
                FieldValue::Choice(choice),
            ) => {
                let (export, _) = field
                    .options
                    .iter()
                    .find(|(_, shown)| shown == choice)
                    .with_context(|| format!("選択肢「{choice}」がありません"))?;
                forms::Value::Choice(vec![export.clone()])
            }
            (forms::Kind::Combo { editable: true }, FieldValue::Choice(choice)) => {
                let export = field.options.iter().find(|(_, shown)| shown == choice);
                forms::Value::Choice(vec![
                    export.map_or_else(|| choice.clone(), |(export, _)| export.clone()),
                ])
            }
            _ => bail!("入力欄「{name}」の種類と値が合いません"),
        };
        Ok(Plan {
            ops: vec![Op::SetFields {
                values: vec![(field.field, value)],
            }],
            area: None,
            expect: Vec::new(),
        })
    }

    /// The runs of text on a page as it is now.
    pub fn runs(&self, page: usize) -> Result<Vec<TextRun>> {
        self.view.text_runs(page)
    }

    /// Paragraphs that can be edited as a whole: the boxes of their lines and their words.
    pub fn paragraphs(&self, page: usize) -> Result<Vec<(Vec<Bounds>, String)>> {
        let size = self.view.size(page)?;
        let cancel = CancelToken::new();
        let pass = reader_export::Pass::sample(&self.view.doc, &cancel)?;
        let mut out = Vec::new();
        for block in reader_export::text_blocks(&self.view.doc, page, &pass, &cancel)? {
            let rects = block.lines.iter().map(|line| line.rect);
            let rects: Vec<_> = rects
                .map(|r| [r.x0, r.y0, r.x1, r.y1].map(f64::from))
                .collect();
            if block.line_only().is_none()
                && let Ok(text) = edit::text::block_text(&self.doc, page, &rects)
            {
                let lines = rects.iter().map(|r| from_top(r.map(|v| v as f32), size));
                out.push((lines.collect(), text));
            }
        }
        let lines = self.view.lines(page)?;
        let found = japanese_paragraphs(&lines);
        out.extend(found.into_iter().map(|lines| {
            let text = lines.iter().map(|line| line.text.as_str()).collect();
            (lines.iter().map(|line| line.bounds).collect(), text)
        }));
        Ok(out)
    }

    /// Darkline edits Japanese one line at a time, so its paragraphs are broken into lines here.
    /// Each line keeps its place and font. Lines added below take the nearest installed font.
    fn set_paragraph(&self, page: usize, lines: &[Bounds], text: &str) -> Result<Plan> {
        let mut runs = Vec::new();
        for line in lines {
            let mut held: Vec<_> = self
                .runs(page)?
                .into_iter()
                .filter(|run| !run.text.is_empty() && crossing(run.bounds, *line).is_some())
                .collect();
            held.sort_by(|a, b| a.bounds[0][0].total_cmp(&b.bounds[0][0]));
            if let Some(reason) = held.iter().find_map(|run| run.blocked.as_ref()) {
                bail!("この段落は編集できません（{reason}）");
            }
            ensure!(!held.is_empty(), "編集する文字が見つかりません");
            runs.push(held);
        }
        let first = &runs[0][0];
        let em = f64::from(first.size);
        let font = Font::like(&first.font);
        let spec = font.spec()?;
        let whole = union(lines);
        let right = whole[0][0] + whole[1][0];
        let left = lines.last().context("行がありません")?[0][0];
        let slack = first.size * 0.1;
        let broken = broken(
            text,
            &spec,
            em,
            f64::from(right - lines[0][0][0] + slack),
            f64::from(right - left + slack),
        )?;
        let mut ops = Vec::new();
        let mut expect = Vec::new();
        for (held, text) in runs.iter().zip(
            broken
                .iter()
                .map(String::as_str)
                .chain(std::iter::repeat("")),
        ) {
            for (i, run) in held.iter().enumerate() {
                let text = if i == 0 { text } else { "" };
                if run.text != text {
                    ops.push(self.retext(page, run, text)?);
                }
            }
        }
        // Run numbers count from the page's start, so later runs change first.
        ops.sort_by_key(|op| match op {
            Op::EditText { index, .. } => std::cmp::Reverse(*index),
            _ => unreachable!(),
        });
        expect.extend(broken.iter().map(|line| (page, line.clone())));
        let mut area = whole;
        if broken.len() > lines.len() {
            let leading = if lines.len() > 1 {
                (lines[0][0][1] - lines[lines.len() - 1][0][1]) / (lines.len() - 1) as f32
            } else {
                first.size * 1.6
            };
            let extra = (broken.len() - lines.len()) as f32;
            let bottom = whole[0][1] - extra * leading;
            ensure!(bottom >= 0., "段落がページの下端を越えます");
            let image = self.view.render(page, 2.)?;
            let size = self.view.size(page)?;
            let room = [
                [left, bottom],
                [right - left, extra * leading - first.size * 0.2],
            ];
            ensure!(
                raster::uniform(&image, room, size).is_some(),
                "段落の下に余白がありません。文を短くするか、下の内容を移してください"
            );
            let color = raster::ink(&image, lines[0], size).map(|v| f32::from(v) / 255.);
            let style = Style {
                font,
                size: first.size,
                color,
                ..Style::default()
            };
            for (k, text) in broken[lines.len()..].iter().enumerate() {
                let y = whole[0][1] - (k + 1) as f32 * leading;
                let bounds = [[left, y], [right - left + 2. * slack, first.size]];
                ops.extend(self.set(page, bounds, text, &style)?);
            }
            area = [
                [whole[0][0], bottom],
                [whole[1][0], whole[1][1] + extra * leading],
            ];
        }
        let pad = first.size * 0.5;
        let [[x, y], [w, h]] = area;
        Ok(Plan {
            ops,
            area: Some((
                page,
                vec![[[x - pad, y - pad], [w + 3. * pad, h + 2. * pad]]],
            )),
            expect,
        })
    }

    pub fn ink(&self, page: usize, bounds: Bounds) -> Result<[f32; 3]> {
        Ok(self.ink_and_paper(page, bounds)?[0])
    }

    /// The colors of a line's letters and of the paper behind them, for text set in their place.
    pub fn ink_and_paper(&self, page: usize, bounds: Bounds) -> Result<[[f32; 3]; 2]> {
        self.rect(page, bounds)?;
        let image = self.view.render(page, 2.)?;
        let size = self.view.size(page)?;
        let column = bounds[1][1] > bounds[1][0];
        let ink = raster::ink(&image, bounds, size);
        let paper = raster::paper(&image, bounds, size, column);
        Ok([ink, paper].map(|color| color.map(|v| f32::from(v) / 255.)))
    }

    /// Set a run's words. If its embedded font lacks one of them, the whole run takes the nearest
    /// installed font, so that one line never mixes two.
    fn retext(&self, page: usize, run: &TextRun, text: &str) -> Result<Op> {
        let search = edit::text::Search::Indexed;
        let covered = edit::text::coverage_for(&self.doc, page, run.index, text, search)?;
        let missing = !covered.fallbacks.is_empty() || !covered.refused.is_empty();
        Ok(Op::EditText {
            page,
            index: run.index,
            text: text.to_owned(),
            font: if missing {
                Some(Font::like(&run.font).spec()?)
            } else {
                None
            },
        })
    }

    pub fn images(&self, page: usize) -> Result<Vec<Picture>> {
        let size = self.view.size(page)?;
        Ok(edit::page_images::list(&self.doc, page)?
            .into_iter()
            .map(|image| Picture {
                index: image.index,
                bounds: from_top(image.rect.map(|v| v as f32), size),
                fixed: image.fixed,
            })
            .collect())
    }

    pub fn notes(&self, page: usize) -> Result<Vec<Note>> {
        let size = self.view.size(page)?;
        Ok(annots::list(&self.doc, page)?
            .into_iter()
            .enumerate()
            .map(|(index, annot)| Note {
                index,
                kind: annot.subtype,
                bounds: from_top(annot.rect.map(|v| v as f32), size),
                text: annot.markup.and_then(|m| m.contents).unwrap_or_default(),
            })
            .collect())
    }

    /// Form fields a person can fill in.
    pub fn fields(&self) -> Vec<Field> {
        forms::fields(&self.doc)
            .into_iter()
            .filter(|field| !field.read_only)
            .filter_map(|field| {
                let shown = |export: &String| {
                    let option = field.options.iter().find(|(value, _)| value == export);
                    option.map_or_else(|| export.clone(), |(_, shown)| shown.clone())
                };
                let value = match &field.value {
                    forms::Value::Text(text) => text.clone(),
                    forms::Value::On(on) => on.clone().unwrap_or_default(),
                    forms::Value::Choice(chosen) => {
                        chosen.iter().map(shown).collect::<Vec<_>>().join("、")
                    }
                };
                let kind = match field.kind {
                    forms::Kind::Text { multiline, .. } => FieldKind::Text { multiline },
                    forms::Kind::Check => FieldKind::Check,
                    forms::Kind::Radio => FieldKind::Choice {
                        options: field.widgets.iter().filter_map(|w| w.on.clone()).collect(),
                    },
                    forms::Kind::Combo { .. } | forms::Kind::List { .. } => FieldKind::Choice {
                        options: field.options.iter().map(|(_, s)| s.clone()).collect(),
                    },
                    _ => return None,
                };
                let widget = field.widgets.iter().find(|w| w.is_visible());
                let page = widget.and_then(|w| w.page);
                let size = page.and_then(|page| self.view.size(page).ok());
                Some(Field {
                    name: field.name,
                    label: field.label,
                    kind,
                    value,
                    page,
                    bounds: widget
                        .zip(size)
                        .map(|(w, size)| from_top(w.rect.map(|v| v as f32), size)),
                })
            })
            .collect()
    }
}

fn rgb(color: [f32; 3]) -> [f64; 3] {
    color.map(f64::from)
}

fn one_line(text: &str) -> Result<()> {
    ensure!(
        !text.chars().any(char::is_control),
        "1 行で入力してください"
    );
    Ok(())
}

/// The width and height in pixels of a PNG or JPEG file.
pub fn image_size(bytes: &[u8]) -> Option<[f32; 2]> {
    let pair = |at: usize, len: usize| -> Option<[f32; 2]> {
        let read = |at: usize| {
            let bytes = bytes.get(at..at + len)?;
            Some(bytes.iter().fold(0_u32, |n, &b| n << 8 | u32::from(b)) as f32)
        };
        Some([read(at)?, read(at + len)?])
    };
    let size = if bytes.starts_with(b"\x89PNG") {
        pair(16, 4)
    } else {
        let mut at = 2;
        loop {
            let marker = *bytes.get(at + 1)?;
            if bytes.get(..2)? != [0xff, 0xd8] || bytes[at] != 0xff || marker == 0xda {
                return None;
            }
            // Start of frame. C4, C8 and CC in the same range mean something else.
            if (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
                break pair(at + 5, 2).map(|[h, w]| [w, h]);
            }
            let len = bytes.get(at + 2..at + 4)?;
            at += 2 + usize::from(len[0]) * 256 + usize::from(len[1]);
        }
    };
    size.filter(|[w, h]| *w > 0. && *h > 0.)
}

fn picture(image: &Blob) -> ImageData {
    ImageData {
        name: if image.0.starts_with(&[0xff, 0xd8]) {
            "image.jpg"
        } else {
            "image.png"
        }
        .into(),
        bytes: image.0.clone(),
    }
}

fn union(areas: &[Bounds]) -> Bounds {
    let edge = |f: fn(&Bounds) -> f32, pick: fn(f32, f32) -> f32| {
        areas.iter().map(f).reduce(pick).unwrap_or_default()
    };
    let (x, y) = (edge(|a| a[0][0], f32::min), edge(|a| a[0][1], f32::min));
    let right = edge(|a| a[0][0] + a[1][0], f32::max);
    let top = edge(|a| a[0][1] + a[1][1], f32::max);
    [[x, y], [right - x, top - y]]
}

/// Break text into lines the way Darkline does: closing marks and small letters stay off the
/// head of a line and opening brackets off its end.
fn broken(text: &str, font: &FontSpec, size: f64, first: f64, rest: f64) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut from = 0;
        let mut fits = 0;
        for (to, _) in unicode_linebreak::linebreaks(paragraph) {
            let limit = |lines: &Vec<String>| if lines.is_empty() { first } else { rest };
            let width = |from: usize| fonts::measure(font, paragraph[from..to].trim_end(), size);
            if fits > from && width(from)? > limit(&lines) {
                lines.push(paragraph[from..fits].trim_end().to_owned());
                from = fits;
            }
            ensure!(
                width(from)? <= limit(&lines) + 0.5,
                "文字が枠に収まりません。枠を広げるか、文字を小さくしてください"
            );
            fits = to;
        }
        lines.push(paragraph[from..].trim_end().to_owned());
    }
    Ok(lines)
}

/// Consecutive lines set as one Japanese paragraph: the same size and left edge, evenly spaced,
/// every line but the last reaching the right margin.
fn japanese_paragraphs(lines: &[Line]) -> Vec<Vec<&Line>> {
    let wide = |line: &Line| {
        line.text
            .chars()
            .any(|c| ('\u{3040}'..='\u{9fff}').contains(&c))
    };
    let mut out: Vec<Vec<&Line>> = Vec::new();
    for line in lines.iter().filter(|l| wide(l) && !is_column(l.bounds)) {
        let [[x, y], [w, h]] = line.bounds;
        if let Some(block) = out.last_mut() {
            let [[px, py], [pw, ph]] = block[block.len() - 1].bounds;
            let [[fx, _], [fw, _]] = block[0].bounds;
            let step = py - y;
            let right = fx + fw;
            // Only the first line may be indented, by up to two letters.
            let indent = px - x;
            let aligned = if block.len() == 1 {
                (-0.3 * h..=2.3 * h).contains(&indent)
            } else {
                indent.abs() <= 0.3 * h
            };
            let even = block.len() < 2
                || (block[block.len() - 2].bounds[0][1] - py - step).abs() <= 0.2 * h;
            if (h - ph).abs() <= 0.12 * h
                && (h..=2.4 * h).contains(&step)
                && aligned
                && even
                // A bracket and the letters it holds on to can leave a gap this wide.
                && px + pw >= right.max(x + w) - 2.8 * h
            {
                block.push(line);
                continue;
            }
        }
        out.push(vec![line]);
    }
    out.retain(|block| block.len() > 1);
    out
}
