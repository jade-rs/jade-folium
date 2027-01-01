use super::*;
use crate::search::Face;
use folium::{
    compare,
    layout::Line,
    pdf::{guarded, thumbnails},
};
use folium_check::{Finding, Kind, amounts, misreadings};
use folium_edit::{
    Align, Edit as Change, Editor, Field, FieldKind, FieldValue, Font, Format, Ink, LEADING,
    MARGIN, Mark, Note, Picture, Place, Shape, Style, TextRun, image_size,
};
use gpui::{Bounds, Point};
use std::{cell::Cell, path::Path, rc::Rc};

type Area = [[f32; 2]; 2];

const RED: [f32; 3] = [0.8, 0.1, 0.1];
const YELLOW: [f32; 3] = [1., 0.87, 0.2];
const COLORS: [(&str, [f32; 3]); 4] = [
    ("黒", [0.; 3]),
    ("赤", RED),
    ("青", [0.1, 0.25, 0.7]),
    ("白", [1.; 3]),
];

/// What the user picked on the page.
#[derive(Clone)]
enum Target {
    Text {
        areas: Vec<Area>,
        /// The run to change when the text keeps its style.
        run: Option<usize>,
        paragraph: bool,
    },
    /// Dragged from the first point to the second.
    Area([f32; 2], [f32; 2]),
    /// New text, typed from this top left corner.
    Box([f32; 2]),
    Picture(Picture),
    Note(Note),
    Field(Field),
}

/// Text typed where it stands on the page, in points from the page's bottom left.
pub(crate) struct OnPage {
    left: f32,
    /// The top of the first row.
    top: f32,
    width: f32,
    size: f32,
    row: f32,
    /// Takes line breaks. Otherwise Enter ends typing.
    pub(crate) breaks: bool,
}

/// What to do once the text being typed is in the document.
#[derive(Clone, Copy)]
enum Next {
    Pick([f32; 2]),
    Act(Edit),
}

impl Target {
    fn areas(&self) -> Vec<Area> {
        match self {
            Self::Text { areas, .. } => areas.clone(),
            Self::Area(a, b) => vec![spanned(*a, *b)],
            Self::Box([x, y]) => vec![[[*x, *y], [0.; 2]]],
            Self::Picture(picture) => vec![picture.bounds],
            Self::Note(note) => vec![note.bounds],
            Self::Field(field) => field.bounds.into_iter().collect(),
        }
    }
}

/// The document as it is now, read once after each change.
struct Shown {
    file: Arc<Vec<u8>>,
    places: Vec<Place>,
    sizes: Vec<[f32; 2]>,
    /// Decoded ahead, so that the page does not turn blank after each change.
    image: Arc<RenderImage>,
    lines: Vec<Line>,
    runs: Vec<TextRun>,
    paragraphs: Vec<(Vec<Area>, String)>,
    pictures: Vec<Picture>,
    notes: Vec<Note>,
    fields: Vec<Field>,
    can_undo: bool,
    can_redo: bool,
}

impl Shown {
    fn read(
        editor: &Editor,
        page: usize,
        decode: impl FnOnce(Image) -> anyhow::Result<Arc<RenderImage>>,
    ) -> anyhow::Result<Self> {
        guarded(|| {
            let (view, session) = (editor.view(), editor.session());
            Ok(Self {
                file: editor.file().clone(),
                places: editor.pages(),
                sizes: view.sizes().to_vec(),
                image: decode(Image::from_bytes(ImageFormat::Png, view.page_image(page)?))?,
                lines: view.lines(page)?.to_vec(),
                // A page whose content cannot be taken apart can still be drawn on.
                runs: session.runs(page).unwrap_or_default(),
                paragraphs: session.paragraphs(page).unwrap_or_default(),
                pictures: session.images(page).unwrap_or_default(),
                notes: session.notes(page).unwrap_or_default(),
                fields: session.fields(),
                can_undo: editor.can_undo(),
                can_redo: editor.can_redo(),
            })
        })
    }
}

struct Inputs {
    text: Entity<SearchInput>,
    find: Entity<SearchInput>,
    with: Entity<SearchInput>,
    margin: Entity<SearchInput>,
}

pub(crate) struct Draft {
    /// Away while a job works on it.
    editor: Option<Editor>,
    shown: Shown,
    thumbs: Vec<Option<Arc<Image>>>,
    page: usize,
    zoom: usize,
    inputs: Inputs,
    target: Option<Target>,
    /// The target's text on the page, and as it was put into the input.
    before: String,
    loaded: String,
    /// Behind the target's letters.
    paper: [f32; 3],
    bold: bool,
    next: Option<Next>,
    style: Style,
    /// The style of the picked text before the user changed anything.
    picked: Style,
    drag: Option<([f32; 2], [f32; 2])>,
    frame: Rc<Cell<Bounds<Pixels>>>,
    findings: Option<Vec<Finding>>,
    discarding: bool,
}

#[derive(Clone, Copy)]
pub(crate) enum Edit {
    Open,
    Select(usize),
    Zoom(usize),
    Clear,
    Undo,
    Redo,
    Move(usize),
    Duplicate,
    Remove,
    Rotate(i32),
    Blank,
    Insert,
    Split(bool),
    Export,
    Convert(Format),
    Discard(bool),
    Apply,
    AddText,
    Delete,
    Family(bool),
    Resize(bool),
    Color(usize),
    Align(Align),
    Vertical,
    Mark(Marking),
    Image,
    Scale(bool),
    Seal,
    Crop,
    Choose(usize),
    Flatten,
    ReplaceAll,
    Margin(bool),
    TextLayer,
    Check,
    Finding(usize),
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Marking {
    Highlight,
    Underline,
    Strike,
    Note,
    Frame,
    Arrow,
    Rect,
    Ellipse,
    Line,
}

fn spanned(a: [f32; 2], b: [f32; 2]) -> Area {
    let low = [a[0].min(b[0]), a[1].min(b[1])];
    [low, [(a[0] - b[0]).abs(), (a[1] - b[1]).abs()]]
}

fn holds(area: Area, [x, y]: [f32; 2]) -> bool {
    let [[ax, ay], [w, h]] = area;
    (ax..=ax + w).contains(&x) && (ay..=ay + h).contains(&y)
}

/// The largest box of the picture's proportions in the middle of an area.
fn fitted([[x, y], [w, h]]: Area, [iw, ih]: [f32; 2]) -> Area {
    let scale = (w / iw).min(h / ih);
    let (iw, ih) = (iw * scale, ih * scale);
    [[x + (w - iw) / 2., y + (h - ih) / 2.], [iw, ih]]
}

impl Draft {
    fn text(&self, cx: &App) -> String {
        self.inputs.text.read(cx).query().to_owned()
    }

    /// Where the target's text is typed on the page, unless only the panel can take it.
    pub(crate) fn on_page(&self, cx: &App) -> Option<OnPage> {
        let style = &self.style;
        let restyled = self.restyled(cx);
        Some(match self.target.as_ref()? {
            Target::Text {
                areas, paragraph, ..
            } if !style.vertical && !self.picked.vertical => {
                let (first, last) = (areas[0], areas[areas.len() - 1]);
                let left = areas.iter().map(|a| a[0][0]).fold(f32::MAX, f32::min);
                let right = areas.iter().map(|a| a[0][0] + a[1][0]);
                let right = right.fold(f32::MIN, f32::max);
                let row = if areas.len() > 1 && !restyled {
                    (first[0][1] - last[0][1]) / (areas.len() - 1) as f32
                } else {
                    style.size * LEADING as f32
                };
                OnPage {
                    left,
                    top: first[0][1] + first[1][1] / 2. + row / 2.,
                    // The engine lets a line reach this much over its end.
                    width: if *paragraph {
                        right - left + style.size * 0.1
                    } else {
                        (right - left).max(self.shown.sizes[self.page][0] - MARGIN - left)
                    },
                    size: style.size,
                    row,
                    breaks: *paragraph,
                }
            }
            Target::Box([x, y]) => OnPage {
                left: *x,
                top: *y,
                width: self.shown.sizes[self.page][0] - x - MARGIN,
                size: style.size,
                row: style.size * LEADING as f32,
                breaks: true,
            },
            Target::Field(Field {
                kind: FieldKind::Text { multiline },
                bounds: Some([[x, y], [w, h]]),
                ..
            }) => {
                let size = (h * 0.7).clamp(4., 12.);
                let row = size * LEADING as f32;
                OnPage {
                    left: x + 2.,
                    top: if *multiline {
                        y + h - 2.
                    } else {
                        y + h / 2. + row / 2.
                    },
                    width: (w - 4.).max(size),
                    size,
                    row,
                    breaks: *multiline,
                }
            }
            _ => return None,
        })
    }

