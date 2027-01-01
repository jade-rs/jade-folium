//! Process PDFs locally. All page indices start at zero.
//!
//! ```no_run
//! use folium::{Book, Language};
//! # fn main() -> anyhow::Result<()> {
//! let mut book = Book::open("input.pdf")?;
//! book.translate_all(Language::English)?;
//! book.save_translation("english.pdf", Language::English)?;
//! # Ok(()) }
//! ```
use anyhow::{Context, Result, ensure};
pub mod files;
mod redaction;
pub mod search;
pub use folium_batch as batch;
pub use folium_compare as compare;
pub use folium_extract as extract;
pub use folium_layout as layout;
pub use folium_ocr as ocr;
pub use folium_pdf as pdf;
pub use folium_translate as translate;
use layout::{Line, plain_text};
pub use redaction::{Group, Mark, Redactions};
use std::{collections::HashMap, path::Path, sync::Arc};
pub use translate::{Language, TranslationModel};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Ocr,
    Translate(Language),
}

#[derive(Default)]
pub struct Engines {
    pub ocr: ocr::Ocr,
    pub translator: translate::Translator,
    pub extractor: extract::Extractor,
}

#[derive(Clone)]
struct Content {
    lines: Vec<Line>,
    text: String,
}
impl Content {
    fn new(lines: Vec<Line>) -> Self {
        Self {
            text: plain_text(&lines),
            lines,
        }
    }
}
#[derive(Default, Clone)]
pub struct Page {
    ocr: Option<Arc<Content>>,
    use_ocr: bool,
    model: TranslationModel,
    translations: Vec<(TranslationModel, Language, Arc<Content>)>,
}
impl Page {
    pub fn has_ocr(&self) -> bool {
        self.ocr.is_some()
    }
    pub fn uses_ocr(&self) -> bool {
        self.use_ocr
    }
    pub fn ocr_lines(&self) -> Option<&[Line]> {
        self.ocr.as_ref().map(|v| v.lines.as_slice())
    }
    fn translated(&self, lang: Language) -> Option<&Content> {
        self.translations
            .iter()
            .find(|(model, target, _)| *model == self.model && *target == lang)
            .map(|(_, _, content)| content.as_ref())
    }
    pub fn translation(&self, lang: Language) -> Option<&str> {
        self.translated(lang).map(|v| v.text.as_str())
    }
    pub fn translated_lines(&self, lang: Language) -> Option<&[Line]> {
        self.translated(lang).map(|v| v.lines.as_slice())
    }
    fn switch(&mut self, use_ocr: bool) {
        if use_ocr != self.use_ocr {
            self.use_ocr = use_ocr;
            self.translations.clear();
        }
    }
}

/// Lines of an earlier version and their translations.
pub struct Known(HashMap<String, String>);

impl Known {
    /// Pair an earlier original with the translated copy that Folium saved from it, in which each
    /// translation stands where its source line was.
    pub fn from_files(original: &pdf::Document, translated: &pdf::Document) -> Result<Self> {
        ensure!(
            pdf::same_sizes(&original.index.sizes, &translated.index.sizes),
            "前の版の原本と翻訳版のページが対応していません"
        );
        let mut known = HashMap::new();
        let pages = original.index.lines.iter().zip(&translated.index.lines);
        for (sources, done) in pages {
            for source in sources {
                let [[x, y], [w, h]] = source.bounds;
                let text: Vec<_> = done
                    .iter()
                    .filter(|line| {
                        let [[lx, ly], [lw, lh]] = line.bounds;
                        let (cx, cy) = (lx + lw / 2., ly + lh / 2.);
                        (x..=x + w).contains(&cx) && (y..=y + h).contains(&cy)
                    })
                    .map(|line| line.text.trim())
                    .collect();
                if !text.is_empty() {
                    known
                        .entry(source.text.trim().to_owned())
                        .or_insert_with(|| text.join(" "));
                }
            }
        }
        Ok(Self(known))
    }
}

