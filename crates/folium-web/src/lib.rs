//! What web/worker.js calls. Structured values cross as JSON; PDF and PNG as bytes.
#![cfg(target_arch = "wasm32")]
use folium_engine::{Hit, Look, Pdf};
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

#[wasm_bindgen]
pub struct Reader(Pdf);

#[wasm_bindgen]
impl Reader {
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: Vec<u8>) -> Result<Reader> {
        Pdf::open(bytes).map(Reader).map_err(js)
    }

    /// `[[width, height], ...]` in points.
    pub fn sizes(&self) -> Result<String> {
        Ok(serde_json::to_string(self.0.sizes())?)
    }

    pub fn audit(&self) -> Result<String> {
        Ok(serde_json::to_string(&self.0.audit().map_err(js)?)?)
    }

    /// Each page's lines, `[[{text, bounds}, ...], ...]`.
    pub fn lines(&self) -> Result<String> {
        Ok(serde_json::to_string(&self.0.index().map_err(js)?.lines)?)
    }

    pub fn page(&self, page: usize) -> Result<Vec<u8>> {
        self.0.page_image(page).map_err(js)
    }

    /// Words that a redaction usually covers, `[{kind, page, text, areas}, ...]`.
    pub fn candidates(&self) -> Result<String> {
        Ok(serde_json::to_string(&self.0.candidates().map_err(js)?)?)
    }

    /// The places where the words appear, in the same form as candidates.
    pub fn find(&self, words: &str) -> Result<String> {
        Ok(serde_json::to_string(&self.0.find(words).map_err(js)?)?)
    }

    /// Grow `[{page, bounds}, ...]` to hold the characters they cut through.
    pub fn cover(&self, areas: &str) -> Result<String> {
        let hits: Vec<Hit> = serde_json::from_str(areas)?;
        Ok(serde_json::to_string(&self.0.cover(&hits).map_err(js)?)?)
    }

    /// Takes `[{page, bounds}, ...]` and makes a new, inspected PDF.
    /// `fill` is `black`, `gray` or `white`.
    pub fn redact(&self, areas: &str, as_images: bool, fill: &str) -> Result<Redacted> {
        let hits: Vec<Hit> = serde_json::from_str(areas)?;
        let look = Look {
            fill: serde_json::from_value(fill.into())?,
            ..Look::default()
        };
        let done = self.0.redact_with(&hits, as_images, &look);
        done.map(Redacted).map_err(js)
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
    pub fn report(&self) -> Result<String> {
        let mut unseen: Vec<usize> = self.0.unseen.iter().map(|(page, _)| *page).collect();
        unseen.dedup();
        Ok(serde_json::to_string(&serde_json::json!({
            "method": self.0.method,
            "reason": self.0.reason,
            "elsewhere": self.0.elsewhere,
            "unseen": unseen,
        }))?)
    }
}