    /// Whether applying would leave the page as it is.
    fn has_nothing_new(&self, cx: &App) -> bool {
        self.on_page(cx).is_some() && self.text(cx) == self.before && self.style == self.picked
    }

    fn restyled(&self, cx: &App) -> bool {
        self.style != self.picked || self.text(cx).contains('\n')
    }

    /// Whether text typed on the page is not in the document yet.
    fn unsaved(&self, cx: &App) -> bool {
        if self.on_page(cx).is_none() {
            return false;
        }
        let text = self.text(cx);
        match self.target {
            Some(Target::Box(_)) => !text.trim().is_empty(),
            Some(Target::Text { .. }) => text != self.loaded || self.style != self.picked,
            _ => text != self.loaded,
        }
    }

    pub(crate) fn has_target(&self) -> bool {
        self.target.is_some()
    }

    pub(crate) fn page(&self) -> usize {
        self.page
    }

    pub(crate) fn count(&self) -> usize {
        self.shown.sizes.len()
    }

    /// The input being typed in, if any.
    pub(crate) fn typing(&self, window: &Window, cx: &App) -> Option<&Entity<SearchInput>> {
        let Inputs {
            text,
            find,
            with,
            margin,
        } = &self.inputs;
        [text, find, with, margin]
            .into_iter()
            .find(|input| input.focus_handle(cx).is_focused(window))
    }

    /// Lines of the page under a dragged area.
    fn covered(&self, area: Area) -> Vec<Area> {
        let middle = |b: Area| [b[0][0] + b[1][0] / 2., b[0][1] + b[1][1] / 2.];
        let lines = self.shown.lines.iter().map(|line| line.bounds);
        lines
            .filter_map(|line| {
                let [x, y] = middle(line);
                let left = line[0][0].max(area[0][0]);
                let right = (line[0][0] + line[1][0]).min(area[0][0] + area[1][0]);
                let bottom = line[0][1].max(area[0][1]);
                let top = (line[0][1] + line[1][1]).min(area[0][1] + area[1][1]);
                let across = if line[1][0] >= line[1][1] {
                    holds(area, [(left + right) / 2., y])
                } else {
                    holds(area, [x, (bottom + top) / 2.])
                };
                (across && right > left && top > bottom)
                    .then_some([[left, bottom], [right - left, top - bottom]])
            })
            .collect()
    }

    fn pick(&mut self, at: [f32; 2], cx: &mut App) {
        let shown = &self.shown;
        let field = shown.fields.iter().find(|field| {
            field.page == Some(self.page) && field.bounds.is_some_and(|area| holds(area, at))
        });
        let note = shown.notes.iter().find(|note| holds(note.bounds, at));
        let block = shown
            .paragraphs
            .iter()
            .find(|(lines, _)| lines.iter().any(|line| holds(*line, at)));
        let line = shown.lines.iter().find(|line| holds(line.bounds, at));
        let picture = shown.pictures.iter().rfind(|p| holds(p.bounds, at));
        let mut text = String::new();
        self.target = if let Some(field) = field {
            text = field.value.clone();
            Some(Target::Field(field.clone()))
        } else if let Some(note) = note {
            Some(Target::Note(note.clone()))
        } else if let Some((areas, words)) = block {
            text = words.clone();
            Some(Target::Text {
                areas: areas.clone(),
                run: None,
                paragraph: true,
            })
        } else if let Some(line) = line {
            let line = line.clone();
            self.pick_line(line.bounds, line.text, cx);
            return;
        } else {
            picture.cloned().map(Target::Picture)
        };
        self.before = text.clone();
        self.load(text, cx);
        if self.on_page(cx).is_some() {
            let caret = self.on_window(at);
            self.inputs
                .text
                .update(cx, |input, cx| input.arrive(Some(caret), cx));
        }
    }

    /// Type new text at a place where there is nothing to pick.
    fn start_box(&mut self, [x, y]: [f32; 2], cx: &mut App) {
        let [w, h] = self.shown.sizes[self.page];
        self.style.vertical = false;
        self.style.align = Align::Left;
        self.picked = self.style.clone();
        self.bold = false;
        let size = self.style.size;
        let x = x.min(w - MARGIN - 2. * size).max(0.);
        let y = (y + size * LEADING as f32 / 2.).clamp((size * 1.5).min(h), h);
        self.target = Some(Target::Box([x, y]));
        self.before.clear();
        self.load(String::new(), cx);
        self.inputs
            .text
            .update(cx, |input, cx| input.arrive(None, cx));
    }

    /// Where a point of the page is on the window.
    fn on_window(&self, [x, y]: [f32; 2]) -> Point<Pixels> {
        let [w, h] = self.shown.sizes[self.page];
        let frame = self.frame.get();
        let scale = f32::from(frame.size.width) / w;
        gpui::point(
            frame.left() + px(x * scale),
            frame.top() + px((h - y) * scale),
        )
    }

    fn pick_line(&mut self, bounds: Area, text: String, cx: &mut App) {
        let [[x, y], [w, h]] = bounds;
        let area = [[x - 0.5, y - 0.5], [w + 1., h + 1.]];
        let held: Vec<_> = self
            .shown
            .runs
            .iter()
            .filter(|run| {
                let [[x, y], [w, h]] = run.bounds;
                !run.text.trim().is_empty() && holds(area, [x + w / 2., y + h / 2.])
            })
            .collect();
        self.target = Some(Target::Text {
            areas: vec![bounds],
            run: match held[..] {
                [run] if run.blocked.is_none() => Some(run.index),
                _ => None,
            },
            paragraph: false,
        });
        let line = self.shown.lines.iter().find(|line| line.bounds == bounds);
        self.before = line.map(|line| line.text.clone()).unwrap_or_default();
        self.load(text, cx);
        self.inputs
            .text
            .update(cx, |input, cx| input.arrive(None, cx));
    }

    /// Fill in the text and style of the target.
    fn load(&mut self, text: String, cx: &mut App) {
        if let Some(Target::Text { areas, .. }) = &self.target {
            let first = areas[0];
            let inside = |run: &&TextRun| {
                let [[x, y], [w, h]] = run.bounds;
                !run.text.trim().is_empty() && holds(first, [x + w / 2., y + h / 2.])
            };
            let vertical = first[1][1] > first[1][0] && text.chars().count() > 1;
            let run = self.shown.runs.iter().find(inside);
            let short = first[1][0].min(first[1][1]);
            let colors = self
                .editor
                .as_ref()
                .and_then(|editor| editor.session().ink_and_paper(self.page, first).ok());
            let [ink, paper] = colors.unwrap_or([[0.; 3], [1.; 3]]);
            self.paper = paper;
            self.bold = run.is_some_and(|run| {
                let name = run.font.to_lowercase();
                ["bold", "heavy", "w6", "w7", "w8"]
                    .iter()
                    .any(|part| name.contains(part))
            });
            self.style = Style {
                font: run.map_or(Font::Gothic, |run| Font::like(&run.font)),
                size: run.map_or(short, |run| run.size),
                color: ink,
                align: Align::Left,
                vertical,
            };
            self.picked = self.style.clone();
        } else {
            self.paper = [1.; 3];
        }
        self.loaded = text.clone();
        self.inputs.text.update(cx, |input, cx| input.set(text, cx));
    }

