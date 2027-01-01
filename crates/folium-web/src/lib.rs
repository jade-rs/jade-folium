//! What web/worker.js calls. Structured values cross as JSON; files and images as bytes.
#![cfg(target_arch = "wasm32")]
use folium_compare::{Change, compare};
use folium_edit::Editor;
use folium_engine::{Blob, Bounds, Edit, Font, Format, Hit, Look, Mark, Pdf, Style, image_size};
use folium_pdf::Document;
use serde_json::{Value, json};
use std::path::PathBuf;
use wasm_bindgen::prelude::*;

type Result<T> = std::result::Result<T, JsError>;

fn js(error: impl std::fmt::Display) -> JsError {
    JsError::new(&format!("{error:#}"))
}

/// Install the fonts and character maps that desktop builds carry in the executable.
#[wasm_bindgen]
pub fn install(fonts: &[u8], cmaps: &[u8]) -> bool {
    reader_core::install_web_standard_fonts(fonts) && reader_core::install_web_cmaps(cmaps)
}

/// Set Japanese text in this font file. Browsers lend the engine none of the system's.
#[wasm_bindgen]
pub fn supply_font(file: Vec<u8>) -> Result<()> {
    Font::supply(file.into()).map_err(js)
}

enum Open {
    Editable(Box<Editor>),
    /// A PDF that can only be read, its bytes, and the reason.
    Fixed(Box<Pdf>, Vec<u8>, String),
}

#[wasm_bindgen]
pub struct Reader(Open);

impl Reader {
    /// The document with the edits made so far.
    fn pdf(&self) -> &Pdf {
        match &self.0 {
            Open::Editable(editor) => editor.view(),
            Open::Fixed(pdf, ..) => pdf,
        }
    }

    fn editor(&mut self) -> Result<&mut Editor> {
        match &mut self.0 {
            Open::Editable(editor) => Ok(editor),
            Open::Fixed(_, _, reason) => Err(JsError::new(reason)),
        }
    }

    fn apply(&mut self, edit: Edit) -> Result<Vec<String>> {
        self.editor()?.apply(edit).map_err(js)
    }
}