#[derive(Clone)]
pub struct Book {
    pdf: Arc<pdf::Document>,
    engines: Arc<Engines>,
    pages: Vec<Page>,
}
impl Book {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::with_engines(path, Engines::default())
    }
    pub fn with_engines(path: impl AsRef<Path>, engines: Engines) -> Result<Self> {
        Ok(Self::from_document(pdf::Document::open(path)?, engines))
    }

    pub fn from_document(document: pdf::Document, engines: Engines) -> Self {
        let pdf = Arc::new(document);
        let pages = vec![
            Page {
                model: engines.translator.model(),
                ..Page::default()
            };
            pdf.index.pages
        ];
        Self {
            pdf,
            engines: Arc::new(engines),
            pages,
        }
    }
    pub fn translation_model(&self) -> TranslationModel {
        self.pages
            .first()
            .map_or(self.engines.translator.model(), |page| page.model)
    }
    /// Keep previously translated pages, but never mix models in an export.
    pub fn set_translation_model(&mut self, model: TranslationModel) {
        for page in &mut self.pages {
            page.model = model;
        }
    }
    pub fn document(&self) -> &pdf::Document {
        &self.pdf
    }
    pub fn pages(&self) -> &[Page] {
        &self.pages
    }
    /// The active source lines, in the same order as Page::translated_lines.
    pub fn source_lines(&self, index: usize) -> Option<&[Line]> {
        let page = self.pages.get(index)?;
        if page.uses_ocr() {
            page.ocr_lines()
        } else {
            self.pdf.index.lines.get(index).map(Vec::as_slice)
        }
    }

    fn positioned_pages(&self) -> impl Iterator<Item = &[Line]> {
        (0..self.pages.len()).map(|i| self.source_lines(i).unwrap())
    }
    /// Search the active source of every page. Run OCR first for scanned pages.
    pub fn find(&self, query: &str) -> Vec<pdf::Hit> {
        search::find(self.positioned_pages(), query)
    }
    pub fn text(&self, index: usize) -> Option<&str> {
        let page = self.pages.get(index)?;
        if page.use_ocr {
            page.ocr.as_ref().map(|v| v.text.as_str())
        } else {
            Some(&self.pdf.index.texts[index])
        }
    }
    pub fn use_ocr(&mut self, index: usize, enabled: bool) -> Result<()> {
        let page = self
            .pages
            .get_mut(index)
            .context("ページ番号が範囲外です")?;
        ensure!(!enabled || page.has_ocr(), "OCR が未実行です");
        page.switch(enabled);
        Ok(())
    }
    pub fn extract(&self) -> Result<Vec<extract::Field>> {
        let texts = (0..self.pages.len())
            .map(|i| self.text(i).unwrap().to_owned())
            .collect::<Vec<_>>();
        self.engines.extractor.extract(&texts)
    }
    /// Read all pages, including pages with native text. Reuse completed OCR.
    pub fn ocr_all(&mut self) -> Result<()> {
        self.run(Operation::Ocr, 0..self.pages.len(), |_| true)
    }
    /// Translate in page order. Pages without text positions are read with OCR first.
    pub fn translate_all(&mut self, lang: Language) -> Result<()> {
        self.run(Operation::Translate(lang), 0..self.pages.len(), |_| true)
    }
    /// Called before each page. Return false to stop. Completed pages remain available for retry.
    pub fn run(
        &mut self,
        operation: Operation,
        range: std::ops::Range<usize>,
        mut proceed: impl FnMut(usize) -> bool,
    ) -> Result<()> {
        ensure!(
            range.end <= self.pages.len() && !range.is_empty(),
            "ページ範囲が不正です"
        );
        for i in range {
            ensure!(
                proceed(i),
                "処理を中止しました。完了したページは保持しています"
            );
            self.process(i, operation)
                .with_context(|| format!("{} ページ目の処理に失敗しました", i + 1))?;
        }
        Ok(())
    }
    fn process(&mut self, i: usize, operation: Operation) -> Result<()> {
        let page = &mut self.pages[i];
        let native = &self.pdf.index.lines[i];
        if operation == Operation::Ocr || native.is_empty() {
            if page.ocr.is_none() {
                let image = pdf::page_image(&self.pdf.source, i)?;
                let lines = self
                    .engines
                    .ocr
                    .recognize(&image, self.pdf.index.sizes[i])?;
                page.ocr = Some(Arc::new(Content::new(lines)));
            }
            page.switch(!page.ocr.as_ref().unwrap().lines.is_empty() || native.is_empty());
        }
        if let Operation::Translate(lang) = operation
            && page.translated(lang).is_none()
        {
            let lines = if page.use_ocr {
                &page.ocr.as_ref().unwrap().lines
            } else {
                native
            };
            let translated = self
                .engines
                .translator
                .with_model(page.model)
                .translate_lines(lines, lang)?;
            ensure!(
                translated.len() == lines.len(),
                "翻訳結果と原文の行数が一致しません"
            );
            page.translations
                .push((page.model, lang, Arc::new(Content::new(translated))));
        }
        Ok(())
    }
    /// The document's lines with their translations, corrections included.
    pub fn known_translations(&self, lang: Language) -> Known {
        let mut known = HashMap::new();
        for (index, page) in self.pages.iter().enumerate() {
            let pair = self.source_lines(index).zip(page.translated_lines(lang));
            for (source, done) in pair.into_iter().flat_map(|(a, b)| a.iter().zip(b)) {
                known
                    .entry(source.text.trim().to_owned())
                    .or_insert_with(|| done.text.clone());
            }
        }
        Known(known)
    }

    /// Translate a revised document. A line that is already known keeps its translation, and only
    /// the others reach the model. Returns how many lines were translated.
    pub fn translate_changes(
        &mut self,
        Known(known): &Known,
        lang: Language,
        mut proceed: impl FnMut(usize) -> bool,
    ) -> Result<usize> {
        ensure!(!known.is_empty(), "前の版の訳文が見つかりません");
        let mut count = 0;
        for index in 0..self.pages.len() {
            ensure!(
                proceed(index),
                "処理を中止しました。完了したページは保持しています"
            );
            if self.pages[index].translated(lang).is_some() {
                continue;
            }
            if self.source_lines(index).is_none_or(<[_]>::is_empty) {
                self.process(index, Operation::Ocr)?;
            }
            let mut lines = self.source_lines(index).unwrap_or_default().to_vec();
            let (reused, fresh): (Vec<_>, Vec<_>) = lines
                .iter_mut()
                .partition(|line| known.contains_key(line.text.trim()));
            for line in reused {
                line.text = known[line.text.trim()].clone();
            }
            let page = &self.pages[index];
            let source: Vec<Line> = fresh.iter().map(|line| (**line).clone()).collect();
            let translated = self
                .engines
                .translator
                .with_model(page.model)
                .translate_lines(&source, lang)
                .with_context(|| format!("{} ページ目の処理に失敗しました", index + 1))?;
            count += translated.len();
            // Blank lines come back as nothing and stay as they are.
            for (line, translated) in fresh.into_iter().zip(translated) {
                *line = translated;
            }
            let model = page.model;
            self.pages[index]
                .translations
                .push((model, lang, Arc::new(Content::new(lines))));
        }
        Ok(count)
    }

    pub fn translated_count(&self, lang: Language) -> usize {
        self.pages
            .iter()
            .filter(|page| page.translated(lang).is_some())
            .count()
    }
    /// Correct a translated line for the selected model and language.
    /// Keeps its PDF bounds and does not change the source or cloned snapshots.
    pub fn correct_translation(
        &mut self,
        page: usize,
        lang: Language,
        line: usize,
        replacement: &str,
    ) -> Result<()> {
        ensure!(
            !replacement.trim().is_empty() && !replacement.chars().any(char::is_control),
            "訳文を空欄にせず、1 行で入力してください"
        );
        let page = self.pages.get_mut(page).context("ページ番号が不正です")?;
        let (_, _, content) = page
            .translations
            .iter_mut()
            .find(|(model, target, _)| *model == page.model && *target == lang)
            .context("このページは未翻訳です")?;
        ensure!(line < content.lines.len(), "訳文の行番号が不正です");
        let content = Arc::make_mut(content);
        content.lines[line].text = replacement.to_owned();
        content.text = plain_text(&content.lines);
        Ok(())
    }

    /// Rebuild every page in order. Does not apply redactions or overwrite existing files.
    pub fn save_translation(&self, path: impl AsRef<Path>, lang: Language) -> Result<()> {
        let pages = self
            .pages
            .iter()
            .enumerate()
            .map(|(i, page)| {
                page.translated_lines(lang)
                    .with_context(|| format!("{} ページ目が未翻訳です", i + 1))
            })
            .collect::<Result<Vec<_>>>()?;
        let bytes = pdf::translated_pdf(&self.pdf.source, &pages)?;
        pdf::write_new(path.as_ref(), &bytes)
    }
}