    /// The change that puts the typed text in place of the target.
    fn change(&self, cx: &App) -> Option<Change> {
        let page = self.page;
        let text = self.text(cx);
        let rewrite = |areas: &[Area]| Change::Rewrite {
            page,
            areas: areas.to_vec(),
            text: text.clone(),
            style: self.style.clone(),
        };
        // A line that got too long for the page is set anew on more than one.
        let split =
            self.on_page(cx).is_some_and(|at| !at.breaks) && self.inputs.text.read(cx).rows() > 1;
        let restyled = self.restyled(cx) || split;
        Some(match self.target.as_ref()? {
            Target::Text { areas, .. } if restyled || self.style.vertical => rewrite(areas),
            Target::Text {
                areas,
                paragraph: true,
                ..
            } => Change::SetParagraph {
                page,
                lines: areas.clone(),
                text,
            },
            Target::Text { run: Some(run), .. } => Change::SetText {
                page,
                run: *run,
                text,
            },
            target @ (Target::Text { .. } | Target::Area(..)) => rewrite(&target.areas()),
            Target::Box([x, y]) => {
                let place = self.on_page(cx)?;
                // The engine may break the lines a little earlier than the screen does.
                let rows = self.inputs.text.read(cx).rows() + 1;
                let height = (rows as f32 * place.row).min(*y);
                Change::AddText {
                    page,
                    bounds: [[*x, y - height], [place.width, height]],
                    text,
                    style: self.style.clone(),
                }
            }
            Target::Field(field) => Change::SetField {
                name: field.name.clone(),
                value: FieldValue::Text(text),
            },
            Target::Picture(_) | Target::Note(_) => return None,
        })
    }

    fn mark(&self, marking: Marking, cx: &App) -> Option<Change> {
        let page = self.page;
        let target = self.target.as_ref()?;
        let (areas, ends) = match target {
            Target::Area(from, to) => (self.covered(spanned(*from, *to)), Some((*from, *to))),
            _ => (target.areas(), None),
        };
        let whole = target.areas()[0];
        let note = if ends.is_some() {
            self.text(cx)
        } else {
            String::new()
        };
        let ink = Ink {
            stroke: Some(self.style.color),
            fill: None,
            width: 1.,
        };
        let shape = match marking {
            Marking::Rect => Some(Shape::Rect(whole)),
            Marking::Ellipse => Some(Shape::Ellipse(whole)),
            Marking::Line => ends.map(|(from, to)| Shape::Line { from, to }),
            _ => None,
        };
        if let Some(shape) = shape {
            return Some(Change::Draw { page, shape, ink });
        }
        if areas.is_empty()
            && matches!(
                marking,
                Marking::Highlight | Marking::Underline | Marking::Strike
            )
        {
            return None;
        }
        let (mark, color) = match marking {
            Marking::Highlight => (Mark::Highlight(areas), YELLOW),
            Marking::Underline => (Mark::Underline(areas), RED),
            Marking::Strike => (Mark::StrikeOut(areas), RED),
            Marking::Note => (Mark::Note([whole[0][0], whole[0][1] + whole[1][1]]), YELLOW),
            Marking::Frame => (Mark::Frame(whole), RED),
            Marking::Arrow => {
                let (from, to) = ends?;
                (Mark::Arrow { from, to }, RED)
            }
            Marking::Rect | Marking::Ellipse | Marking::Line => return None,
        };
        Some(Change::mark(page, mark, color, note))
    }
}

/// The folder is private to the user. Each file in it is readable by its owner only.
fn recovery_folder() -> anyhow::Result<PathBuf> {
    Ok(folium_paths::user()?.join("edits"))
}

/// A titled group in the panel, set apart by a rule.
fn section(title: impl IntoElement) -> Div {
    heading(title).pt_4().border_t_1().border_color(rgb(LINE))
}

impl Folium {
    /// Work on the editor off the main thread and show the result on `page`.
    fn revise(
        &mut self,
        label: &'static str,
        page: usize,
        cx: &mut Context<Self>,
        work: impl FnOnce(&mut Editor) -> anyhow::Result<Option<String>> + Send + 'static,
    ) {
        let Some(draft) = &mut self.draft else { return };
        let Some(mut editor) = draft.editor.take() else {
            return;
        };
        let svg = cx.svg_renderer();
        let decode = move |image: Image| image.to_image_data(svg);
        self.job(
            label,
            cx,
            move || {
                let result = work(&mut editor);
                let page = page.min(editor.view().sizes().len() - 1);
                let shown = Shown::read(&editor, page, decode);
                Ok((editor, result, shown, page))
            },
            |app, (editor, result, shown, page), cx| {
                let Some(draft) = &mut app.draft else { return };
                draft.editor = Some(editor);
                let mut next = draft.next.take();
                match result {
                    Ok(note) => app.notice = note.map(Ok),
                    Err(err) => {
                        // What was typed stays on the page to be put right.
                        next = None;
                        app.notice = Some(Err(format!("{err:#}")));
                    }
                }
                match shown {
                    Ok(shown) => {
                        let changed = !Arc::ptr_eq(&shown.file, &draft.shown.file);
                        if changed || page != draft.page {
                            draft.target = None;
                            draft.drag = None;
                        }
                        draft.thumbs.resize(shown.sizes.len(), None);
                        let old = std::mem::replace(&mut draft.shown, shown);
                        cx.drop_image(old.image, None);
                        draft.page = page;
                        if changed {
                            app.refresh_thumbs(cx);
                        }
                    }
                    Err(err) => {
                        next = None;
                        app.notice = Some(Err(format!("{err:#}")));
                    }
                }
                match next {
                    Some(Next::Pick(at)) => {
                        if let Some(draft) = &mut app.draft {
                            draft.pick(at, cx);
                        }
                    }
                    Some(Next::Act(edit)) => app.edit(edit, cx),
                    None => (),
                }
            },
        );
    }

    /// Put what is typed on the page into the document, then go on with `next`.
    fn settle(&mut self, next: Option<Next>, cx: &mut Context<Self>) {
        if let Some(draft) = &mut self.draft {
            draft.next = next;
        }
        self.edit(Edit::Apply, cx);
    }