#[wasm_bindgen]
impl Reader {
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: Vec<u8>) -> Result<Reader> {
        let open = match Editor::new(&bytes) {
            Ok(editor) => Open::Editable(Box::new(editor)),
            Err(reason) => {
                let pdf = Pdf::open(bytes.clone()).map_err(js)?;
                Open::Fixed(Box::new(pdf), bytes, format!("{reason:#}"))
            }
        };
        Ok(Self(open))
    }

    /// `{sizes: [[width, height], ...], undo, redo, fixed, fields}`, sizes in points.
    pub fn state(&self) -> String {
        let sizes = self.pdf().sizes();
        match &self.0 {
            Open::Editable(editor) => json!({
                "sizes": sizes,
                "undo": editor.can_undo(),
                "redo": editor.can_redo(),
                "fields": editor.session().fields(),
            }),
            Open::Fixed(_, _, reason) => json!({ "sizes": sizes, "fixed": reason, "fields": [] }),
        }
        .to_string()
    }

    pub fn audit(&self) -> Result<String> {
        Ok(serde_json::to_string(&self.pdf().audit().map_err(js)?)?)
    }

    pub fn page(&self, page: usize) -> Result<Vec<u8>> {
        self.pdf().page_image(page).map_err(js)
    }

    /// Words that a redaction usually covers, `[{kind, page, text, areas}, ...]`.
    pub fn candidates(&self) -> Result<String> {
        Ok(serde_json::to_string(
            &self.pdf().candidates().map_err(js)?,
        )?)
    }

    /// The places where the words appear, in the same form as candidates.
    pub fn find(&self, words: &str) -> Result<String> {
        Ok(serde_json::to_string(&self.pdf().find(words).map_err(js)?)?)
    }

    /// Grow `[{page, bounds}, ...]` to hold the characters they cut through.
    pub fn cover(&self, areas: &str) -> Result<String> {
        let hits: Vec<Hit> = serde_json::from_str(areas)?;
        Ok(serde_json::to_string(
            &self.pdf().cover(&hits).map_err(js)?,
        )?)
    }

    /// Takes `[{page, bounds}, ...]` and `{fill, label}`, and makes a new, inspected PDF.
    /// `fill` is `black`, `gray` or `white`.
    pub fn redact(&self, areas: &str, as_images: bool, look: &str) -> Result<Redacted> {
        let hits: Vec<Hit> = serde_json::from_str(areas)?;
        let look: Look = serde_json::from_str(look)?;
        let done = self.pdf().redact_with(&hits, as_images, &look);
        done.map(Redacted).map_err(js)
    }

    /// What can be picked on a page: its lines, runs, paragraphs, pictures and notes.
    pub fn contents(&mut self, page: usize) -> Result<String> {
        let editor = self.editor()?;
        let (view, session) = (editor.view(), editor.session());
        // A page whose content cannot be taken apart can still be drawn on.
        Ok(json!({
            "lines": view.lines(page).map_err(js)?,
            "runs": session.runs(page).unwrap_or_default(),
            "paragraphs": session.paragraphs(page).unwrap_or_default(),
            "pictures": session.images(page).unwrap_or_default(),
            "notes": session.notes(page).unwrap_or_default(),
        })
        .to_string())
    }

    /// The style of the text in an area, for new text in its place.
    pub fn style(&mut self, page: usize, bounds: &str) -> Result<String> {
        let bounds: Bounds = serde_json::from_str(bounds)?;
        let session = self.editor()?.session();
        let [[x, y], [w, h]] = bounds;
        let run = session.runs(page).map_err(js)?.into_iter().find(|run| {
            let [[left, bottom], [width, height]] = run.bounds;
            let (cx, cy) = (left + width / 2., bottom + height / 2.);
            !run.text.trim().is_empty() && x <= cx && cx <= x + w && y <= cy && cy <= y + h
        });
        let style = match run {
            Some(run) => Style {
                font: Font::like(&run.font),
                size: run.size,
                color: session.ink(page, run.bounds).unwrap_or_default(),
                ..Style::default()
            },
            None => Style::default(),
        };
        Ok(serde_json::to_string(&style)?)
    }

    /// Apply one `Edit`. Returns the fonts used in place of the document's own.
    pub fn edit(&mut self, edit: &str) -> Result<Vec<String>> {
        self.apply(serde_json::from_str(edit)?)
    }

    pub fn mark(&mut self, page: usize, mark: &str, color: &[f32], note: &str) -> Result<()> {
        let mark: Mark = serde_json::from_str(mark)?;
        let color = color.try_into().map_err(js)?;
        self.apply(Edit::mark(page, mark, color, note)).map(drop)
    }

    /// Insert every page of another PDF before page `at`.
    pub fn insert(&mut self, at: usize, file: Vec<u8>) -> Result<()> {
        let file = file.into();
        self.apply(Edit::InsertPdf { at, file }).map(drop)
    }

    /// Put a PNG or JPEG in the middle of an area, as large as its shape allows.
    pub fn add_image(&mut self, page: usize, bounds: &str, file: Vec<u8>) -> Result<()> {
        let [[x, y], [w, h]]: Bounds = serde_json::from_str(bounds)?;
        let [iw, ih] = image_size(&file)
            .filter(|size| size.iter().all(|&side| side > 0.))
            .ok_or_else(|| JsError::new("PNG または JPEG を選択してください"))?;
        let scale = (w / iw).min(h / ih);
        let (nw, nh) = (iw * scale, ih * scale);
        let edit = Edit::AddImage {
            page,
            bounds: [[x + (w - nw) / 2., y + (h - nh) / 2.], [nw, nh]],
            image: file.into(),
        };
        self.apply(edit).map(drop)
    }

    pub fn replace_image(&mut self, page: usize, index: usize, file: Vec<u8>) -> Result<()> {
        let image: Blob = file.into();
        self.apply(Edit::ReplaceImage { page, index, image })
            .map(drop)
    }

    pub fn undo(&mut self) -> Result<bool> {
        self.editor()?.undo().map_err(js)
    }

    pub fn redo(&mut self) -> Result<bool> {
        self.editor()?.redo().map_err(js)
    }

    /// The edited PDF, once the pages no edit touched are known to look as before.
    pub fn save(&mut self) -> Result<Vec<u8>> {
        let editor = self.editor()?;
        editor.check().map_err(js)?;
        Ok(editor.file().to_vec())
    }

    /// `format` is `docx`, `xlsx` or `md`.
    pub fn export(&self, format: &str) -> Result<Vec<u8>> {
        let format = [Format::Word, Format::Excel, Format::Markdown]
            .into_iter()
            .find(|known| known.extension() == format)
            .ok_or_else(|| JsError::new("この形式には書き出せません"))?;
        self.pdf().export(format).map_err(js)
    }

    /// Amounts that do not add up, `[{page, kind, bounds, found, expected}, ...]`.
    pub fn check(&self) -> Result<String> {
        let lines = self.pdf().index().map_err(js)?.lines;
        Ok(serde_json::to_string(&folium_check::amounts(&lines))?)
    }

    /// Compare the document as it is now with another PDF, which is taken as the newer one.
    pub fn compare(&self, other: Vec<u8>) -> Result<Comparison> {
        let before = match &self.0 {
            Open::Editable(editor) => editor.file().to_vec(),
            Open::Fixed(_, bytes, _) => bytes.clone(),
        };
        let open = |bytes| Document::from_bytes(PathBuf::new(), bytes).map_err(js);
        let (before, after) = (open(before)?, open(other)?);
        let changes = compare(&before, &after).map_err(js)?;
        let after = Pdf::open(after.source.to_vec()).map_err(js)?;
        Ok(Comparison { after, changes })
    }
}

#[wasm_bindgen]
pub struct Comparison {
    after: Pdf,
    changes: Vec<Change>,
}

#[wasm_bindgen]
impl Comparison {
    /// `[{before, after, removed, added}, ...]`. A page missing on one side is null there.
    pub fn changes(&self) -> String {
        let change = |change: &Change| {
            json!({
                "before": change.before,
                "after": change.after,
                "removed": change.removed,
                "added": change.added,
            })
        };
        Value::from_iter(self.changes.iter().map(change)).to_string()
    }

    /// A page of the newer PDF.
    pub fn page(&self, page: usize) -> Result<Vec<u8>> {
        self.after.page_image(page).map_err(js)
    }
}

#[wasm_bindgen]
pub struct Redacted(folium_engine::Redaction);

#[wasm_bindgen]
impl Redacted {
    /// Can be taken once.
    pub fn bytes(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.0.bytes)
    }

    /// How it was made and which pages to look at again.
    pub fn report(&self) -> String {
        let mut unseen: Vec<usize> = self.0.unseen.iter().map(|(page, _)| *page).collect();
        unseen.dedup();
        json!({
            "method": self.0.method,
            "reason": self.0.reason,
            "elsewhere": self.0.elsewhere,
            "unseen": unseen,
            "labels": self.0.labels,
        })
        .to_string()
    }
}