    /// Small images of every page follow in the background while editing goes on.
    fn refresh_thumbs(&self, cx: &Context<Self>) {
        let Some(draft) = &self.draft else { return };
        let file = draft.shown.file.clone();
        let input = file.clone();
        let task = cx
            .background_executor()
            .spawn(async move { thumbnails(&input) });
        cx.spawn(async move |this, cx| {
            let Ok(images) = task.await else { return };
            let _ = this.update(cx, |app, cx| {
                if let Some(draft) = &mut app.draft
                    && Arc::ptr_eq(&file, &draft.shown.file)
                {
                    draft.thumbs = images
                        .into_iter()
                        .map(|png| Some(Arc::new(Image::from_bytes(ImageFormat::Png, png))))
                        .collect();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn apply(&mut self, change: Change, page: usize, cx: &mut Context<Self>) {
        self.revise("編集を反映中", page, cx, move |editor| {
            let mut fonts = editor.apply(change)?;
            fonts.dedup();
            Ok((!fonts.is_empty()).then(|| {
                format!(
                    "原本の書体にない文字があるため、{} を使いました",
                    fonts.join("、")
                )
            }))
        });
    }

    fn open_draft(&mut self, cx: &mut Context<Self>) {
        let Some(book) = &self.book else { return };
        if self.draft.is_some() {
            self.view = View::Edit;
            return;
        }
        let source = book.document().source.clone();
        let page = self.page;
        let svg = cx.svg_renderer();
        let decode = move |image: Image| image.to_image_data(svg);
        self.job(
            "編集の準備中",
            cx,
            move || {
                let folder = recovery_folder()?;
                let (editor, lost) = match Editor::recoverable(&source, &folder) {
                    Ok(editor) => (editor, None),
                    Err(err) => (
                        Editor::new(&source)?,
                        Some(format!(
                            "前回の編集を復元できないため、原本から始めます。今回の編集は自動保存されません。{err:#}"
                        )),
                    ),
                };
                let page = page.min(editor.view().sizes().len() - 1);
                let shown = Shown::read(&editor, page, decode)?;
                Ok((editor, shown, page, lost))
            },
            |app, (editor, shown, page, lost), cx| {
                app.notice = match lost {
                    Some(reason) => Some(Err(reason)),
                    None => editor
                        .is_modified()
                        .then(|| Ok("保存していない前回の編集を復元しました".into())),
                };
                app.draft = Some(Draft {
                    editor: Some(editor),
                    thumbs: vec![None; shown.sizes.len()],
                    shown,
                    page,
                    zoom: 0,
                    inputs: Inputs {
                        text: cx.new(|cx| SearchInput::area("文字を入力", cx)),
                        find: cx.new(|cx| SearchInput::line("探す文字", cx)),
                        with: cx.new(|cx| SearchInput::line("置き換える文字", cx)),
                        margin: cx.new(|cx| {
                            let mut input = SearchInput::line("ヘッダー・フッター", cx);
                            input.set("{page} / {pages}".into(), cx);
                            input
                        }),
                    },
                    target: None,
                    before: String::new(),
                    loaded: String::new(),
                    paper: [1.; 3],
                    bold: false,
                    next: None,
                    style: Style::default(),
                    picked: Style::default(),
                    drag: None,
                    frame: Rc::default(),
                    findings: None,
                    discarding: false,
                });
                app.view = View::Edit;
                app.refresh_thumbs(cx);
            },
        );
    }

    /// Ask for a file to put into the document, then change it.
    fn import(
        &self,
        prompt: &'static str,
        page: usize,
        cx: &Context<Self>,
        change: impl FnOnce(Vec<u8>) -> anyhow::Result<Change> + Send + 'static,
    ) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = selection.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |app, cx| {
                    app.revise("ファイルを挿入中", page, cx, move |editor| {
                        let bytes = Document::read_source(std::fs::File::open(path)?)?;
                        editor.apply(change(bytes)?)?;
                        Ok(None)
                    });
                });
            }
        })
        .detach();
    }

    /// Ask where to write, then write from the editor without changing it.
    fn write_draft(
        &self,
        suffix: &str,
        extension: &str,
        cx: &Context<Self>,
        write: impl FnOnce(&Editor, &Path) -> anyhow::Result<()> + Send + 'static,
    ) {
        let (Some(book), Some(draft)) = (&self.book, &self.draft) else {
            return;
        };
        let path = &book.document().path;
        let Some(parent) = path.parent() else { return };
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let name = format!("{stem}{suffix}.{extension}");
        let prompt = cx.prompt_for_new_path(parent, Some(&name));
        let page = draft.page;
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = prompt.await {
                let _ = this.update(cx, |app, cx| {
                    app.revise("保存中", page, cx, move |editor| {
                        write(editor, &path)?;
                        Ok(Some(format!("保存しました　{}", path.display())))
                    });
                });
            }
        })
        .detach();
    }

    /// Save, reopen the new file and list how it differs from the original.
    fn export_draft(&self, cx: &Context<Self>) {
        let Some(book) = &self.book else { return };
        let book = book.clone();
        let path = &book.document().path;
        let Some(parent) = path.parent() else { return };
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let prompt = cx.prompt_for_new_path(parent, Some(&format!("{stem}-edited.pdf")));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = prompt.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                let Some(draft) = &mut app.draft else { return };
                let Some(editor) = draft.editor.take() else {
                    return;
                };
                app.job(
                    "保存して原本と比較中",
                    cx,
                    move || {
                        let saved = editor.save(&path).and_then(|()| {
                            let other = Document::open(&path)?;
                            let changes = compare::compare(book.document(), &other)?;
                            Ok((path, other, changes))
                        });
                        Ok((editor, saved))
                    },
                    |app, (editor, saved), cx| {
                        if let Some(draft) = &mut app.draft {
                            draft.editor = Some(editor);
                        }
                        let (path, other, changes) = match saved {
                            Ok(saved) => saved,
                            Err(err) => {
                                app.notice = Some(Err(format!("{err:#}")));
                                return;
                            }
                        };
                        let count = changes.len();
                        app.comparison = Some(Comparison {
                            other,
                            changes,
                            ocr_note: Some(format!(
                                "保存しました　{}　原本との違いは {count} ページです。",
                                path.display()
                            )),
                            index: 0,
                            previews: [None, None],
                        });
                        app.view = View::Compare;
                        app.act(Action::Work(Work::Change(0)), cx);
                    },
                );
            });
        })
        .detach();
    }

    pub(crate) fn edit(&mut self, action: Edit, cx: &mut Context<Self>) {
        if matches!(action, Edit::Open) {
            self.open_draft(cx);
            return;
        }
        let Some(draft) = &mut self.draft else { return };
        if !matches!(action, Edit::Discard(_)) {
            draft.discarding = false;
        }
        let action = match (draft.unsaved(cx), action) {
            (true, Edit::Undo) => Edit::Clear,
            (true, Edit::Redo) => return,
            (true, Edit::Mark(_)) => return self.settle(None, cx),
            (
                true,
                Edit::Select(_)
                | Edit::Move(_)
                | Edit::Duplicate
                | Edit::Remove
                | Edit::Rotate(_)
                | Edit::Blank
                | Edit::Insert
                | Edit::Split(_)
                | Edit::Export
                | Edit::Convert(_)
                | Edit::Check
                | Edit::Finding(_)
                | Edit::TextLayer,
            ) => return self.settle(Some(Next::Act(action)), cx),
            _ => action,
        };
        let page = draft.page;
        let count = draft.count();
        let [width, height] = draft.shown.sizes[page];
        let area = draft
            .target
            .as_ref()
            .and_then(|target| target.areas().first().copied());
        let change = match action {
            Edit::Open => return,
            Edit::Select(to) => {
                if to < count && to != page {
                    self.revise("ページを表示中", to, cx, |_| Ok(None));
                }
                return;
            }
            Edit::Zoom(level) => {
                draft.zoom = level.min(LEVELS.len() - 1);
                return;
            }
            Edit::Clear => {
                draft.target = None;
                return;
            }
            Edit::Undo => {
                self.revise("取り消し中", page, cx, |editor| {
                    editor.undo().map(|_| None)
                });
                return;
            }
            Edit::Redo => {
                self.revise("やり直し中", page, cx, |editor| {
                    editor.redo().map(|_| None)
                });
                return;
            }
            Edit::Move(to) => {
                if to < count && to != page {
                    let image = draft.thumbs.remove(page);
                    draft.thumbs.insert(to, image);
                    draft.findings = None;
                    self.revise("ページを移動中", to, cx, move |editor| {
                        editor.move_page(page, to).map(|_| None)
                    });
                }
                return;
            }
            Edit::Duplicate => {
                draft.findings = None;
                self.revise("ページを複製中", page + 1, cx, move |editor| {
                    editor.duplicate(page).map(|_| None)
                });
                return;
            }
            Edit::Remove => {
                draft.findings = None;
                self.revise("ページを削除中", page, cx, move |editor| {
                    editor.remove(page).map(|_| None)
                });
                return;
            }
            Edit::Export => {
                self.export_draft(cx);
                return;
            }
            Edit::Convert(format) => {
                self.write_draft("", format.extension(), cx, move |editor, path| {
                    editor.export(format, path)
                });
                return;
            }
            Edit::Split(rest) => {
                let pages: Vec<_> = if rest {
                    (page..count).collect()
                } else {
                    vec![page]
                };
                let suffix = if rest {
                    format!("-p{}-{count}", page + 1)
                } else {
                    format!("-p{}", page + 1)
                };
                self.write_draft(&suffix, "pdf", cx, move |editor, path| {
                    editor.save_pages(&pages, path)
                });
                return;
            }
            Edit::Discard(false) => {
                draft.discarding = true;
                return;
            }
            Edit::Discard(true) => {
                if let Some(editor) = &draft.editor
                    && let Err(err) = editor.finish()
                {
                    self.notice = Some(Err(format!("{err:#}")));
                    return;
                }
                self.draft = None;
                self.view = View::Reader;
                return;
            }
            Edit::Family(mincho) => {
                draft.style.font = if mincho { Font::Mincho } else { Font::Gothic };
                return;
            }
            Edit::Resize(up) => {
                let step = if draft.style.size < 14. { 0.5 } else { 1. };
                let size = draft.style.size + if up { step } else { -step };
                draft.style.size = size.clamp(4., 200.);
                return;
            }
            Edit::Color(index) => {
                draft.style.color = COLORS[index].1;
                return;
            }
            Edit::Align(align) => {
                draft.style.align = align;
                return;
            }
            Edit::Vertical => {
                draft.style.vertical = !draft.style.vertical;
                return;
            }
            Edit::Check => {
                self.check_draft(cx);
                return;
            }
            Edit::Finding(index) => {
                self.show_finding(index, cx);
                return;
            }
            Edit::TextLayer => {
                self.add_text_layers(cx);
                return;
            }
            Edit::Insert => {
                draft.findings = None;
                self.import("挿入する PDF を選択", page + 1, cx, move |bytes| {
                    Ok(Change::InsertPdf {
                        at: page + 1,
                        file: bytes.into(),
                    })
                });
                return;
            }
            Edit::Image => {
                let target = draft.target.clone();
                self.import("PNG または JPEG を選択", page, cx, move |bytes| {
                    let size = image_size(&bytes)
                        .ok_or_else(|| anyhow::anyhow!("PNG または JPEG を選択してください"))?;
                    Ok(match target {
                        Some(Target::Picture(picture)) => Change::ReplaceImage {
                            page,
                            index: picture.index,
                            image: bytes.into(),
                        },
                        _ => Change::AddImage {
                            page,
                            bounds: fitted(
                                area.unwrap_or([
                                    [width * 0.25, height * 0.25],
                                    [width * 0.5, height * 0.5],
                                ]),
                                size,
                            ),
                            image: bytes.into(),
                        },
                    })
                });
                return;
            }
            Edit::Blank => {
                draft.findings = None;
                Some(Change::InsertBlank {
                    at: page + 1,
                    size: [width, height],
                })
            }
            Edit::Rotate(degrees) => Some(Change::Rotate { page, degrees }),
            Edit::Apply if !draft.unsaved(cx) && draft.has_nothing_new(cx) => {
                draft.target = None;
                return;
            }
            Edit::Apply => {
                if let (Some(findings), Some(area)) = (&mut draft.findings, area) {
                    findings.retain(|finding| finding.page != page || finding.bounds != area);
                }
                draft.change(cx)
            }
            Edit::AddText => area.map(|bounds| Change::AddText {
                page,
                bounds,
                text: draft.text(cx),
                style: draft.style.clone(),
            }),
            Edit::Delete => match &draft.target {
                Some(Target::Picture(picture)) => Some(Change::RemoveImage {
                    page,
                    index: picture.index,
                }),
                Some(Target::Note(note)) => Some(Change::RemoveMark {
                    page,
                    index: note.index,
                }),
                Some(target @ (Target::Text { .. } | Target::Area(..))) => Some(Change::Rewrite {
                    page,
                    areas: target.areas(),
                    text: String::new(),
                    style: Style::default(),
                }),
                Some(Target::Box(_)) => {
                    draft.target = None;
                    None
                }
                Some(Target::Field(_)) | None => None,
            },
            Edit::Mark(marking) => {
                let change = draft.mark(marking, cx);
                if change.is_none() {
                    self.notice = Some(Err("文字のある範囲を選択してください".into()));
                }
                change
            }
            Edit::Scale(up) => match &draft.target {
                Some(Target::Picture(picture)) => {
                    let [[x, y], [w, h]] = picture.bounds;
                    let scale = if up { 1.1 } else { 1. / 1.1 };
                    let (nw, nh) = (w * scale, h * scale);
                    Some(Change::MoveImage {
                        page,
                        index: picture.index,
                        bounds: [[x + (w - nw) / 2., y + (h - nh) / 2.], [nw, nh]],
                    })
                }
                _ => None,
            },
            Edit::Seal => area.map(|[[x, y], [w, h]]| Change::Seal {
                page,
                center: [x + w / 2., y + h / 2.],
                diameter: w.min(h).clamp(12., 200.),
                name: draft.text(cx).trim().to_owned(),
            }),
            Edit::Crop => area.map(|bounds| Change::Crop { page, bounds }),
            Edit::Choose(option) => match &draft.target {
                Some(Target::Field(field)) => {
                    let value = match &field.kind {
                        FieldKind::Check => FieldValue::Checked(option == 1),
                        FieldKind::Choice { options } => {
                            FieldValue::Choice(options[option].clone())
                        }
                        FieldKind::Text { .. } => return,
                    };
                    Some(Change::SetField {
                        name: field.name.clone(),
                        value,
                    })
                }
                _ => None,
            },
            Edit::Flatten => Some(Change::FlattenForm),
            Edit::ReplaceAll => Some(Change::ReplaceAll {
                find: draft.inputs.find.read(cx).query().to_owned(),
                with: draft.inputs.with.read(cx).query().to_owned(),
            }),
            Edit::Margin(footer) => Some(Change::HeaderFooter {
                text: draft.inputs.margin.read(cx).query().to_owned(),
                footer,
                align: Align::Center,
                size: 9.,
                skip_first: false,
            }),
        };
        if let Some(change) = change {
            self.apply(change, page, cx);
        }
    }

    fn check_draft(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else { return };
        let file = draft.shown.file.clone();
        self.job(
            "金額と誤認識の候補を確認中",
            cx,
            move || {
                let lines = Document::from_bytes(PathBuf::new(), file.to_vec())?
                    .index
                    .lines;
                let mut findings = amounts(&lines);
                findings.extend(misreadings(&lines));
                findings.sort_by_key(|finding| finding.page);
                Ok(findings)
            },
            |app, findings, _| {
                if let Some(draft) = &mut app.draft {
                    draft.findings = Some(findings);
                }
            },
        );
    }

    fn show_finding(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.draft else { return };
        let Some(finding) = draft
            .findings
            .as_ref()
            .and_then(|all| all.get(index))
            .cloned()
        else {
            return;
        };
        if finding.page == draft.page {
            // A candidate for a misread line is ready to apply. An amount shows what is written,
            // because either side of a calculation may be the wrong one.
            let text = if finding.kind == Kind::Misread {
                finding.expected
            } else {
                finding.found
            };
            draft.pick_line(finding.bounds, text, cx);
        } else {
            self.revise("ページを表示中", finding.page, cx, |_| Ok(None));
        }
    }

    /// Put the reader's OCR results into the pages that have no text of their own.
    fn add_text_layers(&mut self, cx: &mut Context<Self>) {
        let (Some(book), Some(draft)) = (&self.book, &self.draft) else {
            return;
        };
        let sizes = &book.document().index.sizes;
        let layers: Vec<_> = draft
            .shown
            .places
            .iter()
            .enumerate()
            .filter(|(_, place)| !place.touched)
            .filter_map(|(page, place)| {
                let origin = place.origin?;
                let blank = book.document().index.texts[origin].trim().is_empty();
                let lines = book.pages()[origin].ocr_lines()?;
                (blank && !lines.is_empty() && sizes[origin] == draft.shown.sizes[page])
                    .then(|| (page, lines.to_vec()))
            })
            .collect();
        if layers.is_empty() {
            self.notice = Some(Err(
                "使える OCR 結果がありません。閲覧画面で OCR を実行してから戻ってください。".into(),
            ));
            return;
        }
        let page = draft.page;
        self.revise("文字層を追加中", page, cx, move |editor| {
            let count = layers.len();
            for (page, lines) in layers {
                editor.apply(Change::TextLayer { page, lines })?;
            }
            Ok(Some(format!("{count} ページに OCR の文字層を付けました")))
        });
    }

    fn press(
        &mut self,
        at: Point<Pixels>,
        up: bool,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let Some(draft) = &mut self.draft else { return };
        let [w, h] = draft.shown.sizes[draft.page];
        let frame = draft.frame.get();
        if frame.size.width <= px(0.) {
            return;
        }
        let scale = w / f32::from(frame.size.width);
        let at = [
            (f32::from(at.x - frame.left()) * scale).clamp(0., w),
            (h - f32::from(at.y - frame.top()) * scale).clamp(0., h),
        ];
        cx.notify();
        let from = match draft.drag {
            Some((from, _)) => from,
            None if up => return,
            None if draft.unsaved(cx) => {
                self.settle(Some(Next::Pick(at)), cx);
                return;
            }
            None => {
                draft.drag = Some((at, at));
                return;
            }
        };
        draft.drag = Some((from, at));
        if !up {
            return;
        }
        draft.drag = None;
        let delta = [at[0] - from[0], at[1] - from[1]];
        if delta[0].abs() < 3. && delta[1].abs() < 3. {
            draft.pick(at, cx);
            if draft.target.is_none() && clicks == 2 {
                draft.start_box(at, cx);
            } else if matches!(draft.target, Some(Target::Text { .. })) {
                window.focus(&draft.inputs.text.focus_handle(cx));
            }
            return;
        }
        if let Some(Target::Picture(picture)) = &draft.target
            && picture.fixed.is_none()
            && holds(picture.bounds, from)
        {
            let [[x, y], [pw, ph]] = picture.bounds;
            let corner = [
                (x + delta[0]).clamp(0., (w - pw).max(0.)),
                (y + delta[1]).clamp(0., (h - ph).max(0.)),
            ];
            let change = Change::MoveImage {
                page: draft.page,
                index: picture.index,
                bounds: [corner, [pw, ph]],
            };
            let page = draft.page;
            self.apply(change, page, cx);
            return;
        }
        let area = spanned(from, at);
        let covered = draft.covered(area);
        let words: Vec<_> = draft
            .shown
            .lines
            .iter()
            .filter(|line| covered.iter().any(|c| holds(line.bounds, c[0])))
            .map(|line| line.text.as_str())
            .collect();
        let words = words.join("\n");
        draft.target = Some(Target::Area(from, at));
        let run = draft.shown.runs.iter().find(|run| {
            let [[x, y], [w, h]] = run.bounds;
            !run.text.trim().is_empty() && holds(area, [x + w / 2., y + h / 2.])
        });
        if let Some(run) = run {
            draft.style.size = run.size;
            draft.style.font = Font::like(&run.font);
        }
        draft
            .inputs
            .text
            .update(cx, |input, cx| input.set(words, cx));
        window.focus(&draft.inputs.text.focus_handle(cx));
    }

    pub(super) fn edit_view(&self, window: &Window, cx: &Context<Self>) -> Div {
        let Some(draft) = &self.draft else {
            return div();
        };
        let mut bar = row()
            .gap_1()
            .h(px(52.))
            .flex_none()
            .px_4()
            .bg(white())
            .border_b_1()
            .border_color(rgb(LINE));
        for (id, label, edit, enabled) in [
            ("undo", "取り消す", Edit::Undo, draft.shown.can_undo),
            ("redo", "やり直す", Edit::Redo, draft.shown.can_redo),
        ] {
            bar = bar.child(
                self.control(id, "", Action::Edit(edit), enabled, cx)
                    .child(icon(id))
                    .child(label),
            );
        }
        let zoom = |id, step, enabled| self.tool(id, Action::Edit(Edit::Zoom(step)), enabled, cx);
        bar = bar
            .child(separator().mx_2())
            .child(zoom("minus", draft.zoom.saturating_sub(1), draft.zoom > 0))
            .child(
                self.control("fit", "", Action::Edit(Edit::Zoom(0)), true, cx)
                    .px_1()
                    .min_w(px(52.))
                    .child(if draft.zoom == 0 {
                        "全体".into()
                    } else {
                        format!("{}%", (LEVELS[draft.zoom] * 100.) as usize)
                    }),
            )
            .child(zoom("plus", draft.zoom + 1, draft.zoom + 1 < LEVELS.len()))
            .child(div().flex_1())
            .child(muted("書き出す"));
        for (id, label, format) in [
            ("word", "Word", Format::Word),
            ("excel", "Excel", Format::Excel),
            ("markdown", "Markdown", Format::Markdown),
        ] {
            bar = bar.child(self.control(id, label, Action::Edit(Edit::Convert(format)), true, cx));
        }
        bar = bar.child(separator().mx_2()).child(self.primary(
            "export-edit",
            "別名で保存",
            Action::Edit(Edit::Export),
            draft.shown.can_undo || draft.unsaved(cx),
            cx,
        ));
        div().flex().flex_col().flex_1().min_h_0().child(bar).child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(self.edit_strip(draft, cx))
                .child(self.edit_canvas(draft, window, cx))
                .child(self.edit_panel(draft, cx)),
        )
    }

    fn edit_strip(&self, draft: &Draft, cx: &Context<Self>) -> Stateful<Div> {
        let mut strip = div()
            .id("edit-pages")
            .w(px(128.))
            .flex_none()
            .bg(rgb(SUNKEN))
            .border_r_1()
            .border_color(rgb(LINE))
            .py_4()
            .overflow_y_scroll();
        for (i, [w, h]) in draft.shown.sizes.iter().copied().enumerate() {
            let active = i == draft.page;
            let scale = (80. / w).min(112. / h);
            let place = draft.shown.places[i];
            let label = match place.origin {
                Some(origin) if origin == i && !place.touched => format!("{}", i + 1),
                Some(origin) if place.touched => format!("{}　原本 {}・変更", i + 1, origin + 1),
                Some(origin) => format!("{}　原本 {}", i + 1, origin + 1),
                None => format!("{}　追加", i + 1),
            };
            strip =
                strip.child(
                    div()
                        .id(("edit-page", i))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .items_center()
                        .py_2()
                        .cursor_pointer()
                        .child(
                            div()
                                .p(px(3.))
                                .border_2()
                                .rounded(px(6.))
                                .border_color(if active { rgb(GREEN) } else { rgba(0) })
                                .child(
                                    div()
                                        .w(px(w * scale))
                                        .h(px(h * scale))
                                        .bg(white())
                                        .shadow_sm()
                                        .when_some(draft.thumbs[i].clone(), |el, image| {
                                            el.child(img(image).size_full())
                                        }),
                                ),
                        )
                        .child(muted(label))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.act(Action::Edit(Edit::Select(i)), cx)
                        })),
                );
        }
        strip
    }

    fn edit_canvas(&self, draft: &Draft, window: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let view = window.viewport_size();
        let width = f32::from(view.width) - 128. - 320.;
        let height = f32::from(view.height) - 108. - if self.notice.is_some() { 40. } else { 0. };
        let [w, h] = draft.shown.sizes[draft.page];
        let scale = ((width - 48.) / w).min((height - 48.) / h) * LEVELS[draft.zoom];
        let boxed = |[[x, y], [aw, ah]]: Area| {
            div()
                .absolute()
                .left(px(x * scale))
                .top(px((h - y - ah) * scale))
                .w(px(aw * scale))
                .h(px(ah * scale))
        };
        let frame = draft.frame.clone();
        let mut paper = div()
            .id("edit-paper")
            .relative()
            .w(px(w * scale))
            .h(px(h * scale))
            .flex_none()
            .bg(white())
            .shadow_md()
            .cursor(CursorStyle::Crosshair)
            .child(
                img(draft.shown.image.clone())
                    .absolute()
                    .inset_0()
                    .size_full(),
            )
            .child(
                gpui::canvas(move |bounds, _, _| frame.set(bounds), |_, _, _, _| ())
                    .absolute()
                    .inset_0()
                    .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, event: &MouseDownEvent, window, cx| {
                    app.press(event.position, false, event.click_count, window, cx)
                }),
            )
            .on_mouse_move(cx.listener(|app, event: &MouseMoveEvent, window, cx| {
                if event.dragging() && app.draft.as_ref().is_some_and(|d| d.drag.is_some()) {
                    app.press(event.position, false, 1, window, cx)
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|app, event: &MouseUpEvent, window, cx| {
                    app.press(event.position, true, event.click_count, window, cx)
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|app, event: &MouseUpEvent, window, cx| {
                    app.press(event.position, true, event.click_count, window, cx)
                }),
            );
        let here = draft.findings.iter().flatten();
        for finding in here.filter(|finding| finding.page == draft.page) {
            paper = paper.child(boxed(finding.bounds).bg(rgba(0xffb02040)));
        }
        let typed = draft.on_page(cx);
        draft.inputs.text.read(cx).wear(typed.as_ref().map(|at| {
            let plain = matches!(draft.target, Some(Target::Field(_)));
            let default = Style::default();
            let style = if plain { &default } else { &draft.style };
            let [ink, paper] =
                [style.color, draft.paper].map(|[r, g, b]| Hsla::from(Rgba { r, g, b, a: 1. }));
            Face {
                family: style.font.family().map(SharedString::from),
                bold: draft.bold && !plain,
                size: px(at.size * scale),
                row: px(at.row * scale),
                ink,
                paper,
                wrap: matches!(draft.target, Some(Target::Text { .. })) || at.breaks,
                breaks: at.breaks,
            }
        }));
        if let Some(at) = &typed {
            let [r, g, b] = draft.paper;
            let old = matches!(draft.target, Some(Target::Text { .. }));
            for area in draft.target.iter().flat_map(Target::areas).filter(|_| old) {
                paper = paper.child(boxed(area).bg(Rgba { r, g, b, a: 1. }));
            }
            paper = paper.child(
                div()
                    .id("typed")
                    .absolute()
                    .left(px(at.left * scale))
                    .top(px((h - at.top) * scale))
                    .w(px(at.width * scale))
                    // The page would take a press here for one beside the text.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(draft.inputs.text.clone()),
            );
        }
        let areas = draft.target.iter().flat_map(Target::areas);
        for area in areas.filter(|_| typed.is_none()) {
            paper = paper.child(
                boxed(area)
                    .border_1()
                    .border_color(rgb(GREEN))
                    .bg(rgba(0x11695218)),
            );
        }
        if let Some((from, to)) = draft.drag {
            let moving = match &draft.target {
                Some(Target::Picture(p)) if holds(p.bounds, from) => {
                    let [[x, y], size] = p.bounds;
                    Some([[x + to[0] - from[0], y + to[1] - from[1]], size])
                }
                _ => None,
            };
            paper = paper.child(
                boxed(moving.unwrap_or(spanned(from, to)))
                    .border_1()
                    .border_color(rgb(GREEN)),
            );
        }
        div()
            .id("edit-canvas")
            .flex_1()
            .min_w_0()
            .bg(rgb(CANVAS))
            .overflow_scroll()
            .child(
                div()
                    .w(px(width.max(w * scale + 48.)))
                    .h(px(height.max(h * scale + 48.)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(paper),
            )
    }

    /// Buttons that wrap onto as many rows as they need.
    fn choices(
        &self,
        items: impl IntoIterator<Item = (&'static str, Edit, bool)>,
        cx: &Context<Self>,
    ) -> Div {
        let mut out = div().flex().flex_wrap().gap(px(6.));
        for (label, edit, selected) in items {
            out = out.child(
                self.control(label, label, Action::Edit(edit), true, cx)
                    .text_size(px(12.))
                    .bg(rgb(if selected { PALE } else { SUNKEN }))
                    .when(selected, |el| el.text_color(rgb(GREEN))),
            );
        }
        out
    }

    fn style_controls(&self, draft: &Draft, cx: &Context<Self>) -> Div {
        let style = &draft.style;
        let plain = |label, edit| (label, edit, false);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.choices(
                [
                    ("ゴシック", Edit::Family(false), style.font == Font::Gothic),
                    ("明朝", Edit::Family(true), style.font == Font::Mincho),
                    ("縦書き", Edit::Vertical, style.vertical),
                ],
                cx,
            ))
            .child(
                row()
                    .child(self.choices([plain("小さく", Edit::Resize(false))], cx))
                    .child(muted(format!("{:.1} pt", style.size)))
                    .child(self.choices([plain("大きく", Edit::Resize(true))], cx)),
            )
            .child(
                self.choices(
                    COLORS
                        .iter()
                        .enumerate()
                        .map(|(i, (label, color))| (*label, Edit::Color(i), style.color == *color)),
                    cx,
                ),
            )
            .when(!style.vertical, |el| {
                el.child(self.choices(
                    [
                        ("左", Edit::Align(Align::Left), style.align == Align::Left),
                        (
                            "中央",
                            Edit::Align(Align::Center),
                            style.align == Align::Center,
                        ),
                        ("右", Edit::Align(Align::Right), style.align == Align::Right),
                    ],
                    cx,
                ))
            })
    }

    fn edit_panel(&self, draft: &Draft, cx: &Context<Self>) -> Stateful<Div> {
        let mark = |label, marking| (label, Edit::Mark(marking), false);
        let plain = |label, edit| (label, edit, false);
        let act = |id, label, edit| self.primary(id, label, Action::Edit(edit), true, cx);
        let mut content = panel();
        let title = match &draft.target {
            None => format!("{} / {} ページ", draft.page + 1, draft.count()),
            Some(Target::Text {
                paragraph: true, ..
            }) => "段落".into(),
            Some(Target::Text { .. }) => "文字".into(),
            Some(Target::Area(..)) => "選択した範囲".into(),
            Some(Target::Box(_)) => "新しい文字".into(),
            Some(Target::Picture(_)) => "画像".into(),
            Some(Target::Note(_)) => "注釈".into(),
            Some(Target::Field(_)) => "入力欄".into(),
        };
        content = content.child(
            row()
                .justify_between()
                .child(heading(title))
                .when(draft.target.is_some(), |el| {
                    el.child(self.tool("close", Action::Edit(Edit::Clear), true, cx))
                }),
        );
        let typed = draft.on_page(cx);
        let input = match &typed {
            Some(at) => muted(if at.breaks {
                "紙面でそのまま打てます。ほかの場所を押すと反映し、Esc で元に戻します。"
            } else {
                "紙面でそのまま打てます。Enter かほかの場所で反映し、Esc で元に戻します。"
            }),
            None => div().child(draft.inputs.text.clone()),
        };
        content = match &draft.target {
            Some(Target::Box(_)) => content
                .child(input)
                .child(self.style_controls(draft, cx))
                .child(act("apply", "反映", Edit::Apply)),
            Some(Target::Text { .. }) => content
                .child(input)
                .child(self.style_controls(draft, cx))
                .child(act("apply", "反映", Edit::Apply))
                .child(self.choices(
                    [
                        mark("ハイライト", Marking::Highlight),
                        mark("下線", Marking::Underline),
                        mark("取り消し線", Marking::Strike),
                        plain("文字を消す", Edit::Delete),
                    ],
                    cx,
                )),
            Some(Target::Area(..)) => content
                .child(draft.inputs.text.clone())
                .child(self.style_controls(draft, cx))
                .child(act("rewrite", "範囲の文字を書き換える", Edit::Apply))
                .child(self.choices(
                    [
                        plain("文字を追加", Edit::AddText),
                        plain("文字を消す", Edit::Delete),
                        plain("画像を挿入", Edit::Image),
                        plain("印影", Edit::Seal),
                        plain("この範囲に切り抜く", Edit::Crop),
                    ],
                    cx,
                ))
                .child(section("注釈"))
                .child(muted("上に入力した文字がコメントになります。"))
                .child(self.choices(
                    [
                        mark("ハイライト", Marking::Highlight),
                        mark("下線", Marking::Underline),
                        mark("取り消し線", Marking::Strike),
                        mark("付箋", Marking::Note),
                        mark("囲み", Marking::Frame),
                        mark("矢印", Marking::Arrow),
                    ],
                    cx,
                ))
                .child(section("図形"))
                .child(muted("上で選んだ文字の色で描きます。"))
                .child(self.choices(
                    [
                        mark("四角", Marking::Rect),
                        mark("楕円", Marking::Ellipse),
                        mark("直線", Marking::Line),
                    ],
                    cx,
                )),
            Some(Target::Picture(picture)) => {
                let content = match &picture.fixed {
                    Some(reason) => content.child(muted(format!("移動できません。{reason}"))),
                    None => content
                        .child(muted("ドラッグで移動します。"))
                        .child(self.choices(
                            [
                                plain("小さく", Edit::Scale(false)),
                                plain("大きく", Edit::Scale(true)),
                            ],
                            cx,
                        )),
                };
                content.child(self.choices(
                    [plain("差し替え", Edit::Image), plain("削除", Edit::Delete)],
                    cx,
                ))
            }
            Some(Target::Note(note)) => content
                .child(if note.text.is_empty() {
                    muted("コメントはありません。")
                } else {
                    div().child(note.text.clone())
                })
                .child(self.choices([plain("注釈を削除", Edit::Delete)], cx)),
            Some(Target::Field(field)) => {
                let name = field.label.as_ref().unwrap_or(&field.name).clone();
                let content = content.child(muted(name));
                match &field.kind {
                    FieldKind::Text { .. } => {
                        content
                            .child(input)
                            .child(act("apply", "反映", Edit::Apply))
                    }
                    FieldKind::Check => {
                        let on = !field.value.is_empty() && field.value != "Off";
                        content.child(self.choices(
                            [
                                ("オン", Edit::Choose(1), on),
                                ("オフ", Edit::Choose(0), !on),
                            ],
                            cx,
                        ))
                    }
                    FieldKind::Choice { options } => {
                        content.children(options.iter().enumerate().map(|(i, option)| {
                            div()
                                .id(("option", i))
                                .p_2()
                                .rounded(px(8.))
                                .cursor_pointer()
                                .when(*option == field.value, |el| el.bg(rgb(PALE)))
                                .hover(|s| s.bg(rgb(HOVER)))
                                .child(option.clone())
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.act(Action::Edit(Edit::Choose(i)), cx)
                                }))
                        }))
                    }
                }
            }
            None => self.document_panel(content, draft, cx),
        };
        div()
            .id("edit-panel")
            .w(px(320.))
            .flex_none()
            .bg(white())
            .border_l_1()
            .border_color(rgb(LINE))
            .overflow_y_scroll()
            .child(content)
    }

    fn document_panel(&self, content: Div, draft: &Draft, cx: &Context<Self>) -> Div {
        let (page, count) = (draft.page, draft.count());
        let plain = |label, edit| (label, edit, false);
        let mut pages = Vec::new();
        if page > 0 {
            pages.push(plain("前へ", Edit::Move(page - 1)));
        }
        if page + 1 < count {
            pages.push(plain("後ろへ", Edit::Move(page + 1)));
        }
        if count < 200 {
            pages.push(plain("複製", Edit::Duplicate));
            pages.push(plain("白紙を追加", Edit::Blank));
            pages.push(plain("PDF を挿入", Edit::Insert));
        }
        if count > 1 {
            pages.push(plain("削除", Edit::Remove));
        }
        pages.extend([
            plain("左に回転", Edit::Rotate(-90)),
            plain("右に回転", Edit::Rotate(90)),
            plain("画像を挿入", Edit::Image),
            plain("このページを書き出す", Edit::Split(false)),
            plain("以降を書き出す", Edit::Split(true)),
        ]);
        let mut content = content
            .child(muted(
                "文字や画像をクリックして編集します。何もない所は、ダブルクリックで文字を打てます。範囲や表のセルは、ドラッグで囲みます。",
            ))
            .child(section("ページ"))
            .child(self.choices(pages, cx))
            .child(section("検索して置換"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(draft.inputs.find.clone())
                    .child(draft.inputs.with.clone()),
            )
            .child(self.choices([plain("すべて置換", Edit::ReplaceAll)], cx))
            .child(section("ヘッダーとフッター"))
            .child(draft.inputs.margin.clone())
            .child(self.choices(
                [
                    plain("上に入れる", Edit::Margin(false)),
                    plain("下に入れる", Edit::Margin(true)),
                ],
                cx,
            ))
            .child(section("確認"))
            .child(self.choices(
                [
                    plain("金額と誤認識を確認", Edit::Check),
                    plain("OCR の文字層を付ける", Edit::TextLayer),
                ],
                cx,
            ));
        if let Some(findings) = &draft.findings {
            content = content.child(muted(if findings.is_empty() {
                "候補はありません。すべての誤りが見つかるわけではありません。".into()
            } else {
                format!("候補 {} 件。原本と照合してください。", findings.len())
            }));
            for (i, finding) in findings.iter().take(100).enumerate() {
                let kind = match finding.kind {
                    Kind::Row => "数量×単価",
                    Kind::Sum => "明細の合計",
                    Kind::Tax => "消費税",
                    Kind::Total => "税込合計",
                    Kind::Kanji => "漢数字",
                    Kind::Misread => "誤認識",
                };
                content = content.child(
                    div()
                        .id(("finding", i))
                        .p_2()
                        .rounded(px(8.))
                        .cursor_pointer()
                        .bg(rgb(CAUTION))
                        .hover(|s| s.bg(rgb(HOVER)))
                        .child(muted(format!("{} ページ　{kind}", finding.page + 1)))
                        .child(format!("{} → {}", finding.found, finding.expected))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.act(Action::Edit(Edit::Finding(i)), cx)
                        })),
                );
            }
        }
        if !draft.shown.fields.is_empty() {
            content = content
                .child(section(format!("入力欄 {} 件", draft.shown.fields.len())))
                .child(self.choices([plain("入力内容を固定", Edit::Flatten)], cx));
        }
        content
            .child(section("保存前の編集"))
            .child(muted("編集はこの端末に自動保存され、別名で保存すると消えます。墨消しと翻訳は反映されません。"))
            .child(self.choices(
                [if draft.discarding {
                    ("すべての編集を捨てる（元に戻せません）", Edit::Discard(true), true)
                } else {
                    plain("編集を破棄", Edit::Discard(false))
                }],
                cx,
            ))
    }
}
